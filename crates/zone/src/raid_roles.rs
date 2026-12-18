#![allow(clippy::collapsible_if)]
//! Raid main assists, raid markers and marked NPCs (zone/raids.cpp: `DelegateAbilityAssist`,
//! `DelegateAbilityMark`, `RaidMarkNPC`, `RaidClearNPCMarks`, `UpdateRaidXTargets`,
//! `RemoveRaidDelegates`, `SendRaidAssistTarget`, `SendAssistTarget`, `SendMarkTargets`,
//! `SendRaidAssister*`, `SendRaidMarker*`; client_packet.cpp: `OP_RaidDelegateAbility`,
//! `OP_RaidClearNPCMarks`, the raid mark of `OP_DoGroupLeadershipAbility`, the XTarget raid types).
//!
//! A raid has up to three main assisters and three markers (each a member whose
//! `raid_members.is_assister` / `is_marker` holds the slot number, 1 to 3) and three marked NPCs
//! (`raid_details.marked_npc_N_*`). The members in this zone are told through the usual
//! `OP_Raid*` packets, the others learn from the database when the raid reloads.

use eq_rof2::ops::*;
use mysql_async::prelude::Queryable;

use crate::group_roles::{delegate_packet, mark_packet};
use crate::pod;
use crate::xtargets::kind;
use crate::{Server, log};

pub const MAX_RAID_MAIN_ASSISTERS: usize = 3;
pub const MAX_RAID_MAIN_MARKERS: usize = 3;
pub const MAX_MARKED_NPCS: usize = 3;

/// `Chat::Cyan`
const CYAN: u32 = 18;

// string ids (zone/string_ids.h)
const NOT_IN_YOUR_RAID: u32 = 5082;
const MAX_MAIN_RAID_ASSISTERS_STR: u32 = 8782;
const MAX_MAIN_RAID_MARKERS_STR: u32 = 8783;
const NOT_DELEGATED_MARKER: u32 = 8794;
const RAID_NO_LONGER_MARKED: u32 = 8801;

// OP_RaidDelegateAbility (zone/raids.h)
pub const RAID_DELEGATE_MAIN_ASSIST: u32 = 3;
pub const RAID_DELEGATE_MAIN_MARKER: u32 = 4;
const SET_DELEGATE: u32 = 0;
const CLEAR_DELEGATE: u32 = 1;

/// `RaidLeadershipAbility_MarkNPC` (common/eq_packet_structs.h)
pub const RAID_LEADERSHIP_MARK_NPC: u32 = 16;

/// One marked NPC of a raid (`Raid::marked_npcs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkedNpc {
    pub entity_id: u16,
    pub zone_id: u32,
    pub instance_id: u32,
}

fn raid_xtarget_types() -> [u32; 9] {
    [
        kind::RAID_ASSIST1,
        kind::RAID_ASSIST2,
        kind::RAID_ASSIST3,
        kind::RAID_ASSIST1_TARGET,
        kind::RAID_ASSIST2_TARGET,
        kind::RAID_ASSIST3_TARGET,
        kind::RAID_MARK_TARGET1,
        kind::RAID_MARK_TARGET2,
        kind::RAID_MARK_TARGET3,
    ]
}

impl Server {
    /// The raid a client is in.
    pub(crate) fn raid_of_client(&self, id: u16) -> Option<u32> {
        let name = self.entity.clients.get(&id)?.name.clone();
        self.raid_id_of(&String::from_utf8_lossy(&name))
    }

    /// The assisters by slot (names, empty = free).
    fn raid_assisters(&self, rid: u32) -> [String; MAX_RAID_MAIN_ASSISTERS] {
        let mut v: [String; MAX_RAID_MAIN_ASSISTERS] = Default::default();
        if let Some(r) = self.raids.raids.get(&rid) {
            for m in &r.members {
                if (1..=MAX_RAID_MAIN_ASSISTERS as u8).contains(&m.main_assister) {
                    v[usize::from(m.main_assister) - 1] = m.name.clone();
                }
            }
        }
        v
    }

    fn raid_markers(&self, rid: u32) -> [String; MAX_RAID_MAIN_MARKERS] {
        let mut v: [String; MAX_RAID_MAIN_MARKERS] = Default::default();
        if let Some(r) = self.raids.raids.get(&rid) {
            for m in &r.members {
                if (1..=MAX_RAID_MAIN_MARKERS as u8).contains(&m.main_marker) {
                    v[usize::from(m.main_marker) - 1] = m.name.clone();
                }
            }
        }
        v
    }

