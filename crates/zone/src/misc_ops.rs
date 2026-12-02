//! Client opcodes of the audit C list that are small: `OP_GroupMakeLeader` (/makeleader),
//! `OP_ItemName`, `OP_LeadershipExpToggle` and the opcodes upstream ignores (client_packet.cpp) - upstream
//! 1d9cb5c. Not ported: `OP_GroupMentor` (the group's mentor needs the exp split), `OP_HideCorpse` and
//! `OP_ConsiderCorpse` (corpse visibility and the corpse consider), `OP_RemoveTrap` and `OP_UpdateAura`
//! (auras and traps), `OP_PurchaseLeadershipAA`, `OP_FindPersonRequest` (needs the map), `OP_TaskHistoryRequest`.

use crate::Server;
use crate::inventory::chat_color;

/// `LEADERSHIP_EXP_ON`, `LEADERSHIP_EXP_OFF`
const LEADERSHIP_EXP_ON: u32 = 8653;
const LEADERSHIP_EXP_OFF: u32 = 8654;

impl Server {
    /// Handle_OP_GroupMakeLeader: GroupMakeLeader_Struct {unknown; current[64]; new[64]; ...}. Only the group's
    /// leader can name a new one, and only a member of the group.
    pub(crate) async fn handle_group_make_leader(&mut self, id: u16, d: &[u8]) {
        if d.len() != 456 {
            return;
        }
        let name: Vec<u8> = d[68..132]
            .iter()
            .take_while(|c| **c != 0)
            .copied()
            .collect();
        // the same change as the group window's make-leader (OP_GroupUpdate action 8)
        let mut p = vec![0u8; 4 + 64];
        p[0..4].copy_from_slice(&crate::groups::GROUP_ACT_MAKE_LEADER.to_le_bytes());
        p[4..4 + name.len().min(63)].copy_from_slice(&name[..name.len().min(63)]);
        self.handle_group_update(id, &p).await;
    }

    /// Handle_OP_ItemName: the name of an item id, in the same struct.
    pub(crate) fn handle_item_name(&mut self, id: u16, d: &[u8]) {
        if d.len() != 72 {
            return;
        }
        let item_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Some(item) = self.get_item(item_id) else {
            return;
        };
        let mut p = vec![0u8; 72];
        let n: Vec<u8> = item
            .Name
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect();
        p[8..8 + n.len().min(63)].copy_from_slice(&n[..n.len().min(63)]);
        if let Some(c) = self.cl(id) {
            c.queue(eq_rof2::ops::OP_ItemName, p);
        }
    }

    /// ServerOP_HotReloadQuests: HotReloadQuestsStruct {zone_short_name[200]}. The zone named (or every zone
    /// with the rule `HotReload:QuestsAutoReloadGlobalScripts` for "all") reloads its quest scripts.
    /// (Upstream queues the reload for the next loop; and for "all" without the rule it only offers the GMs a
    /// link to `#reload quest`; here the GMs are not told.)
    pub(crate) fn world_hot_reload_quests(&mut self, d: &[u8]) {
        if d.len() < 200 {
            return;
        }
        let name: String = d[..200]
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as char)
            .collect();
        let Some(local) = self.zone.as_ref().map(|z| z.short_name.clone()) else {
            return;
        };
        let global = name == "all" && self.rules.b("HotReload:QuestsAutoReloadGlobalScripts");
        if name.eq_ignore_ascii_case(&local) || global {
            self.quests_stop();
            self.quests_start();
        }
    }

    /// Handle_OP_LeadershipExpToggle: one byte, on or off.
    pub(crate) async fn handle_leadership_exp_toggle(&mut self, id: u16, d: &[u8]) {
        if d.len() != 1 {
            return;
        }
        let on = d[0] != 0;
        if let Some(c) = self.cl(id) {
            c.pp.leadAAActive = u32::from(on);
            c.message_string(
                chat_color::YELLOW,
                if on {
                    LEADERSHIP_EXP_ON
                } else {
                    LEADERSHIP_EXP_OFF
                },
            );
        }
        self.client_save(id, 0).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;

    fn client(s: &mut Server) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        id
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_leadership_toggle_sets_the_flag_and_says_so() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let id = client(&mut s);
        s.handle_leadership_exp_toggle(id, &[1]).await;
        assert_eq!({ s.cl(id).unwrap().pp.leadAAActive }, 1);
        s.handle_leadership_exp_toggle(id, &[0]).await;
        assert_eq!({ s.cl(id).unwrap().pp.leadAAActive }, 0);
        // a wrong size changes nothing
        s.handle_leadership_exp_toggle(id, &[1, 1]).await;
        assert_eq!({ s.cl(id).unwrap().pp.leadAAActive }, 0);
        assert_eq!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage
                    || *op == eq_rof2::ops::OP_SimpleMessage)
                .count(),
            2
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_quest_reload_for_another_zone_or_a_bad_size_does_nothing() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        s.world_hot_reload_quests(&[0u8; 200]);
        s.world_hot_reload_quests(&[0u8; 3]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_hostile_make_leader_or_item_name_changes_nothing() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let id = client(&mut s);
        // no group, short and long packets: no panic, no change
        s.handle_group_make_leader(id, &[0u8; 456]).await;
        s.handle_group_make_leader(id, &[0u8; 10]).await;
        s.handle_item_name(id, &[0u8; 72]);
        s.handle_item_name(id, &[0u8; 3]);
        assert!(s.cl(id).unwrap().outbox.is_empty());
    }
}
