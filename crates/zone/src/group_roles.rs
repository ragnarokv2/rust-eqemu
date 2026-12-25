#![allow(clippy::collapsible_if)]
//! Group roles and marked NPCs (zone/groups.cpp: `Group::Delegate*`, `UnDelegate*`, `Notify*`,
//! `MarkNPC`, `UnMarkNPC`, `SendMarkedNPCsToMember`, `ClearAllNPCMarks`, `UpdateXTargetMarkedNPC`;
//! zone/client_packet.cpp: `OP_GroupRoles`, `OP_DelegateAbility`, `OP_ClearNPCMarks`,
//! `OP_DoGroupLeadershipAbility` (mark), the group parts of `OP_TargetMouse`; zone/client.cpp
//! `UpdateXTargetType`).
//!
//! The group's tank, assist, puller and NPC marker are names (kept in `group_leaders` so they
//! persist across zones); the three marked NPCs and the targets of the tank, assist and puller are
//! entity ids of this zone. Everything works on any mob through `Server::mob_ref`.
//!
//! RoF2 is the only client here, so the pre-SoD message variants of the notifications are not
//! sent (`OP_GroupRoles` is).

use eq_rof2::ops::*;
use mysql_async::prelude::Queryable;

use crate::pod::{self, strcpy};
use crate::xtargets::kind;
use crate::{Server, log};

pub const MAX_MARKED_NPCS: usize = 3;

/// The three group roles that have a name, an entity target and two XTarget types.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Tank,
    Assist,
    Puller,
}

impl Role {
    /// `GroupRole_Struct::RoleNumber`
    fn number(self) -> u32 {
        match self {
            Role::Tank => 1,
            Role::Assist => 2,
            Role::Puller => 3,
        }
    }

