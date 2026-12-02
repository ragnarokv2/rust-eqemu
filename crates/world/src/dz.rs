//! DynamicZoneManager::HandleZoneMessage (world/dynamic_zone_manager.cpp), the routing half.
//!
//! shortcut: world's copy of every dynamic zone (DynamicZone cache, cereal-loaded from
//! ServerOP_DzCreated, expiry timers, member status replies) is not ported. Messages that only
//! route to a character's zone are handled as in the C++; messages where world updates its cache
//! and then broadcasts are broadcast unchanged; the ones that need world's cache to answer
//! (DzCreated, DzGetMemberStatuses, DzGetBulkMemberStatuses, DzSetSecondsRemaining) are dropped.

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
                if let Some(s) = self
                    .find_character(&name_at(10))
                    .and_then(|c| self.cle(c))
                    .and_then(|c| c.server)
                {
                    // is_success needs world's dynamic zone cache (not ported): left as sent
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
            | ops::DzUpdateMemberStatus
            | ops::DzLock
            | ops::DzReplayOnJoin
            | ops::DzLockout
            | ops::DzLockoutDuration => self.zones_send_all(op, p),
            ops::DzMovePC => {
                // ServerDzMovePC_Struct: dz_id, sender_zone_id u16, sender_instance_id u16, char_id
                // the C++ checks the character is a member first (needs the cache): not checked
                if p.len() >= 8 {
                    let zone = u16::from_le_bytes([p[4], p[5]]) as u32;
                    let inst = u16::from_le_bytes([p[6], p[7]]) as u32;
                    self.zones_send_to_zone_instance(zone, inst, op, p);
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
