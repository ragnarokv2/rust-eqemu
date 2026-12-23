//! Auto AFK and idle (`Character:EnableAutoAFK`): `Client::CheckAutoIdleAFK`, `SetAFK`, `ResetAFKTimer`,
//! `SyncWorldPositionsToClient` and `IsFilteredAFKPacket` of zone/client.cpp and client_packet.cpp.
//!
//! A client that stands still longer than `Character:SecondsBeforeIdle*Zone` is idle (the position updates
//! sent to it stop with `Character:AutoIdleFilterPackets`), longer than `SecondsBeforeAFK*Zone` it is AFK
//! (the AFK flag of its spawn). Moving, or an action that resets the timer (a spell, a chat line that is not
//! the automatic AFK reply, moving an item, auto attack, the /afk toggle), ends both. Combat zones use the
//! `*CombatZone` seconds, a zone without combat or with suspended buffs the `*NonCombatZone` ones.

use std::collections::HashMap;

use crate::Server;
use crate::timer::{Timer, current_time};

/// `AppearanceType::AFK`
pub(crate) const APPEARANCE_AFK: u16 = 24;

/// What `Client` keeps for the feature (`m_is_afk`, `m_is_idle`, `m_is_manual_afk`, `m_afk_reset`,
/// `m_last_moved`, `afk_toggle_timer`), per client entity id.
pub(crate) struct AfkState {
    character_id: u32,
    pub idle: bool,
    pub afk: bool,
    manual: bool,
    reset: bool,
    last_moved: u32,
    toggle: Timer,
}

impl AfkState {
    fn new(character_id: u32) -> Self {
        // the C++ starts the timer with the Client, so it has run out before the first /afk
        let mut toggle = Timer::new(250);
        toggle.trigger();
        AfkState {
            character_id,
            idle: false,
            afk: false,
            manual: false,
            reset: false,
            last_moved: current_time(),
            toggle,
        }
    }
}

#[derive(Default)]
pub(crate) struct Afk {
    pub states: HashMap<u16, AfkState>,
}

impl Server {
    fn afk_state(&mut self, id: u16) -> Option<&mut AfkState> {
        let cid = self.entity.clients.get(&id)?.character_id;
        let st = self
            .afk
            .states
            .entry(id)
            .or_insert_with(|| AfkState::new(cid));
        if st.character_id != cid {
            *st = AfkState::new(cid);
        }
        Some(st)
    }

    /// The client is gone from the zone: its state goes with it. The entity id is given out again, and
    /// the same character coming back to the same id would find its old flags and its old time of the
    /// last move (and be set AFK at once).
    pub(crate) fn afk_forget(&mut self, id: u16) {
        self.afk.states.remove(&id);
    }

    /// The client got a new entity id (its corpse keeps the old one): the state follows the client, as
    /// `m_is_afk` and the others stay with the `Client` in the C++.
    pub(crate) fn afk_rekey(&mut self, old: u16, new: u16) {
        if let Some(st) = self.afk.states.remove(&old) {
            self.afk.states.insert(new, st);
        }
    }

    /// `Client::ResetAFKTimer`
    pub(crate) fn reset_afk_timer(&mut self, id: u16) {
        if !self.rules.b("Character:EnableAutoAFK") {
            return;
        }
        if let Some(st) = self.afk_state(id) {
            st.reset = true;
            st.last_moved = current_time();
        }
    }