    /// the `group_leaders` column
    fn column(self) -> &'static str {
        match self {
            Role::Tank => "maintank",
            Role::Assist => "assist",
            Role::Puller => "puller",
        }
    }

    /// (the PC's XTarget type, the PC's target's XTarget type)
    fn xtarget(self) -> (u32, u32) {
        match self {
            Role::Tank => (kind::GROUP_TANK, kind::GROUP_TANK_TARGET),
            Role::Assist => (kind::GROUP_ASSIST, kind::GROUP_ASSIST_TARGET),
            Role::Puller => (kind::PULLER, kind::PULLER_TARGET),
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct GroupRoles {
    pub main_tank: String,
    pub main_assist: String,
    pub puller: String,
    pub marker: String,
    /// the marker's entity id in this zone (0: not here)
    pub marker_id: u16,
    pub tank_target: u16,
    pub assist_target: u16,
    pub puller_target: u16,
    pub marked: [u16; MAX_MARKED_NPCS],
}

impl GroupRoles {
    pub fn name(&self, r: Role) -> &str {
        match r {
            Role::Tank => &self.main_tank,
            Role::Assist => &self.main_assist,
            Role::Puller => &self.puller,
        }
    }

    pub fn set_name(&mut self, r: Role, n: &str) {
        match r {
            Role::Tank => self.main_tank = n.to_string(),
            Role::Assist => self.main_assist = n.to_string(),
            Role::Puller => self.puller = n.to_string(),
        }
    }

    pub fn target(&self, r: Role) -> u16 {
        match r {
            Role::Tank => self.tank_target,
            Role::Assist => self.assist_target,
            Role::Puller => self.puller_target,
        }
    }

    pub fn set_target(&mut self, r: Role, t: u16) {
        match r {
            Role::Tank => self.tank_target = t,
            Role::Assist => self.assist_target = t,
            Role::Puller => self.puller_target = t,
        }
    }

    /// Group::HasRole: is this member the tank / assist / puller (`MemberRoles`)
    pub fn has_role(&self, member: &str, r: Role) -> bool {
        let n = self.name(r);
        !n.is_empty() && n.eq_ignore_ascii_case(member)
    }
}

/// `GroupRole_Struct` (148 bytes)
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct GroupRole_Struct {
    pub name1: [i8; 64],
    pub name2: [i8; 64],
    pub unknown128: u32,
    pub unknown132: u32,
    pub unknown136: u32,
    pub role_number: u32,
    pub toggle: u8,
    pub unknown145: [u8; 3],
}
crate::pod::pod!(GroupRole_Struct {
    name1,
    name2,
    unknown128,
    unknown132,
    unknown136,
    role_number,
    toggle,
    unknown145
});

/// `DelegateAbility_Struct` (92 bytes)
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DelegateAbility_Struct {
    pub delegate_ability: u32,
    pub member_number: u32,
    pub action: u32,
    pub unknown012: u32,
    pub unknown016: u32,
    pub entity_id: u32,
    pub unknown024: u32,
    pub name: [i8; 64],
}
crate::pod::pod!(DelegateAbility_Struct {
    delegate_ability,
    member_number,
    action,
    unknown012,
    unknown016,
    entity_id,
    unknown024,
    name
});

/// `MarkNPC_Struct` (72 bytes)
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct MarkNPC_Struct {
    pub target_id: u32,
    pub number: u32,
    pub name: [i8; 64],
}
crate::pod::pod!(MarkNPC_Struct {
    target_id,
    number,
    name
});

/// `DoGroupLeadershipAbility_Struct`
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct DoGroupLeadershipAbility_Struct {
    pub ability: u32,
    pub parameter: u32,
}
crate::pod::pod!(DoGroupLeadershipAbility_Struct { ability, parameter });

/// `GroupLeadershipAbility_MarkNPC`
pub const GROUP_LEADERSHIP_MARK_NPC: u32 = 0;

pub(crate) fn role_packet(name: &str, leader: &str, role: u32, toggle: u8) -> Vec<u8> {
    let mut g: GroupRole_Struct = pod::zeroed();
    strcpy(&mut g.name1, name.as_bytes());
    strcpy(&mut g.name2, leader.as_bytes());
    g.role_number = role;
    g.toggle = toggle;
    pod::to_vec(&g)
}

pub(crate) fn delegate_packet(ability: u32, action: u32, entity: u32, name: &str) -> Vec<u8> {
    let mut d: DelegateAbility_Struct = pod::zeroed();
    d.delegate_ability = ability;
    d.action = action;
    d.entity_id = entity;
    strcpy(&mut d.name, name.as_bytes());
    pod::to_vec(&d)
}

pub(crate) fn mark_packet(target: u32, number: u32, name: &[u8]) -> Vec<u8> {
    let mut m: MarkNPC_Struct = pod::zeroed();
    m.target_id = target;
    m.number = number;
    strcpy(&mut m.name, name);
    pod::to_vec(&m)
}

impl Server {
    // ---- lookups ----

    pub(crate) fn group_roles(&self, gid: u32) -> Option<&GroupRoles> {
        self.groups.get_group(gid).map(|g| &g.roles)
    }

    fn group_roles_mut(&mut self, gid: u32) -> Option<&mut GroupRoles> {
        self.groups.get_group_mut(gid).map(|g| &mut g.roles)
    }

    /// The group of a client, if it is in one.
    pub(crate) fn group_id_of_client(&self, id: u16) -> Option<u32> {
        let name = self.entity.clients.get(&id)?.name.clone();
        self.groups
            .get_group_by_client_name(&String::from_utf8_lossy(&name))
            .map(|g| g.id)
    }

    /// The members of a group that are in this zone.
    pub(crate) fn group_zone_clients(&self, gid: u32) -> Vec<u16> {
        self.groups
            .get_group(gid)
            .map(|g| {
                g.members
                    .iter()
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn group_leader_name(&self, gid: u32) -> String {
        self.groups
            .get_group(gid)
            .map(|g| g.leader_name.clone())
            .unwrap_or_default()
    }

    /// What a mob targets (any client or NPC).
    pub(crate) fn mob_target(&self, id: u16) -> Option<u16> {
        self.entity.mob_ref(id).and_then(|m| m.combat.target)
    }

    pub(crate) async fn group_leaders_set(&self, gid: u32, column: &str, value: &str) {
        let sql = format!(
            "UPDATE {} SET {column} = '{}' WHERE gid = {gid} LIMIT 1",
            self.db.t("group_leaders"),
            eq_db_repos::escape(value)
        );
        if let Ok(mut c) = self.db.conn().await {
            if let Err(e) = c.query_drop(sql).await {
                log!(Error, "Unable to set group {column}: [{e}]");
            }
        }
    }

    // ---- XTargets ----

    /// Client::UpdateXTargetType: every slot of this type takes the mob (and the name, when given).
    pub(crate) fn update_xtarget_type(
        &mut self,
        client: u16,
        ty: u32,
        mob: Option<u16>,
        name: Option<&[u8]>,
    ) {
        let Some(c) = self.entity.clients.get_mut(&client) else {
            return;
        };
        let max = usize::from(c.xt.max);
        let mut sent = vec![];
        for (i, s) in c.xt.slots.iter_mut().enumerate().take(max) {
            if s.kind == ty {
                s.id = mob.unwrap_or(0);
                if let Some(n) = name {
                    s.name = n.iter().copied().take(64).collect();
                }
                sent.push(i);
            }
        }
        for i in sent {
            self.send_xtarget_slot(client, i);
        }
    }

    // ---- notifications ----

    /// Group::NotifyMainTank / Group::NotifyMainAssist / Group::NotifyPuller (SoD and later: `OP_GroupRoles`).
    pub(crate) fn notify_role(&mut self, gid: u32, client: u16, role: Role, toggle: u8) {
        let Some(name) = self
            .group_roles(gid)
            .map(|r| r.name(role).to_string())
            .filter(|n| !n.is_empty())
        else {
            return;
        };
        let leader = self.group_leader_name(gid);
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.queue(
                OP_GroupRoles,
                role_packet(&name, &leader, role.number(), toggle),
            );
        }
        if role == Role::Assist {
            self.notify_assist_target(gid, client);
        }
    }

    /// Group::NotifyAssistTarget: `OP_SetGroupTarget` and the GroupAssistTarget slots.
    pub(crate) fn notify_assist_target(&mut self, gid: u32, client: u16) {
        let Some(t) = self.group_roles(gid).map(|r| r.assist_target) else {
            return;
        };
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.queue(OP_SetGroupTarget, mark_packet(u32::from(t), 0, b""));
        }
        let live = (t != 0 && self.entity.mob_ref(t).is_some()).then_some(t);
        self.update_xtarget_type(client, kind::GROUP_ASSIST_TARGET, live, None);
    }

    /// Group::NotifyTankTarget / NotifyPullerTarget
    pub(crate) fn notify_role_target(&mut self, gid: u32, client: u16, role: Role) {
        let Some(t) = self.group_roles(gid).map(|r| r.target(role)) else {
            return;
        };
        let live = (t != 0 && self.entity.mob_ref(t).is_some()).then_some(t);
        self.update_xtarget_type(client, role.xtarget().1, live, None);
    }

    /// Group::NotifyMarkNPC
    pub(crate) fn notify_mark_npc(&mut self, gid: u32, client: u16) {
        let Some((name, id)) = self
            .group_roles(gid)
            .filter(|r| !r.marker.is_empty())
            .map(|r| (r.marker.clone(), r.marker_id))
        else {
            return;
        };
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.queue(
                OP_DelegateAbility,
                delegate_packet(1, 0, u32::from(id), &name),
            );
        }
    }

    // ---- delegation ----

    /// Group::DelegateMainTank / DelegateMainAssist / DelegatePuller
    pub(crate) async fn group_delegate_role(
        &mut self,
        gid: u32,
        role: Role,
        new_name: &str,
        toggle: u8,
    ) {
        let Some(m) = self.entity.by_name(new_name.as_bytes()) else {
            return;
        };
        let update_db = self
            .group_roles(gid)
            .is_none_or(|r| r.name(role) != new_name)
            || toggle == 0;
        let target = self.mob_target(m);
        if let Some(r) = self.group_roles_mut(gid) {
            r.set_target(role, target.unwrap_or(0));
            r.set_name(role, new_name);
        }
        let (ty, target_ty) = role.xtarget();
        for c in self.group_zone_clients(gid) {
            self.notify_role(gid, c, role, toggle);
            self.update_xtarget_type(c, ty, Some(m), Some(new_name.as_bytes()));
            self.update_xtarget_type(c, target_ty, target, None);
        }
        if update_db {
            self.group_leaders_set(gid, role.column(), new_name).await;
        }
    }

    /// Group::UnDelegateMainTank / UnDelegateMainAssist / UnDelegatePuller
    pub(crate) async fn group_undelegate_role(
        &mut self,
        gid: u32,
        role: Role,
        old_name: &str,
        toggle: u8,
    ) {
        if self
            .group_roles(gid)
            .is_none_or(|r| r.name(role) != old_name)
        {
            return;
        }
        let clients = self.group_zone_clients(gid);
        let (ty, target_ty) = role.xtarget();
        if role == Role::Assist {
            for &c in &clients {
                if let Some(cl) = self.entity.clients.get_mut(&c) {
                    cl.queue(OP_DelegateAbility, delegate_packet(0, 1, 0, old_name));
                }
                self.update_xtarget_type(c, ty, None, Some(b""));
            }
        }
        self.group_leaders_set(gid, role.column(), "").await;
        if toggle == 0 {
            for &c in &clients {
                self.notify_role(gid, c, role, toggle);
                if role != Role::Assist {
                    self.update_xtarget_type(c, ty, None, Some(b""));
                }
                self.update_xtarget_type(c, target_ty, None, None);
            }
        }
        if let Some(r) = self.group_roles_mut(gid) {
            r.set_name(role, "");
        }
    }

    /// Group::SetGroupAssistTarget / SetGroupTankTarget / SetGroupPullerTarget
    pub(crate) fn group_set_role_target(&mut self, gid: u32, role: Role, target: Option<u16>) {
        if let Some(r) = self.group_roles_mut(gid) {
            r.set_target(role, target.unwrap_or(0));
        }
        for c in self.group_zone_clients(gid) {
            if role == Role::Assist {
                self.notify_assist_target(gid, c);
            } else {
                self.update_xtarget_type(c, role.xtarget().1, target, None);
            }
        }
    }

    /// Group::DelegateMarkNPC
    pub(crate) async fn group_delegate_mark_npc(&mut self, gid: u32, new_name: &str) {
        let old = self
            .group_roles(gid)
            .map(|r| r.marker.clone())
            .unwrap_or_default();
        if !old.is_empty() {
            self.group_undelegate_mark_npc(gid, &old).await;
        }
        self.group_set_marker(gid, new_name);
        for c in self.group_zone_clients(gid) {
            self.notify_mark_npc(gid, c);
        }
        self.group_leaders_set(gid, "marknpc", new_name).await;
    }

    /// Group::SetNPCMarker
    pub(crate) fn group_set_marker(&mut self, gid: u32, name: &str) {
        let id = self.entity.by_name(name.as_bytes()).unwrap_or(0);
        if let Some(r) = self.group_roles_mut(gid) {
            r.marker = name.to_string();
            r.marker_id = id;
        }
    }

    /// Group::UnDelegateMarkNPC
    pub(crate) async fn group_undelegate_mark_npc(&mut self, gid: u32, old_name: &str) {
        if self.group_roles(gid).is_none_or(|r| r.marker.is_empty()) {
            return;
        }
        for c in self.group_zone_clients(gid) {
            if let Some(cl) = self.entity.clients.get_mut(&c) {
                cl.queue(OP_DelegateAbility, delegate_packet(1, 1, 0, old_name));
            }
        }
        if let Some(r) = self.group_roles_mut(gid) {
            r.marker.clear();
        }
        self.group_leaders_set(gid, "marknpc", "").await;
    }

    // ---- marks ----

    /// Group::UpdateXTargetMarkedNPC
    fn group_update_marked_xtarget(&mut self, gid: u32, number: usize, mob: Option<u16>) {
        let ty = match number {
            1 => kind::GROUP_MARK_TARGET1,
            2 => kind::GROUP_MARK_TARGET2,
            _ => kind::GROUP_MARK_TARGET3,
        };
        for c in self.group_zone_clients(gid) {
            self.update_xtarget_type(c, ty, mob, None);
        }
    }

    /// Group::MarkNPC: the group marks an NPC with a number from 1 to 3.
    pub(crate) fn group_mark_npc(&mut self, gid: u32, target: u16, number: u32) {
        if self.entity.clients.contains_key(&target) || !self.entity.npcs.contains_key(&target) {
            return;
        }
        if !(1..=MAX_MARKED_NPCS as u32).contains(&number) {
            return;
        }
        let number = number as usize;
        let Some(marked) = self.group_roles(gid).map(|r| r.marked) else {
            return;
        };
        let mut already = false;
        if let Some(i) = marked.iter().position(|&m| m == target) {
            if i == number - 1 {
                return;
            }
            self.group_update_marked_xtarget(gid, i + 1, None);
            if let Some(r) = self.group_roles_mut(gid) {
                r.marked[i] = 0;
            }
            already = true;
        }
        if !already && marked[number - 1] != 0 {
            self.group_update_marked_xtarget(gid, number, None);
        }
        if let Some(r) = self.group_roles_mut(gid) {
            r.marked[number - 1] = target;
        }
        let name = self.mob_clean_name_bytes(target).unwrap_or_default();
        let packet = mark_packet(u32::from(target), number as u32, &name);
        for c in self.group_zone_clients(gid) {
            if let Some(cl) = self.entity.clients.get_mut(&c) {
                cl.queue(OP_MarkNPC, packet.clone());
            }
        }
        self.group_update_marked_xtarget(gid, number, Some(target));
    }

    /// Group::SendMarkedNPCsToMember (`clear`: tell the client to unmark them)
    pub(crate) fn group_send_marked_to_member(&mut self, gid: u32, client: u16, clear: bool) {
        let Some(marked) = self.group_roles(gid).map(|r| r.marked) else {
            return;
        };
        for (i, &m) in marked.iter().enumerate() {
            if m == 0 {
                continue;
            }
            let live = self.entity.mob_ref(m).is_some().then_some(m);
            let number = if clear { 0 } else { i as u32 + 1 };
            let name = self.mob_clean_name_bytes(m).unwrap_or_default();
            if let Some(c) = self.entity.clients.get_mut(&client) {
                c.queue(OP_MarkNPC, mark_packet(u32::from(m), number, &name));
            }
            // the C++ picks the type from the number it just sent, so a clear updates mark 3
            let ty = match number {
                1 => kind::GROUP_MARK_TARGET1,
                2 => kind::GROUP_MARK_TARGET2,
                _ => kind::GROUP_MARK_TARGET3,
            };
            self.update_xtarget_type(client, ty, live, None);
        }
    }

    /// Group::ClearAllNPCMarks
    pub(crate) fn group_clear_all_marks(&mut self, gid: u32) {
        for c in self.group_zone_clients(gid) {
            self.group_send_marked_to_member(gid, c, true);
        }
        if let Some(r) = self.group_roles_mut(gid) {
            r.marked = [0; MAX_MARKED_NPCS];
        }
    }

    /// Group::UnMarkNPC (EntityList::UnMarkNPC): a mob left the zone, so it is nobody's target and
    /// no longer marked. Every group that named the id.
    pub(crate) fn groups_unmark_npc(&mut self, id: u16) {
        let gids: Vec<u32> = self
            .groups
            .groups
            .iter()
            .filter(|(_, g)| {
                let r = &g.roles;
                r.assist_target == id
                    || r.tank_target == id
                    || r.puller_target == id
                    || r.marked.contains(&id)
            })
            .map(|(&g, _)| g)
            .collect();
        for gid in gids {
            let marks: Vec<usize> = {
                let Some(r) = self.group_roles_mut(gid) else {
                    continue;
                };
                if r.assist_target == id {
                    r.assist_target = 0;
                }
                if r.tank_target == id {
                    r.tank_target = 0;
                }
                if r.puller_target == id {
                    r.puller_target = 0;
                }
                let mut v = vec![];
                for (i, m) in r.marked.iter_mut().enumerate() {
                    if *m == id {
                        *m = 0;
                        v.push(i + 1);
                    }
                }
                v
            };
            for n in marks {
                self.group_update_marked_xtarget(gid, n, None);
            }
        }
    }

    // ---- joins and leaves ----

    /// A member joined while in this zone (Group::AddMember): the marks and the roles.
    pub(crate) fn group_member_joined(&mut self, gid: u32, client: u16) {
        self.group_send_marked_to_member(gid, client, false);
        for r in [Role::Tank, Role::Assist, Role::Puller] {
            self.notify_role(gid, client, r, 1);
        }
    }

    /// Group::DelegateMainTank etc. for a member that is leaving, and the marks when fewer than
    /// three are left (Group::DelMember).
    pub(crate) async fn group_member_leaving(&mut self, gid: u32, name: &str, client: Option<u16>) {
        for role in [Role::Tank, Role::Assist, Role::Puller] {
            let has = self
                .group_roles(gid)
                .is_some_and(|r| r.has_role(name, role));
            if has {
                self.group_set_role_target(gid, role, None);
                self.group_undelegate_role(gid, role, name, 0).await;
            }
        }
        if let Some(c) = client {
            self.group_send_marked_to_member(gid, c, true);
        }
    }

    /// With fewer than three members the leadership abilities go (Group::DelMember).
    pub(crate) async fn group_check_small(&mut self, gid: u32) {
        if self.groups.get_group(gid).is_some_and(|g| g.count() < 3) {
            let marker = self
                .group_roles(gid)
                .map(|r| r.marker.clone())
                .unwrap_or_default();
            self.group_undelegate_mark_npc(gid, &marker).await;
            self.group_clear_all_marks(gid);
        }
    }

    /// Group::MemberZoned (first half): the group of a client leaving this zone and the roles
    /// (tank, assist, puller) it holds there, whose targets then go.
    pub(crate) fn group_member_zoned_roles(&self, id: u16) -> Option<(u32, Vec<Role>)> {
        let gid = self.group_id_of_client(id)?;
        let name = String::from_utf8_lossy(&self.entity.clients.get(&id)?.name).to_string();
        let r = self.group_roles(gid)?;
        let roles: Vec<Role> = [Role::Assist, Role::Tank, Role::Puller]
            .into_iter()
            .filter(|&role| r.has_role(&name, role))
            .collect();
        (!roles.is_empty()).then_some((gid, roles))
    }

    /// Group::ClearGroupMentor when the member leaving is the mentoree (Group::DelMember,
    /// Group::DelMemberOOZ).
    pub(crate) async fn group_clear_mentor_of(&mut self, gid: u32, name: &str) {
        let Some(g) = self.groups.get_group_mut(gid) else {
            return;
        };
        if g.mentor_name.is_empty() || g.mentor_name != name {
            return;
        }
        g.mentor_name.clear();
        g.mentor_percent = 0;
        self.group_leaders_set(gid, "mentoree", "").await;
        self.group_leaders_set(gid, "mentor_percent", "0").await;
    }

    // ---- client packets ----

    /// Handle_OP_GroupRoles
    pub(crate) async fn handle_group_roles(&mut self, id: u16, d: &[u8]) {
        if d.len() != size_of::<GroupRole_Struct>() {
            log!(
                Error,
                "Wrong size: OP_GroupRoles, size=[{}], expected [{}]",
                d.len(),
                size_of::<GroupRole_Struct>()
            );
            return;
        }
        let Some(g) = pod::read::<GroupRole_Struct>(d) else {
            return;
        };
        let Some(gid) = self.group_id_of_client(id) else {
            return;
        };
        let name = String::from_utf8_lossy(&pod::cstr(&g.name1)).to_string();
        let role = match g.role_number {
            1 => Role::Tank,
            2 => Role::Assist,
            3 => Role::Puller,
            _ => return,
        };
        if g.toggle != 0 {
            self.group_delegate_role(gid, role, &name, g.toggle).await;
        } else {
            self.group_undelegate_role(gid, role, &name, g.toggle).await;
        }
    }

    /// Handle_OP_DelegateAbility
    pub(crate) async fn handle_delegate_ability(&mut self, id: u16, d: &[u8]) {
        if d.len() != size_of::<DelegateAbility_Struct>() {
            return;
        }
        let Some(das) = pod::read::<DelegateAbility_Struct>(d) else {
            return;
        };
        let Some(gid) = self.group_id_of_client(id) else {
            return;
        };
        let name = String::from_utf8_lossy(&pod::cstr(&das.name)).to_string();
        match das.delegate_ability {
            0 => self.group_delegate_role(gid, Role::Assist, &name, 1).await,
            1 => self.group_delegate_mark_npc(gid, &name).await,
            2 => self.group_delegate_role(gid, Role::Tank, &name, 1).await,
            3 => self.group_delegate_role(gid, Role::Puller, &name, 1).await,
            _ => {}
        }
    }

    /// Handle_OP_ClearNPCMarks
    pub(crate) fn handle_clear_npc_marks(&mut self, id: u16, d: &[u8]) {
        if !d.is_empty() {
            return;
        }
        if let Some(gid) = self.group_id_of_client(id) {
            self.group_clear_all_marks(gid);
        }
    }

    /// Handle_OP_DoGroupLeadershipAbility: the group mark, the buff inspection and the raid mark.
    pub(crate) async fn handle_do_group_leadership_ability(&mut self, id: u16, d: &[u8]) {
        let Some(dg) = pod::read::<DoGroupLeadershipAbility_Struct>(d)
            .filter(|_| d.len() == size_of::<DoGroupLeadershipAbility_Struct>())
        else {
            return;
        };
        if dg.ability == GROUP_LEADERSHIP_MARK_NPC {
            let Some(target) = self.entity.clients.get(&id).and_then(|c| c.combat.target) else {
                return;
            };
            if let Some(gid) = self.group_id_of_client(id) {
                self.group_mark_npc(gid, target, dg.parameter);
            }
        } else if dg.ability as usize == crate::leadership::GROUP_AA_INSPECT_BUFFS {
            self.inspect_buffs(id);
        } else if dg.ability == crate::raid_roles::RAID_LEADERSHIP_MARK_NPC {
            if let Some(target) = self.entity.clients.get(&id).and_then(|c| c.combat.target) {
                self.raid_mark_npc(id, target, dg.parameter).await;
            }
        }
    }

    /// `Client::SetHoTT`: the client is told what its target targets (OP_TargetHoTT, the window of the
    /// target's target), 0 for nothing.
    pub(crate) fn set_hott(&mut self, id: u16, tt: Option<u16>) {
        if let Some(c) = self.cl(id) {
            c.hott = tt;
            c.queue(
                eq_rof2::ops::OP_TargetHoTT,
                u32::from(tt.unwrap_or(0)).to_le_bytes().to_vec(),
            );
        }
    }

    /// `EntityList::UpdateHoTT` (`Mob::SetTarget`) from the side of the client that watches: what the
    /// target of client `id` targets is not what the client was last told, so it is told, and its
    /// TargetsTarget extended target slots follow.
    pub(crate) fn refresh_hott(&mut self, id: u16) {
        let tt = self.mob_target(id).and_then(|t| self.mob_target(t));
        if self.entity.clients.get(&id).is_some_and(|c| c.hott != tt) {
            self.set_hott(id, tt);
            self.update_xtarget_type(id, kind::TARGETS_TARGET, tt, None);
        }
    }

    /// The client's target changed (Handle_OP_TargetMouse): the target's target for the
    /// TargetsTarget slots, and the group role targets the client carries.
    #[cfg(test)]
    pub(crate) fn client_target_changed(&mut self, id: u16) {
        self.client_target_set(id, true);
    }

    /// The target of client `id` is set (`Handle_OP_TargetMouse`): the handler's own part (the target's target, the group role
    /// targets) runs every time, `Mob::SetTarget`'s (the raid's extended targets and assist target) only when the target is
    /// another one than before (`changed`; a target the hack check dropped counts).
    /// shortcut: a charmed client gets `SetTarget(nullptr)` there (client_packet.cpp:15192-15198), and the hack check runs after
    /// the group role targets, not before; neither is ported.
    pub(crate) fn client_target_set(&mut self, id: u16, changed: bool) {
        let target = self.mob_target(id);
        let tt = target.and_then(|t| self.mob_target(t));
        self.set_hott(id, tt);
        self.update_xtarget_type(id, kind::TARGETS_TARGET, tt, None);
        if changed {
            self.raid_target_changed(id);
        }
        let Some(gid) = self.group_id_of_client(id) else {
            return;
        };
        let name = self.name_of(id);
        for role in [Role::Assist, Role::Tank, Role::Puller] {
            if self
                .group_roles(gid)
                .is_some_and(|r| r.has_role(&name, role))
            {
                self.group_set_role_target(gid, role, target);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::Group;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// Three clients in group 1 (Tanky leads) and one NPC; every client has one slot per
    /// group XTarget type.
    fn fixture() -> (Server, [u16; 3], u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = [0u16; 3];
        let mut g = Group::new(1, "Tanky".into());
        for (i, n) in ["Tanky", "Healer", "Dps"].iter().enumerate() {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = n.as_bytes().to_vec();
            let kinds = [
                kind::GROUP_TANK,
                kind::GROUP_TANK_TARGET,
                kind::GROUP_ASSIST,
                kind::GROUP_ASSIST_TARGET,
                kind::PULLER,
                kind::PULLER_TARGET,
                kind::GROUP_MARK_TARGET1,
                kind::GROUP_MARK_TARGET2,
                kind::GROUP_MARK_TARGET3,
            ];
            c.xt.max = 9;
            for (slot, k) in kinds.iter().enumerate() {
                c.xt.slots[slot].kind = *k;
            }
            ids[i] = s.entity.add_client(c);
            g.add_member(n.to_string(), i as u32 + 1, false);
        }
        s.groups.groups.insert(1, g);
        let t = NpcType {
            name: "Orc_a".into(),
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        (s, ids, npc)
    }

    fn out(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .map(|(_, d)| d.clone())
            .collect()
    }

    fn slot(s: &Server, id: u16, ty: u32) -> u16 {
        s.entity.clients[&id]
            .xt
            .slots
            .iter()
            .find(|x| x.kind == ty)
            .unwrap()
            .id
    }

    /// The window of the target's target: a client is told what its target targets when it picks the
    /// target and whenever the target turns to somebody else (before: never, OP_TargetHoTT had no
    /// sender), once per change.
    #[test]
    fn a_client_is_told_what_its_target_targets() {
        use eq_rof2::ops::OP_TargetHoTT;
        let (mut s, [tank, healer, _], npc) = fixture();
        let told = |s: &mut Server, id: u16| -> Vec<u32> {
            let got = out(s, id, OP_TargetHoTT)
                .iter()
                .map(|d| u32::from_le_bytes(d[..4].try_into().unwrap()))
                .collect();
            s.cl(id).unwrap().outbox.clear();
            got
        };
        // the healer picks the NPC, which fights nobody yet
        s.cl(healer).unwrap().combat.target = Some(npc);
        s.client_target_changed(healer);
        assert_eq!(told(&mut s, healer), vec![0]);
        s.refresh_hott(healer);
        assert!(told(&mut s, healer).is_empty(), "nothing changed");
        // the NPC turns to the tank
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(tank);
        s.refresh_hott(healer);
        assert_eq!(told(&mut s, healer), vec![u32::from(tank)]);
        s.refresh_hott(healer);
        assert!(told(&mut s, healer).is_empty());
        // and loses its target
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = None;
        s.refresh_hott(healer);
        assert_eq!(told(&mut s, healer), vec![0]);
        // the tank, who watches nobody, was told nothing
        s.refresh_hott(tank);
        assert!(told(&mut s, tank).is_empty());
    }

    #[tokio::test]
    async fn the_tank_is_delegated_and_its_target_follows_it() {
        let (mut s, [tank, healer, _], npc) = fixture();
        s.group_delegate_role(1, Role::Tank, "Tanky", 1).await;
        for id in [tank, healer] {
            let p = out(&mut s, id, OP_GroupRoles);
            assert_eq!(p.len(), 1, "one OP_GroupRoles");
            assert_eq!(p[0].len(), 148);
            assert_eq!(&p[0][..5], b"Tanky");
            assert_eq!(&p[0][64..69], b"Tanky", "name 2 is the leader");
            assert_eq!(u32::from_le_bytes(p[0][140..144].try_into().unwrap()), 1);
            assert_eq!(p[0][144], 1, "toggle on");
            assert_eq!(slot(&s, id, kind::GROUP_TANK), tank);
        }
        // the tank targets the orc: everybody's GroupTankTarget slot shows it
        s.entity.clients.get_mut(&tank).unwrap().combat.target = Some(npc);
        s.client_target_changed(tank);
        for id in [tank, healer] {
            assert_eq!(slot(&s, id, kind::GROUP_TANK_TARGET), npc);
        }
        assert_eq!(s.group_roles(1).unwrap().tank_target, npc);
        // the healer is not the tank: its target changes nothing
        s.entity.clients.get_mut(&healer).unwrap().combat.target = None;
        s.client_target_changed(healer);
        assert_eq!(s.group_roles(1).unwrap().tank_target, npc);
        // the role goes away
        s.group_undelegate_role(1, Role::Tank, "Tanky", 0).await;
        assert!(s.group_roles(1).unwrap().main_tank.is_empty());
        assert_eq!(slot(&s, healer, kind::GROUP_TANK), 0);
        assert_eq!(slot(&s, healer, kind::GROUP_TANK_TARGET), 0);
    }

    #[tokio::test]
    async fn the_assist_sends_its_target_to_the_group() {
        let (mut s, [tank, healer, dps], npc) = fixture();
        s.entity.clients.get_mut(&dps).unwrap().combat.target = Some(npc);
        s.group_delegate_role(1, Role::Assist, "Dps", 1).await;
        assert_eq!(slot(&s, healer, kind::GROUP_ASSIST_TARGET), npc);
        let p = out(&mut s, tank, OP_SetGroupTarget);
        assert_eq!(p.last().unwrap().len(), 72);
        assert_eq!(
            u32::from_le_bytes(p.last().unwrap()[..4].try_into().unwrap()),
            u32::from(npc)
        );
        // the assist drops its target
        s.entity.clients.get_mut(&dps).unwrap().combat.target = None;
        s.client_target_changed(dps);
        assert_eq!(slot(&s, healer, kind::GROUP_ASSIST_TARGET), 0);
        // OP_DelegateAbility 0 delegates the main assist
        s.group_undelegate_role(1, Role::Assist, "Dps", 0).await;
        let mut d = pod::zeroed::<DelegateAbility_Struct>();
        strcpy(&mut d.name, b"Healer");
        s.handle_delegate_ability(tank, pod::bytes(&d)).await;
        assert_eq!(s.group_roles(1).unwrap().main_assist, "Healer");
    }

    /// Group::MemberZoned: the main assist leaving the zone takes the group's assist target
    /// with it (the role stays). Before, the others kept the target of a member gone.
    #[tokio::test]
    async fn a_zoning_assist_clears_the_assist_target() {
        let (mut s, [_tank, healer, dps], npc) = fixture();
        s.entity.clients.get_mut(&dps).unwrap().combat.target = Some(npc);
        s.group_delegate_role(1, Role::Assist, "Dps", 1).await;
        assert_eq!(s.group_roles(1).unwrap().assist_target, npc);
        s.remove_entity(dps, None);
        let r = s.group_roles(1).unwrap();
        assert_eq!((r.assist_target, r.main_assist.as_str()), (0, "Dps"));
        assert_eq!(slot(&s, healer, kind::GROUP_ASSIST_TARGET), 0);
    }

    /// Client::RemoveGroupXTargets: a member that leaves the group no longer shows the group's
    /// tank. Before, its Group Tank slot kept pointing at the old group's tank.
    #[tokio::test]
    async fn a_leaver_loses_the_group_xtarget_slots() {
        let (mut s, [tank, healer, _dps], _npc) = fixture();
        s.group_delegate_role(1, Role::Tank, "Tanky", 1).await;
        assert_eq!(slot(&s, healer, kind::GROUP_TANK), tank);
        s.remove_group_member(1, "Healer").await;
        assert_eq!(slot(&s, healer, kind::GROUP_TANK), 0);
    }

    #[tokio::test]
    async fn marks_move_clear_and_leave_with_the_mob() {
        let (mut s, [tank, healer, _], npc) = fixture();
        s.group_mark_npc(1, npc, 2);
        for id in [tank, healer] {
            let p = out(&mut s, id, OP_MarkNPC);
            assert_eq!(p.len(), 1);
            assert_eq!(
                u32::from_le_bytes(p[0][..4].try_into().unwrap()),
                u32::from(npc)
            );
            assert_eq!(u32::from_le_bytes(p[0][4..8].try_into().unwrap()), 2);
            assert_eq!(&p[0][8..13], b"Orc a");
            assert_eq!(slot(&s, id, kind::GROUP_MARK_TARGET2), npc);
        }
        // marking it again with another number moves the mark
        s.group_mark_npc(1, npc, 3);
        assert_eq!(s.group_roles(1).unwrap().marked, [0, 0, npc]);
        assert_eq!(slot(&s, healer, kind::GROUP_MARK_TARGET2), 0);
        assert_eq!(slot(&s, healer, kind::GROUP_MARK_TARGET3), npc);
        // a new member sees the marks
        s.entity.clients.get_mut(&healer).unwrap().outbox.clear();
        s.group_member_joined(1, healer);
        assert_eq!(out(&mut s, healer, OP_MarkNPC).len(), 1);
        // clearing tells everyone to unmark it
        s.entity.clients.get_mut(&tank).unwrap().outbox.clear();
        s.handle_clear_npc_marks(tank, &[]);
        let p = out(&mut s, tank, OP_MarkNPC);
        assert_eq!(u32::from_le_bytes(p[0][4..8].try_into().unwrap()), 0);
        assert_eq!(s.group_roles(1).unwrap().marked, [0; 3]);
        // a marked mob that leaves the zone is unmarked and out of every slot
        s.group_mark_npc(1, npc, 1);
        s.group_set_role_target(1, Role::Puller, Some(npc));
        s.remove_entity(npc, Some(1));
        let r = s.group_roles(1).unwrap();
        assert_eq!(r.marked, [0; 3]);
        assert_eq!(r.puller_target, 0);
        assert_eq!(slot(&s, tank, kind::GROUP_MARK_TARGET1), 0);
        assert_eq!(slot(&s, tank, kind::PULLER_TARGET), 0);
    }

    #[tokio::test]
    async fn a_leaving_role_holder_loses_the_role_and_a_small_group_loses_the_marks() {
        let (mut s, [tank, _, dps], npc) = fixture();
        s.group_delegate_role(1, Role::Puller, "Dps", 1).await;
        s.group_mark_npc(1, npc, 1);
        s.entity.clients.get_mut(&dps).unwrap().combat.target = Some(npc);
        s.client_target_changed(dps);
        assert_eq!(s.group_roles(1).unwrap().puller_target, npc);
        // Dps leaves
        s.groups.get_group_mut(1).unwrap().remove_member("Dps");
        s.group_member_leaving(1, "Dps", Some(dps)).await;
        s.group_check_small(1).await;
        let r = s.group_roles(1).unwrap();
        assert!(r.puller.is_empty());
        assert_eq!(r.puller_target, 0);
        assert_eq!(slot(&s, tank, kind::PULLER), 0);
        // two members left: the marks go too
        s.groups.get_group_mut(1).unwrap().remove_member("Healer");
        s.group_check_small(1).await;
        assert_eq!(s.group_roles(1).unwrap().marked, [0; 3]);
    }

    /// Group::DelMemberOOZ (a member in another zone leaves, from world): with two left the
    /// marks go, and a mentoree that leaves ends the mentoring. Before, the marks and the
    /// mentor stayed.
    #[tokio::test]
    async fn a_member_leaving_in_another_zone_clears_marks_and_mentor() {
        let (mut s, _, npc) = fixture();
        s.group_mark_npc(1, npc, 1);
        {
            let g = s.groups.get_group_mut(1).unwrap();
            g.mentor_name = "Dps".into();
            g.mentor_percent = 20;
        }
        // Dps is not in this zone (the message is from zone 99)
        let dps = s.entity.by_name(b"Dps").unwrap();
        s.entity.clients.remove(&dps);
        let mut gl: crate::groups::ServerGroupLeave_Struct = crate::pod::zeroed();
        gl.zoneid = 99;
        gl.gid = 1;
        crate::pod::strcpy(&mut gl.member_name, b"Dps");
        s.world_handle_group_message(crate::servertalk::OP_GROUP_LEAVE, crate::pod::bytes(&gl))
            .await;
        let g = s.groups.get_group(1).unwrap();
        assert_eq!(g.count(), 2);
        assert_eq!((g.mentor_name.as_str(), g.mentor_percent), ("", 0));
        assert_eq!(s.group_roles(1).unwrap().marked, [0; 3]);
    }
}