    pub(crate) fn raid_is_marker(&self, rid: u32, name: &str) -> bool {
        self.raid_markers(rid)
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
    }

    pub(crate) async fn raid_db_exec(&self, sql: String) {
        if let Ok(mut c) = self.db.conn().await {
            if let Err(e) = c.query_drop(sql).await {
                log!(Error, "raid role update failed: [{e}]");
            }
        }
    }

    // ---- delegation ----

    /// Raid::DelegateAbilityAssist: toggles `delegatee` as a main assister (slots 1 to 3).
    pub(crate) async fn raid_delegate_assist(
        &mut self,
        rid: u32,
        delegator: Option<u16>,
        delegatee: &str,
    ) {
        let Some(me) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(delegatee).cloned())
        else {
            self.raid_cyan(delegator, NOT_IN_YOUR_RAID, Some(delegatee));
            return;
        };
        let Some(client) = self.entity.by_name(delegatee.as_bytes()) else {
            return;
        };
        let taken = self.raid_assisters(rid);
        let slot = taken.iter().position(|n| n.is_empty());
        if slot.is_none() && me.main_assister == 0 {
            self.raid_cyan(delegator, MAX_MAIN_RAID_ASSISTERS_STR, None);
            return;
        }
        let (action, new_slot) = if me.main_assister != 0 {
            (CLEAR_DELEGATE, 0)
        } else {
            (SET_DELEGATE, slot.map_or(0, |s| s as u8 + 1))
        };
        if let Some(m) = self
            .raids
            .raids
            .get_mut(&rid)
            .and_then(|r| r.member_mut(delegatee))
        {
            m.main_assister = new_slot;
        }
        self.raid_db_exec(format!(
            "UPDATE {} SET is_assister = {new_slot} WHERE raidid = {rid} AND name = '{}'",
            self.db.t("raid_members"),
            eq_db_repos::escape(delegatee)
        ))
        .await;
        // MemberNumber is the slot looked up before the change, as in the C++
        let packet = delegate_packet_full(
            RAID_DELEGATE_MAIN_ASSIST,
            slot.map_or(0, |s| s as u32 + 1),
            action,
            u32::from(client),
            delegatee,
        );
        self.raid_queue_all(rid, OP_RaidDelegateAbility, &packet);
        self.update_raid_xtargets(rid);
    }

    /// Raid::DelegateAbilityMark: toggles `delegatee` as a raid marker (slots 1 to 3).
    pub(crate) async fn raid_delegate_mark(
        &mut self,
        rid: u32,
        delegator: Option<u16>,
        delegatee: &str,
    ) {
        let Some(me) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(delegatee).cloned())
        else {
            self.raid_cyan(delegator, NOT_IN_YOUR_RAID, Some(delegatee));
            return;
        };
        let Some(client) = self.entity.by_name(delegatee.as_bytes()) else {
            return;
        };
        let slot = self.raid_markers(rid).iter().position(|n| n.is_empty());
        if slot.is_none() && me.main_marker == 0 {
            self.raid_cyan(delegator, MAX_MAIN_RAID_MARKERS_STR, None);
            return;
        }
        let (action, new_slot) = if me.main_marker != 0 {
            (CLEAR_DELEGATE, 0)
        } else {
            (SET_DELEGATE, slot.map_or(0, |s| s as u8 + 1))
        };
        if let Some(m) = self
            .raids
            .raids
            .get_mut(&rid)
            .and_then(|r| r.member_mut(delegatee))
        {
            m.main_marker = new_slot;
        }
        self.raid_db_exec(format!(
            "UPDATE {} SET is_marker = {new_slot} WHERE raidid = {rid} AND name = '{}'",
            self.db.t("raid_members"),
            eq_db_repos::escape(delegatee)
        ))
        .await;
        let packet = delegate_packet_full(
            RAID_DELEGATE_MAIN_MARKER,
            0,
            action,
            u32::from(client),
            delegatee,
        );
        self.raid_queue_all(rid, OP_RaidDelegateAbility, &packet);
    }

    /// A cyan message to a client (MessageString(Chat::Cyan, id, arg)).
    fn raid_cyan(&mut self, to: Option<u16>, id: u32, arg: Option<&str>) {
        let Some(c) = to.and_then(|t| self.entity.clients.get_mut(&t)) else {
            return;
        };
        match arg {
            Some(a) => c.message_string_args(CYAN, id, &[a.as_bytes()]),
            None => c.message_string(CYAN, id),
        }
    }

    fn raid_queue_all(&mut self, rid: u32, op: eq_rof2::EmuOp, data: &[u8]) {
        for id in self.raid_zone_clients(rid) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.queue(op, data.to_vec());
            }
        }
    }

    /// The members of a raid that are in this zone.
    pub(crate) fn raid_zone_clients(&self, rid: u32) -> Vec<u16> {
        self.raids
            .raids
            .get(&rid)
            .map(|r| {
                r.members
                    .iter()
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Raid::RemoveRaidDelegates: a leaving member loses its assist and mark roles.
    pub(crate) async fn raid_remove_delegates(&mut self, rid: u32, name: &str) {
        let Some(me) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(name).cloned())
        else {
            return;
        };
        let leader = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| self.entity.by_name(r.leader.as_bytes()));
        if me.main_assister != 0 {
            let n = u32::from(me.main_assister) - 1;
            self.send_remove_raid_xtargets(rid, kind::RAID_ASSIST1 + n);
            self.send_remove_raid_xtargets(rid, kind::RAID_ASSIST1_TARGET + n);
            self.raid_delegate_assist(rid, leader, name).await;
        }
        if me.main_marker != 0 {
            let n = u32::from(me.main_marker) - 1;
            self.send_remove_raid_xtargets(rid, kind::RAID_MARK_TARGET1 + n);
            self.raid_delegate_mark(rid, leader, name).await;
        }
    }

    // ---- XTargets ----

    /// Raid::UpdateXTargetType: every in-zone member's slots of this type.
    fn update_raid_xtarget_type(
        &mut self,
        rid: u32,
        ty: u32,
        mob: Option<u16>,
        name: Option<&[u8]>,
    ) {
        for c in self.raid_zone_clients(rid) {
            self.update_xtarget_type(c, ty, mob, name);
        }
    }

    /// Raid::SendRemoveRaidXTargets: empty the slots of this type, name and all.
    fn send_remove_raid_xtargets(&mut self, rid: u32, ty: u32) {
        self.update_raid_xtarget_type(rid, ty, None, Some(b""));
    }

    /// Raid::SendRemoveAllRaidXTargets(name): the leaving client's raid slots go.
    pub(crate) fn send_remove_all_raid_xtargets_of(&mut self, name: &str) {
        let Some(c) = self.entity.by_name(name.as_bytes()) else {
            return;
        };
        for ty in raid_xtarget_types() {
            self.update_xtarget_type(c, ty, None, Some(b""));
        }
    }

    /// Raid::UpdateRaidXTargets: the assisters, their targets, and the marked NPCs.
    pub(crate) fn update_raid_xtargets(&mut self, rid: u32) {
        let assisters = self.raid_assisters(rid);
        let assist = [
            (kind::RAID_ASSIST1, kind::RAID_ASSIST1_TARGET),
            (kind::RAID_ASSIST2, kind::RAID_ASSIST2_TARGET),
            (kind::RAID_ASSIST3, kind::RAID_ASSIST3_TARGET),
        ];
        for (i, (ty, target_ty)) in assist.into_iter().enumerate() {
            if assisters[i].is_empty() {
                self.update_raid_xtarget_type(rid, ty, None, None);
                self.update_raid_xtarget_type(rid, target_ty, None, None);
                continue;
            }
            let Some(m) = self.entity.by_name(assisters[i].as_bytes()) else {
                continue;
            };
            self.update_raid_xtarget_type(rid, ty, Some(m), Some(assisters[i].as_bytes()));
            let alive = self
                .mob_target(m)
                .filter(|&t| self.entity.mob_ref(t).is_some_and(|x| x.current_hp > 0));
            match alive {
                Some(n) => {
                    let name = self.mob_clean_name_bytes(n).unwrap_or_default();
                    self.update_raid_xtarget_type(rid, target_ty, Some(n), Some(&name));
                }
                None => self.update_raid_xtarget_type(rid, target_ty, None, None),
            }
        }
        self.update_raid_marked_xtargets(rid);
    }

    /// Raid::UpdateXtargetMarkedNPC
    fn update_raid_marked_xtargets(&mut self, rid: u32) {
        let marked = self
            .raids
            .raids
            .get(&rid)
            .map(|r| r.marked)
            .unwrap_or_default();
        for (i, ty) in [
            kind::RAID_MARK_TARGET1,
            kind::RAID_MARK_TARGET2,
            kind::RAID_MARK_TARGET3,
        ]
        .into_iter()
        .enumerate()
        {
            let id = marked[i].entity_id;
            let live = (id != 0 && self.entity.npcs.contains_key(&id)).then_some(id);
            match live {
                Some(n) => {
                    let name = self.mob_clean_name_bytes(n).unwrap_or_default();
                    self.update_raid_xtarget_type(rid, ty, Some(n), Some(&name));
                }
                None => self.update_raid_xtarget_type(rid, ty, None, None),
            }
        }
    }

    // ---- assist target, marks ----

    /// The first assister that has a target in this zone: (the target, the assister's number).
    fn raid_assist_target(&self, rid: u32) -> Option<(u16, u32)> {
        let assisters = self.raid_assisters(rid);
        for (i, n) in assisters.iter().enumerate() {
            if n.is_empty() {
                continue;
            }
            if let Some(t) = self
                .entity
                .by_name(n.as_bytes())
                .and_then(|p| self.mob_target(p))
            {
                return Some((t, i as u32 + 1));
            }
        }
        None
    }

    /// Raid::SendRaidAssistTarget: `OP_SetGroupTarget` to every member in the zone.
    pub(crate) fn raid_send_assist_target(&mut self, rid: u32) {
        if let Some((t, n)) = self.raid_assist_target(rid) {
            self.raid_queue_all(rid, OP_SetGroupTarget, &mark_packet(u32::from(t), n, b""));
        }
    }

    /// Raid::SendAssistTarget(c)
    pub(crate) fn raid_send_assist_target_to(&mut self, rid: u32, client: u16) {
        if let Some((t, n)) = self.raid_assist_target(rid) {
            if let Some(c) = self.entity.clients.get_mut(&client) {
                c.queue(OP_SetGroupTarget, mark_packet(u32::from(t), n, b""));
            }
        }
    }

    /// Raid::SendMarkTargets(c): the marks of this zone, to the whole raid as the C++ does.
    pub(crate) fn raid_send_mark_targets(&mut self, rid: u32, client: u16) {
        let Some(marked) = self.raids.raids.get(&rid).map(|r| r.marked) else {
            return;
        };
        let (zone, inst) = self.raid_zone_ident_of(client);
        for (i, m) in marked.iter().enumerate() {
            if m.entity_id > 0 && m.zone_id == zone && m.instance_id == inst {
                if self.entity.mob_ref(m.entity_id).is_some() {
                    let name = self.mob_clean_name_bytes(m.entity_id).unwrap_or_default();
                    let p = mark_packet(u32::from(m.entity_id), i as u32 + 1, &name);
                    self.raid_queue_all(rid, OP_MarkRaidNPC, &p);
                }
            }
        }
        self.update_raid_marked_xtargets(rid);
    }

    fn raid_zone_ident_of(&self, _client: u16) -> (u32, u32) {
        self.zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id))
    }

    /// Raid::SendRaidAssister / Raid::SendRaidMarker: tell every member in the zone that `name`
    /// is a main assister (`RAID_DELEGATE_MAIN_ASSIST`) or marker (`RAID_DELEGATE_MAIN_MARKER`).
    pub(crate) fn raid_send_delegate_all(&mut self, rid: u32, ability: u32, name: &str) {
        if name.is_empty() {
            return;
        }
        if let Some(id) = self.entity.by_name(name.as_bytes()) {
            let p = delegate_packet_full(ability, 0, SET_DELEGATE, u32::from(id), name);
            self.raid_queue_all(rid, OP_RaidDelegateAbility, &p);
        }
    }

    /// Raid::SendRaidAssisterTo / SendRaidMarkerTo for `who` when it is an assister or a marker: the tail of
    /// `Raid::SendRaidAdd(who, to)` (raids.cpp:1163-1170), to one client
    pub(crate) fn raid_send_member_delegates_to(&mut self, rid: u32, who: &str, to: u16) {
        let Some((assister, marker)) = self
            .raids
            .raids
            .get(&rid)
            .and_then(|r| r.member(who))
            .map(|m| (m.main_assister != 0, m.main_marker != 0))
        else {
            return;
        };
        let Some(id) = self.entity.by_name(who.as_bytes()) else {
            return;
        };
        for (on, ability) in [
            (assister, RAID_DELEGATE_MAIN_ASSIST),
            (marker, RAID_DELEGATE_MAIN_MARKER),
        ] {
            if on && let Some(c) = self.entity.clients.get_mut(&to) {
                let p = delegate_packet_full(ability, 0, SET_DELEGATE, u32::from(id), who);
                c.queue(OP_RaidDelegateAbility, p);
            }
        }
    }

    /// Raid::RaidMarkNPC: a marker (or the leader) marks its target with 1 to 3.
    pub(crate) async fn raid_mark_npc(&mut self, client: u16, target: u16, parameter: u32) {
        let Some(rid) = self.raid_of_client(client) else {
            return;
        };
        if !(1..=MAX_MARKED_NPCS as u32).contains(&parameter)
            || self.entity.mob_ref(target).is_none()
        {
            return;
        }
        let name = self.name_of(client);
        let allowed = self.raid_is_marker(rid, &name)
            || self
                .raids
                .raids
                .get(&rid)
                .is_some_and(|r| r.leader.eq_ignore_ascii_case(&name));
        if !allowed {
            self.raid_cyan(Some(client), NOT_DELEGATED_MARKER, None);
            return;
        }
        let (zone, inst) = self.raid_zone_ident_of(client);
        let slot = parameter as usize - 1;
        if let Some(r) = self.raids.raids.get_mut(&rid) {
            r.marked[slot] = MarkedNpc {
                entity_id: target,
                zone_id: zone,
                instance_id: inst,
            };
        }
        self.raid_db_exec(format!(
            "UPDATE {} SET marked_npc_{parameter}_entity_id = {target}, marked_npc_{parameter}_zone_id = {zone}, marked_npc_{parameter}_instance_id = {inst} WHERE raidid = {rid}",
            self.db.t("raid_details")
        ))
        .await;
        let npc_name = self.mob_clean_name_bytes(target).unwrap_or_default();
        self.raid_queue_all(
            rid,
            OP_MarkRaidNPC,
            &mark_packet(u32::from(target), parameter, &npc_name),
        );
        self.update_raid_marked_xtargets(rid);
    }

    /// Raid::RaidClearNPCMarks: a marker clears the marks set in its zone.
    pub(crate) async fn raid_clear_npc_marks(&mut self, client: u16) {
        let Some(rid) = self.raid_of_client(client) else {
            return;
        };
        let name = self.name_of(client);
        if !self.raid_is_marker(rid, &name) {
            self.raid_cyan(Some(client), NOT_DELEGATED_MARKER, None);
            return;
        }
        let (zone, inst) = self.raid_zone_ident_of(client);
        let marked = self
            .raids
            .raids
            .get(&rid)
            .map(|r| r.marked)
            .unwrap_or_default();
        for (i, m) in marked.iter().enumerate() {
            if m.entity_id > 0 && m.zone_id == zone && m.instance_id == inst {
                let npc_name = self.mob_clean_name_bytes(m.entity_id).unwrap_or_default();
                for c in self.raid_zone_clients(rid) {
                    if let Some(cl) = self.entity.clients.get_mut(&c) {
                        cl.message_string_args(CYAN, RAID_NO_LONGER_MARKED, &[&npc_name]);
                    }
                }
                if let Some(r) = self.raids.raids.get_mut(&rid) {
                    r.marked[i] = MarkedNpc::default();
                }
                self.raid_db_exec(format!(
                    "UPDATE {} SET marked_npc_{n}_entity_id = 0, marked_npc_{n}_zone_id = 0, marked_npc_{n}_instance_id = 0 WHERE raidid = {rid}",
                    self.db.t("raid_details"),
                    n = i + 1
                ))
                .await;
            }
        }
        self.raid_queue_all(rid, OP_RaidClearNPCMarks, &mark_packet(0, 0, b""));
        self.update_raid_marked_xtargets(rid);
    }

    /// A mob left the zone: no raid marks it any more (the C++ leaves the stale id until the
    /// next update; here the id could be reused, so it goes now, in memory).
    pub(crate) fn raids_unmark_npc(&mut self, id: u16) {
        // a mark made in another zone names an id of that zone
        let (zone, inst) = self.raid_zone_ident_of(0);
        let here = |m: &MarkedNpc| m.entity_id == id && m.zone_id == zone && m.instance_id == inst;
        let rids: Vec<u32> = self
            .raids
            .raids
            .iter()
            .filter(|(_, r)| r.marked.iter().any(here))
            .map(|(&k, _)| k)
            .collect();
        for rid in rids {
            if let Some(r) = self.raids.raids.get_mut(&rid) {
                for m in r.marked.iter_mut().filter(|m| here(m)) {
                    *m = MarkedNpc::default();
                }
            }
            self.update_raid_marked_xtargets(rid);
        }
    }

    /// A raid member's target changed (Mob::SetTarget): the assist and mark slots, the assist
    /// target.
    pub(crate) fn raid_target_changed(&mut self, client: u16) {
        if let Some(rid) = self.raid_of_client(client) {
            self.update_raid_xtargets(rid);
            self.raid_send_assist_target(rid);
        }
    }

    // ---- client packets ----

    /// Handle_OP_RaidDelegateAbility
    pub(crate) async fn handle_raid_delegate_ability(&mut self, id: u16, d: &[u8]) {
        let Some(das) = pod::read::<crate::group_roles::DelegateAbility_Struct>(d)
            .filter(|_| d.len() == size_of::<crate::group_roles::DelegateAbility_Struct>())
        else {
            return;
        };
        let Some(rid) = self.raid_of_client(id) else {
            return;
        };
        let name = String::from_utf8_lossy(&pod::cstr(&das.name)).to_string();
        match das.delegate_ability {
            RAID_DELEGATE_MAIN_ASSIST => self.raid_delegate_assist(rid, Some(id), &name).await,
            RAID_DELEGATE_MAIN_MARKER => self.raid_delegate_mark(rid, Some(id), &name).await,
            _ => {}
        }
    }

    /// Handle_OP_RaidClearNPCMarks
    pub(crate) async fn handle_raid_clear_npc_marks(&mut self, id: u16, d: &[u8]) {
        if d.is_empty() {
            self.raid_clear_npc_marks(id).await;
        }
    }

    /// The raid XTarget types of `Handle_OP_XTargetRequest`: the slot is filled from the raid.
    pub(crate) fn raid_xtarget_request(&mut self, id: u16, ty: u32) {
        // `GetRaid()` is null until `CompleteConnect` has put the client in its raid
        if !self.entity.clients.get(&id).is_some_and(|c| c.connected()) {
            return;
        }
        let Some(rid) = self.raid_of_client(id) else {
            return;
        };
        let assisters = self.raid_assisters(rid);
        match ty {
            kind::RAID_ASSIST1..=kind::RAID_ASSIST3 => {
                let n = (ty - kind::RAID_ASSIST1) as usize;
                if let Some(m) = self.entity.by_name(assisters[n].as_bytes()) {
                    self.update_xtarget_type(id, ty, Some(m), Some(assisters[n].as_bytes()));
                }
            }
            kind::RAID_ASSIST1_TARGET..=kind::RAID_ASSIST3_TARGET => {
                let n = (ty - kind::RAID_ASSIST1_TARGET) as usize;
                let t = self
                    .entity
                    .by_name(assisters[n].as_bytes())
                    .and_then(|m| self.mob_target(m));
                if let Some(t) = t {
                    let name = self.mob_clean_name_bytes(t).unwrap_or_default();
                    self.update_xtarget_type(id, ty, Some(t), Some(&name));
                }
            }
            kind::RAID_MARK_TARGET1..=kind::RAID_MARK_TARGET3 => {
                let n = (ty - kind::RAID_MARK_TARGET1) as usize;
                let e = self
                    .raids
                    .raids
                    .get(&rid)
                    .map_or(0, |r| r.marked[n].entity_id);
                if e != 0 && self.entity.npcs.contains_key(&e) {
                    let name = self.mob_clean_name_bytes(e).unwrap_or_default();
                    self.update_xtarget_type(id, ty, Some(e), Some(&name));
                }
            }
            _ => {}
        }
    }
}

