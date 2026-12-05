//! DynamicZoneManager::HandleZoneMessage (world/dynamic_zone_manager.cpp), the routing half.
//!
//! shortcut: world's copy of every dynamic zone (DynamicZone cache, cereal-loaded from
//! ServerOP_DzCreated) is not ported; the expiry pass, warnings, leader check, seconds remaining and member
//! statuses are done from the database (dz_process.rs). Messages that only
//! route to a character's zone are handled as in the C++; messages where world updates its cache
//! and then broadcasts are broadcast unchanged; the ones that need world's cache to answer
//! (DzCreated, DzGetBulkMemberStatuses) are dropped.

use crate::ops;
use crate::text::cstr_at;
use crate::world::World;

impl World {
    pub async fn dz_zone_message(&mut self, op: u16, p: &[u8]) {
        let name_at = |o: usize| {
            p.get(o..o + 64)
                .map(|b| cstr_at(b).to_vec())
                .unwrap_or_default()
        };
        let u32_at = |o: usize| {
            p.get(o..o + 4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        match op {
            // ServerDzCommand_Struct: dz_id u32, is_char_online u8, requester[64], target[64], ...
            ops::DzAddPlayer => {
                if p.len() < 133 {
                    return;
                }
                let target = self
                    .find_character(&name_at(69))
                    .and_then(|c| self.cle(c))
                    .and_then(|c| c.server);
                if let Some(s) = target {
                    let mut b = p.to_vec();
                    b[4] = 1;
                    self.zone_send(s, op, &b);
                } else if let Some(s) = self
                    .find_character(&name_at(5))
                    .and_then(|c| self.cle(c))
                    .and_then(|c| c.server)
                {
                    self.zone_send(s, op, p);
                }
            }
            ops::DzSaveInvite => {
                if p.len() < 133 {
                    return;
                }
                if let Some(c) = self.find_character(&name_at(69))
                    && let Some(c) = self.cle_mut(c)
                {
                    let mut b = p.to_vec();
                    b[4] = 1;
                    c.dz_invite = Some((ops::DzAddPlayer, b));
                }
            }
            ops::DzRequestInvite => {
                if let Some(c) = self.find_cle_by_character_id(u32_at(0))
                    && let Some(c) = self.cle_mut(c)
                {
                    let inv = c.dz_invite.take();
                    let s = c.server;
                    if let (Some((op, b)), Some(s)) = (inv, s) {
                        self.zone_send(s, op, &b);
                    }
                }
            }
            // ServerDzCommandMakeLeader_Struct: dz_id, requester_id, is_online, is_success, name[64]
            ops::DzMakeLeader => {
                if p.len() < 74 {
                    return;
                }
                let mut b = p.to_vec();
                let mut new_zs = None;
                let new_leader = self.find_character(&name_at(10));
                if let Some(c) = new_leader.and_then(|c| self.cle(c))
                    && let Some(s) = c.server
                {
                    let char_id = c.char_id;
                    // only the current leader may hand the lead on, and only to a member
                    let is_leader = self
                        .db
                        .rows(&format!(
                            "SELECT leader_id FROM {} WHERE id = {}",
                            self.db.t("dynamic_zones"),
                            u32_at(0)
                        ))
                        .await
                        .first()
                        .and_then(|r| r.get::<Option<i64>, _>(0).flatten())
                        .is_some_and(|l| l as u32 == u32_at(4));
                    if is_leader {
                        b[9] = u8::from(self.dz_set_new_leader(u32_at(0), char_id).await);
                    }
                    b[8] = 1;
                    new_zs = Some(s);
                    self.zone_send(s, op, &b);
                }
                if let Some(s) = self
                    .find_cle_by_character_id(u32_at(4))
                    .and_then(|c| self.cle(c))
                    .and_then(|c| c.server)
                    && Some(s) != new_zs
                {
                    self.zone_send(s, op, &b);
                }
            }
            // ServerDzCharacterLockout_Struct: remove u8, char_id u32, ...
            ops::DzCharacterLockout => {
                let id = p
                    .get(1..5)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                if let Some(s) = self
                    .find_cle_by_character_id(id)
                    .and_then(|c| self.cle(c))
                    .and_then(|c| c.server)
                {
                    self.zone_send(s, op, p);
                }
            }
            ops::DzSetCompass
            | ops::DzSetSafeReturn
            | ops::DzSetZoneIn
            | ops::DzSetSwitchID
            | ops::DzAddRemoveMember
            | ops::DzSwapMembers
            | ops::DzRemoveAllMembers
            | ops::DzLock
            | ops::DzReplayOnJoin
            | ops::DzLockout
            | ops::DzLockoutDuration => self.zones_send_all(op, p),
            // ServerDzMemberStatus_Struct: dz_id, sender zone u32, sender instance u16, status u8, character_id
            ops::DzUpdateMemberStatus => {
                self.zones_send_all(op, p);
                if p.len() >= 15 {
                    self.dz_member_status_changed(u32_at(0), u32_at(11), p[10])
                        .await;
                }
            }
            ops::DzMovePC => {
                // ServerDzMovePC_Struct: dz_id, sender_zone_id u16, sender_instance_id u16, char_id: only
                // a member is moved
                if p.len() >= 12
                    && self
                        .dz_row(u32_at(0))
                        .await
                        .is_some_and(|(_, m)| m.contains(&u32_at(8)))
                {
                    let zone = u16::from_le_bytes([p[4], p[5]]) as u32;
                    let inst = u16::from_le_bytes([p[6], p[7]]) as u32;
                    self.zones_send_to_zone_instance(zone, inst, op, p);
                }
            }
            // ServerDzSetDuration_Struct: dz_id, seconds
            ops::DzSetSecondsRemaining => {
                if p.len() >= 8 {
                    self.dz_set_seconds_remaining(u32_at(0), u32_at(4)).await;
                }
            }
            // ServerDzID_Struct: dz_id, dz zone u16, dz instance u16, sender zone u32, sender instance u16
            ops::DzGetMemberStatuses => {
                if p.len() >= 14 {
                    let inst = u16::from_le_bytes([p[12], p[13]]);
                    self.dz_send_member_statuses(u32_at(0), u32_at(8), u32::from(inst))
                        .await;
                }
            }
            _ => eq_log::info!(
                "[dz] opcode {op:#06x} needs world's dynamic zone cache (not ported); dropped"
            ),
        }
    }

    /// SharedTaskManager::RemoveActiveInvitationByCharacterID (ClientListEntry::LeavingZone)
    pub fn shared_task_remove_invitation(&mut self, char_id: u32) {
        self.shared_tasks.remove_invitation(char_id);
    }
}
