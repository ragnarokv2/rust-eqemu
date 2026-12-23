//! Client opcodes of the audit C list that are small: `OP_GroupMakeLeader` (/makeleader),
//! `OP_ItemName`, `OP_LeadershipExpToggle` and the opcodes upstream ignores (client_packet.cpp) - upstream
//! 1d9cb5c. `OP_ConsiderCorpse` (the corpse consider) is here too; `OP_HideCorpse` (corpse visibility) and
//! `OP_TaskHistoryRequest` are ops_w3.rs, `OP_RemoveTrap` and `OP_UpdateAura`
//! aura.rs, `OP_FindPersonRequest` find_person.rs.

use crate::Server;
use crate::inventory::chat_color;

/// string ids of the corpse consider (string_ids.h) and `Chat::NPCQuestSay`
const CORPSE_TOO_OLD: u32 = 231;
const CORPSE_REZ_TIME_HOUR: u32 = 491;
const CORPSE_REZ_TIME_MINUTE: u32 = 492;
const CORPSE_DECAY_TIME_DAY: u32 = 493;
const CORPSE_DECAY_TIME_HOUR: u32 = 494;
const CORPSE_DECAY_TIME_MINUTE: u32 = 495;
const CORPSE_DECAY_NOW: u32 = 1227;
const NPC_QUEST_SAY: u32 = 10;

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
    /// The reload is queued for `process_quest_hot_reload`; for "all" without the rule the GMs (status 10 and up)
    /// are told to reload (upstream offers saylinks for `#reload quest` and `#reload world 1`).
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
            self.quest_hot_reload_queued = true;
        } else if name == "all" {
            for c in self.entity.clients.values_mut().filter(|c| c.admin >= 10) {
                c.message(
                    chat_color::YELLOW,
                    "A quest, plugin, or global script has changed. Reload: [#reload quest] (locally) [#reload world 1] (globally)",
                );
            }
        }
    }

    /// `Zone::Process` hot reload check (every second): a queued reload runs `ZoneReload::HotReloadQuests`
    /// (quests reload, timers reset with `HotReload:QuestsResetTimersWithReload`, `Zone::Repop` with
    /// `HotReload:QuestsRepopWithReload`), and with `HotReload:QuestsRepopWhenPlayersNotInCombat` it waits until no
    /// client has aggro.
    pub(crate) async fn process_quest_hot_reload(&mut self) {
        if !self.hot_reload_timer.check() || !self.quest_hot_reload_queued {
            return;
        }
        if self.rules.b("HotReload:QuestsRepopWhenPlayersNotInCombat")
            && self
                .entity
                .clients
                .values()
                .any(|c| c.vitals.aggro_count > 0)
        {
            return;
        }
        let reset = self.rules.b("HotReload:QuestsResetTimersWithReload");
        // entity_list.ClearAreas (zone_reload.cpp:26)
        self.quest_prox.areas.clear();
        self.quests_load(reset);
        // what the init scripts spawned is in the zone before the repop, as in the C++
        self.quest_flush_boxed().await;
        if self.rules.b("HotReload:QuestsRepopWithReload") {
            Box::pin(self.zone_repop(false)).await;
        }
        self.quest_hot_reload_queued = false;
    }

    /// Handle_OP_ConsiderCorpse: Consider_Struct {playerid, targetid, ...}: how long an NPC corpse has to decay,
    /// and for a player corpse how long it can be resurrected and how long it has to decay.
    /// (EVENT_CONSIDER_CORPSE is not raised.)
    pub(crate) fn handle_consider_corpse(&mut self, id: u16, d: &[u8]) {
        if d.len() != 28 {
            return;
        }
        let target = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) as u16;
        if !self.entity.corpses.contains_key(&target) {
            return;
        }
        // EVENT_CONSIDER_CORPSE: a script that answers non-zero ends the consider
        if self
            .quests
            .as_ref()
            .is_some_and(|q| q.event_mentioned("consider_corpse"))
            && self.quest_event_player_ex(
                crate::quest::Event::ConsiderCorpse,
                id,
                &target.to_string(),
                0,
                None,
                Some(eq_quest_lua::EntRef::corpse(u32::from(target))),
            ) != 0
        {
            return;
        }
        let Some(cp) = self.entity.corpses.get(&target) else {
            return;
        };
        let decay = cp.decay.remaining();
        // (rez time, rezzed) of a player corpse
        let player = cp.player.as_ref().map(|p| {
            let rez = if p.rez_timer.enabled() {
                p.rez_timer.remaining()
            } else {
                0
            };
            (rez, p.rezzed)
        });
        let n = |v: u32| v.to_string().into_bytes();
        let Some(c) = self.cl(id) else { return };
        let white = chat_color::WHITE;
        let split = |ms: u32| {
            (
                ms / 1000 % 60,
                ms / 60_000 % 60,
                ms / 3_600_000 % 24,
                ms / 86_400_000,
            )
        };
        match player {
            None => {
                if decay != 0 {
                    let (s, m, _, _) = split(decay);
                    c.message_string_args(NPC_QUEST_SAY, CORPSE_DECAY_TIME_MINUTE, &[&n(m), &n(s)]);
                } else {
                    c.message_string(NPC_QUEST_SAY, CORPSE_DECAY_NOW);
                }
            }
            Some((rez, rezzed)) => {
                if !rezzed {
                    if rez > 0 {
                        let (s, m, h, _) = split(rez);
                        if h != 0 {
                            c.message_string_args(
                                white,
                                CORPSE_REZ_TIME_HOUR,
                                &[&n(h), &n(m), &n(s)],
                            );
                        } else {
                            c.message_string_args(white, CORPSE_REZ_TIME_MINUTE, &[&n(m), &n(s)]);
                        }
                    } else {
                        c.message_string(white, CORPSE_TOO_OLD);
                    }
                } else {
                    c.message(white, "This corpse has already accepted a resurrection.");
                }
                if decay != 0 {
                    let (s, m, h, dd) = split(decay);
                    if dd != 0 {
                        c.message_string_args(
                            white,
                            CORPSE_DECAY_TIME_DAY,
                            &[&n(dd), &n(h), &n(m), &n(s)],
                        );
                    } else if h != 0 {
                        c.message_string_args(
                            white,
                            CORPSE_DECAY_TIME_HOUR,
                            &[&n(h), &n(m), &n(s)],
                        );
                    } else {
                        c.message_string_args(white, CORPSE_DECAY_TIME_MINUTE, &[&n(m), &n(s)]);
                    }
                } else {
                    c.message_string(white, CORPSE_DECAY_NOW);
                }
            }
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

    #[tokio::test(flavor = "current_thread")]
    async fn considering_a_corpse_says_its_decay_and_nothing_for_other_targets() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let id = client(&mut s);
        let mut d = vec![0u8; 28];
        d[4..8].copy_from_slice(&999u32.to_le_bytes());
        // not a corpse, and a wrong size: nothing
        s.handle_consider_corpse(id, &d);
        s.handle_consider_corpse(id, &d[..10]);
        assert!(s.cl(id).unwrap().outbox.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_npc_corpse_says_when_it_decays() {
        use crate::death::Corpse;
        use crate::timer::Timer;
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let id = client(&mut s);
        let corpse = |decay_ms: u32| Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: Timer::new(decay_ms),
            loot: crate::corpse::CorpseLoot::empty(10, 1000),
            player: None,
        };
        s.entity.corpses.insert(500, corpse(125_000));
        s.entity.corpses.insert(501, corpse(1));
        let mut d = vec![0u8; 28];
        d[4..8].copy_from_slice(&500u32.to_le_bytes());
        s.handle_consider_corpse(id, &d);
        let said: Vec<_> = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .map(|(op, p)| (*op, p.clone()))
            .collect();
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0, eq_rof2::ops::OP_FormattedMessage);
        // string 495 with "2" and "5" (125 s = 2 minutes 5 seconds, a moment less)
        assert_eq!(&said[0].1[4..8], &495u32.to_le_bytes());
        assert!(said[0].1.windows(2).any(|w| w == b"2\0"));
    }

    /// `Zone::Process` hot reload: the world's request only queues the reload; it runs on the 1 s timer, and with
    /// `HotReload:QuestsRepopWhenPlayersNotInCombat` not while a client has aggro.
    #[tokio::test(flavor = "current_thread")]
    async fn a_queued_quest_reload_waits_for_the_timer_and_for_combat() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        s.rules.set("HotReload:QuestsRepopWithReload", "false");
        s.rules
            .set("HotReload:QuestsRepopWhenPlayersNotInCombat", "true");
        let id = client(&mut s);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut req = [0u8; 200];
        req[..7].copy_from_slice(b"qeynos2");
        s.world_hot_reload_quests(&req);
        assert!(s.quest_hot_reload_queued);
        s.entity.clients.get_mut(&id).unwrap().vitals.aggro_count = 1;
        crate::timer::set_for_test(10_000);
        s.process_quest_hot_reload().await;
        assert!(s.quest_hot_reload_queued, "a client is in combat");
        s.entity.clients.get_mut(&id).unwrap().vitals.aggro_count = 0;
        crate::timer::set_for_test(12_000);
        s.process_quest_hot_reload().await;
        assert!(!s.quest_hot_reload_queued, "done once nobody fights");
        // another zone's request is not queued
        req[..8].copy_from_slice(b"freportw");
        s.world_hot_reload_quests(&req);
        assert!(!s.quest_hot_reload_queued);
    }
}