    /// `Client::SetAFK`: the state, the yellow message and the appearance to the others.
    pub(crate) fn set_afk(&mut self, id: u16, afk: bool) {
        if !afk {
            self.reset_afk_timer(id);
        }
        let Some(st) = self.afk_state(id) else { return };
        if st.afk == afk {
            return;
        }
        st.afk = afk;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.is_afk = afk;
            c.message(
                crate::inventory::chat_color::YELLOW,
                if afk {
                    "You are now AFK."
                } else {
                    "You are no longer AFK."
                },
            );
        }
        self.send_appearance(id, APPEARANCE_AFK, u32::from(afk), false);
    }

    /// The AFK case of `Handle_OP_SpawnAppearance`: the client's own /afk, throttled by the 250 ms toggle
    /// timer.
    pub(crate) fn afk_appearance(&mut self, id: u16, parameter: u32) {
        let Some(st) = self.afk_state(id) else { return };
        if !st.toggle.check() {
            return;
        }
        st.afk = parameter == 1;
        st.manual = parameter == 1;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.is_afk = parameter == 1;
        }
        self.reset_afk_timer(id);
        self.send_appearance(id, APPEARANCE_AFK, parameter, false);
    }

    /// `Client::CheckAutoIdleAFK(ppu)` for a position update that carries `to` (x, y, z, heading).
    pub(crate) fn check_auto_idle_afk(&mut self, id: u16, to: [f32; 4]) {
        if !self.rules.b("Character:EnableAutoAFK") {
            return;
        }
        let non_combat = self
            .zone
            .as_ref()
            .is_some_and(|z| !z.can_combat || z.newzone_data.suspend_buffs != 0);
        let (afk_rule, idle_rule) = if non_combat {
            (
                "Character:SecondsBeforeAFKNonCombatZone",
                "Character:SecondsBeforeIdleNonCombatZone",
            )
        } else {
            (
                "Character:SecondsBeforeAFKCombatZone",
                "Character:SecondsBeforeIdleCombatZone",
            )
        };
        let seconds_before_afk = self.rules.i(afk_rule);
        // the idle time cannot be longer than the AFK time
        let seconds_before_idle = self.rules.i(idle_rule).min(seconds_before_afk);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let has_moved = c.position != to;
        let excluded_afk = c.bazaar.trader || c.buyer.active || c.get_gm();
        let excluded_idle = c.get_gm() && !non_combat;
        let now = current_time();
        let Some(st) = self.afk_state(id) else { return };
        let (triggered_reset, was_idle) = (st.reset, st.idle);
        if !has_moved && (!st.idle || !st.afk) {
            let since = i64::from(now.wrapping_sub(st.last_moved) / 1000);
            if !st.manual && !st.afk && since > i64::from(seconds_before_afk) {
                if !excluded_afk {
                    self.set_afk(id, true);
                }
                return;
            } else if !st.idle && since > i64::from(seconds_before_idle) {
                if !excluded_idle {
                    self.set_idle(id, true);
                }
                return;
            }
        }
        let Some(st) = self.afk_state(id) else { return };
        // a reset without a move keeps an idle client idle, but not AFK
        if triggered_reset && was_idle {
            st.idle = true;
        }
        let (manual, afk, idle) = (st.manual, st.afk, st.idle);
        if !manual && (has_moved || triggered_reset) && afk {
            self.set_afk(id, false);
            self.reset_afk_timer(id);
        }
        // we could be not AFK and idle at the same time
        if has_moved && idle {
            self.set_idle(id, false);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    crate::inventory::chat_color::YELLOW,
                    "You are no longer idle.",
                );
            }
            self.sync_world_positions_to_client(id);
            self.reset_afk_timer(id);
        }
        if let Some(st) = self.afk_state(id) {
            st.reset = false;
        }
    }

    /// The idle flag and what it filters (`IsFilteredAFKPacket`: `OP_ClientUpdate`, with
    /// `Character:AutoIdleFilterPackets`).
    fn set_idle(&mut self, id: u16, idle: bool) {
        let filter = idle && self.rules.b("Character:AutoIdleFilterPackets");
        if let Some(st) = self.afk_state(id) {
            st.idle = idle;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.afk_idle = filter;
            if idle {
                c.message(
                    crate::inventory::chat_color::YELLOW,
                    "You are now idle. Updates will be sent to you less frequently.",
                );
            }
        }
    }

    /// `Client::SyncWorldPositionsToClient`: everyone close sends its position again.
    fn sync_world_positions_to_client(&mut self, id: u16) {
        self.check_send_bulk_npc_positions(id, true);
        let range = self.rules.i("Range:ClientPositionUpdates") as f32;
        let Some(me) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let updates: Vec<Vec<u8>> = self
            .entity
            .clients
            .iter()
            .filter(|(other, c)| {
                **other != id && {
                    let d = [
                        c.position[0] - me[0],
                        c.position[1] - me[1],
                        c.position[2] - me[2],
                    ];
                    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() <= range
                }
            })
            .map(|(_, c)| crate::pod::to_vec(&c.make_spawn_update()))
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for u in updates {
                c.outbox.push((eq_rof2::ops::OP_ClientUpdate, u));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::client::Client;
    use crate::itest::{dead_db, server, test_zone_row};

    #[tokio::test]
    async fn the_first_afk_of_a_client_is_taken_and_a_second_at_once_is_not() {
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        let id = s.entity.add_client(c);
        s.afk_appearance(id, 1);
        assert!(s.entity.clients[&id].is_afk);
        s.afk_appearance(id, 0);
        assert!(s.entity.clients[&id].is_afk);
    }
}