/// `DelegateAbility_Struct` with a member number.
fn delegate_packet_full(
    ability: u32,
    member_number: u32,
    action: u32,
    entity: u32,
    name: &str,
) -> Vec<u8> {
    let mut p = delegate_packet(ability, action, entity, name);
    p[4..8].copy_from_slice(&member_number.to_le_bytes());
    p
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::raids::{Raid, RaidMember};

    /// A raid of three clients (Raid0 leads) and an orc; every client has one slot per raid
    /// XTarget type.
    fn fixture() -> (Server, [u16; 3], u16, u32) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = [0u16; 3];
        let mut raid = Raid::new(7, "Raid0");
        for (i, id) in ids.iter_mut().enumerate() {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = format!("Raid{i}").into_bytes();
            c.xt.max = 9;
            for (slot, k) in raid_xtarget_types().iter().enumerate() {
                c.xt.slots[slot].kind = *k;
            }
            *id = s.entity.add_client(c);
            raid.members.push(RaidMember {
                name: format!("Raid{i}"),
                character_id: i as u32 + 1,
                group: 0,
                class: 1,
                level: 20,
                is_raid_leader: i == 0,
                ..Default::default()
            });
        }
        s.raids.raids.insert(7, raid);
        let t = NpcType {
            name: "Orc_a".into(),
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        (s, ids, npc, 7)
    }

    fn out(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        s.entity
            .clients
            .get(&id)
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

    /// A member that is (re)added to the raid with a main assist and marker role: every
    /// member in the zone is told both roles again. Before, only the member row was sent.
    #[tokio::test]
    async fn readded_member_brings_its_assist_and_mark_roles() {
        let (mut s, [leader, b, _c], _npc, rid) = fixture();
        {
            let m = s.raids.raids.get_mut(&rid).unwrap();
            let r = m.members.iter_mut().find(|m| m.name == "Raid1").unwrap();
            r.main_assister = 1;
            r.main_marker = 2;
        }
        s.send_raid_add_all(rid, "Raid1");
        for id in [leader, b] {
            let p = out(&mut s, id, OP_RaidDelegateAbility);
            let abilities: Vec<u32> = p
                .iter()
                .map(|p| u32::from_le_bytes(p[..4].try_into().unwrap()))
                .collect();
            assert_eq!(abilities, [3, 4]);
            assert_eq!(
                u32::from_le_bytes(p[0][20..24].try_into().unwrap()),
                u32::from(b)
            );
        }
    }

    #[tokio::test]
    async fn assisters_are_delegated_up_to_three_and_toggled_off() {
        let (mut s, [leader, b, _c], npc, rid) = fixture();
        // Raid1 assists the raid: everybody is told, slot 1
        s.raid_delegate_assist(rid, Some(leader), "Raid1").await;
        assert_eq!(
            s.raids.raids[&rid].member("Raid1").unwrap().main_assister,
            1
        );
        for id in [leader, b] {
            let p = out(&mut s, id, OP_RaidDelegateAbility);
            assert_eq!(p.len(), 1);
            assert_eq!(p[0].len(), 92);
            assert_eq!(u32::from_le_bytes(p[0][..4].try_into().unwrap()), 3);
            assert_eq!(
                u32::from_le_bytes(p[0][8..12].try_into().unwrap()),
                0,
                "set"
            );
            assert_eq!(
                u32::from_le_bytes(p[0][20..24].try_into().unwrap()),
                u32::from(b)
            );
            assert_eq!(&p[0][28..33], b"Raid1");
            assert_eq!(slot(&s, id, kind::RAID_ASSIST1), b);
        }
        // the assister targets the orc: the target slots and OP_SetGroupTarget follow
        s.entity.clients.get_mut(&b).unwrap().combat.target = Some(npc);
        s.client_target_changed(b);
        assert_eq!(slot(&s, leader, kind::RAID_ASSIST1_TARGET), npc);
        let p = out(&mut s, leader, OP_SetGroupTarget);
        assert_eq!(
            u32::from_le_bytes(p.last().unwrap()[..4].try_into().unwrap()),
            u32::from(npc)
        );
        assert_eq!(
            u32::from_le_bytes(p.last().unwrap()[4..8].try_into().unwrap()),
            1
        );
        // the same delegation again clears it
        s.raid_delegate_assist(rid, Some(leader), "Raid1").await;
        assert_eq!(
            s.raids.raids[&rid].member("Raid1").unwrap().main_assister,
            0
        );
        assert_eq!(slot(&s, leader, kind::RAID_ASSIST1), 0);
        assert_eq!(slot(&s, leader, kind::RAID_ASSIST1_TARGET), 0);
        // a player that is not in the raid is refused
        s.raid_delegate_assist(rid, Some(leader), "Nobody").await;
    }

    #[tokio::test]
    async fn the_leader_and_markers_mark_and_markers_clear() {
        let (mut s, [leader, b, c], npc, rid) = fixture();
        // a plain member may not mark
        s.raid_mark_npc(b, npc, 1).await;
        assert_eq!(s.raids.raids[&rid].marked[0].entity_id, 0);
        // the leader may
        s.raid_mark_npc(leader, npc, 2).await;
        let m = s.raids.raids[&rid].marked[1];
        assert_eq!(m.entity_id, npc);
        for id in [leader, b, c] {
            let p = out(&mut s, id, OP_MarkRaidNPC);
            assert_eq!(p.len(), 1);
            assert_eq!(u32::from_le_bytes(p[0][4..8].try_into().unwrap()), 2);
            assert_eq!(slot(&s, id, kind::RAID_MARK_TARGET2), npc);
        }
        // Raid2 is delegated the marker role and clears the mark; Raid1 is not a marker
        s.raid_clear_npc_marks(b).await;
        assert_eq!(s.raids.raids[&rid].marked[1].entity_id, npc);
        s.raid_delegate_mark(rid, Some(leader), "Raid2").await;
        assert_eq!(s.raids.raids[&rid].member("Raid2").unwrap().main_marker, 1);
        s.raid_clear_npc_marks(c).await;
        assert_eq!(s.raids.raids[&rid].marked[1], MarkedNpc::default());
        assert_eq!(slot(&s, b, kind::RAID_MARK_TARGET2), 0);
        assert!(!out(&mut s, b, OP_RaidClearNPCMarks).is_empty());
        // the marker may mark now
        s.raid_mark_npc(c, npc, 3).await;
        assert_eq!(s.raids.raids[&rid].marked[2].entity_id, npc);
        // a mob that leaves the zone is unmarked
        s.remove_entity(npc, Some(1));
        assert_eq!(s.raids.raids[&rid].marked[2], MarkedNpc::default());
        assert_eq!(slot(&s, leader, kind::RAID_MARK_TARGET3), 0);
    }

    #[tokio::test]
    async fn a_leaving_assister_loses_the_role_and_the_slots() {
        let (mut s, [leader, b, _], _npc, rid) = fixture();
        s.raid_delegate_assist(rid, Some(leader), "Raid1").await;
        s.raid_delegate_mark(rid, Some(leader), "Raid1").await;
        assert_eq!(s.raids.raids[&rid].member("Raid1").unwrap().main_marker, 1);
        s.raid_remove_member(rid, "Raid1").await;
        let r = &s.raids.raids[&rid];
        assert!(r.member("Raid1").is_none());
        assert!(
            r.members
                .iter()
                .all(|m| m.main_assister == 0 && m.main_marker == 0)
        );
        assert_eq!(slot(&s, leader, kind::RAID_ASSIST1), 0);
        assert_eq!(slot(&s, b, kind::RAID_ASSIST1), 0);
    }

    #[test]
    fn the_roles_survive_a_database_round_trip_row() {
        let m = RaidMember {
            name: "Raid1".into(),
            main_assister: 2,
            main_marker: 3,
            ..Default::default()
        };
        let row = crate::raids::db_member_row(7, &m);
        assert_eq!((row.is_assister, row.is_marker), (2, 3));
    }

    /// `Mob::SetTarget` returns at once for the target a mob has (mob.cpp:5512-5514): a raid member that targets again what it
    /// targets is sent no assist target (and no health bar), one that targets it anew is.
    #[tokio::test]
    async fn targeting_the_same_mob_again_sends_no_assist_target() {
        let (mut s, [leader, b, _c], npc, rid) = fixture();
        s.raid_delegate_assist(rid, Some(leader), "Raid1").await;
        s.entity.clients.get_mut(&b).unwrap().combat.target = Some(npc);
        s.client_target_changed(b);
        let target = u32::from(npc).to_le_bytes();
        let sent = |s: &mut Server, op: eq_rof2::EmuOp| {
            let n = out(s, leader, op).len();
            s.entity.clients.get_mut(&leader).unwrap().outbox.clear();
            n
        };
        s.entity.clients.get_mut(&leader).unwrap().outbox.clear();
        // a first target: the health bar and the assist target
        s.handle_melee_target(leader, OP_TargetMouse, &target);
        assert_eq!(out(&mut s, leader, OP_MobHealth).len(), 1, "the health bar");
        assert_eq!(sent(&mut s, OP_SetGroupTarget), 1);
        s.entity.clients.get_mut(&leader).unwrap().outbox.clear();
        // the same again
        s.handle_melee_target(leader, OP_TargetMouse, &target);
        assert_eq!(
            out(&mut s, leader, OP_SetGroupTarget).len(),
            0,
            "no assist target for the target it has"
        );
        assert_eq!(
            out(&mut s, leader, OP_MobHealth).len(),
            0,
            "no health bar either"
        );
        assert_eq!(
            out(&mut s, leader, OP_XTargetResponse).len(),
            0,
            "no extended target update"
        );
        // the NPC is beyond the clip plane now: the hack check drops the target, a change for the raid's assist target
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.newzone_data.maxclip = 100.0;
        s.zone = Some(z);
        // an extended target may be targeted from anywhere
        s.entity.clients.get_mut(&leader).unwrap().xt.max = 0;
        s.entity.npcs.get_mut(&npc).unwrap().position = [1000.0, 0.0, 0.0, 0.0];
        s.entity.clients.get_mut(&leader).unwrap().outbox.clear();
        s.handle_melee_target(leader, OP_TargetMouse, &target);
        assert_eq!(s.entity.clients[&leader].combat.target, None);
        assert_eq!(
            out(&mut s, leader, OP_SetGroupTarget).len(),
            1,
            "the dropped target is a change"
        );
    }
}
