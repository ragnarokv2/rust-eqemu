//! The zone's half of an instance's life (zone.cpp Zone::Zone / Zone::Process, entity.cpp
//! GateAllClientsToSafeReturn / ExpeditionWarning / MovePlayerCorpsesToGraveyard, client.cpp
//! GoToBind / GoToDzSafeReturnOrBind): the expiry timer, the 20 s shutdown, the 1/5/15 minute
//! warnings, sending everybody out when it ends.

use eq_rof2::ops::OP_DzExpeditionEndsWarning;
use mysql_async::prelude::Queryable;

use crate::client::ZoneMode;
use crate::timer::Timer;
use crate::worldserver::chat::YELLOW;
use crate::{Server, log};

/// DZ_MINUTES_REMAIN: You only have %1 minutes remaining before this expedition comes to an end.
const DZ_MINUTES_REMAIN: u32 = 3551;

/// The warning a remaining time (ms) is at, in minutes (0 = none): the five second windows
/// below 1, 5 and 15 minutes (the C++ bounds are exclusive).
pub fn warning_minutes(remaining_ms: u32) -> u32 {
    if remaining_ms < 60_000 && remaining_ms > 55_000 {
        1
    } else if remaining_ms < 300_000 && remaining_ms > 295_000 {
        5
    } else if remaining_ms < 900_000 && remaining_ms > 895_000 {
        15
    } else {
        0
    }
}

impl Server {
    /// Zone::Zone's instance timer: the time left, at least 150 s so people zoning in can zone out
    pub(crate) async fn zone_instance_timer_init(&mut self) {
        let Some(instance_id) = self.zone.as_ref().map(|z| z.instance_id).filter(|&i| i > 0) else {
            return;
        };
        let (rem, perma) = self
            .db
            .get_time_remaining_instance(instance_id as u16)
            .await;
        let Some(z) = self.zone.as_mut() else { return };
        if perma {
            z.pers_instance = true;
            z.instance_timer = None;
        } else {
            z.instance_timer = Some(Timer::new(rem.max(150).saturating_mul(1000)));
        }
    }

    /// ServerOP_InstanceUpdateTime / Zone::SetInstanceTimer
    pub fn set_instance_timer(&mut self, new_duration: u32) {
        if let Some(t) = self.zone.as_mut().and_then(|z| z.instance_timer.as_mut()) {
            t.start(new_duration.saturating_mul(1000));
        }
    }

    /// The instance part of Zone::Process. False = the zone shuts down.
    pub(crate) async fn zone_instance_process(&mut self) -> bool {
        let Some(z) = self.zone.as_mut().filter(|z| z.instance_id > 0) else {
            return true;
        };
        let instance_id = z.instance_id;
        if z.instance_timer.is_some() && z.instance_shutdown_timer.is_none() {
            if z.instance_timer.as_mut().is_some_and(Timer::check) {
                // the expedition's members are removed first, then everybody leaves
                self.dz_instance_expired(instance_id).await;
                self.move_player_corpses_to_non_instance().await;
                self.gate_all_clients_to_safe_return();
                self.db
                    .delete_instance(instance_id as u16, &self.rules)
                    .await;
                if let Some(z) = self.zone.as_mut() {
                    z.instance_shutdown_timer = Some(Timer::new(20_000));
                }
            }
            let expedition_here = self.dz_has_expedition_here();
            let Some(z) = self.zone.as_mut() else {
                return true;
            };
            if z.instance_warning_timer.is_none() {
                let rem = z.instance_timer.as_ref().map_or(u32::MAX, Timer::remaining);
                let minutes = warning_minutes(rem);
                // an expedition's warnings come from the dynamic zone (world)
                if minutes > 0 && !expedition_here {
                    z.instance_warning_timer = Some(Timer::new(10_000));
                    self.expedition_warning(minutes);
                }
            } else if z.instance_warning_timer.as_mut().is_some_and(Timer::check) {
                z.instance_warning_timer = None;
            }
        } else if z.instance_shutdown_timer.as_mut().is_some_and(Timer::check) {
            let delay = self.rules.i("Zone:AutoShutdownDelay") as u32;
            self.start_shutdown_timer(delay);
            return false;
        }
        true
    }

    /// EntityList::ExpeditionWarning
    pub fn expedition_warning(&mut self, minutes: u32) {
        let packet = minutes.to_le_bytes().to_vec();
        let m = minutes.to_string();
        for c in self.entity.clients.values_mut() {
            c.message_string_args(YELLOW, DZ_MINUTES_REMAIN, &[m.as_bytes()]);
            c.queue(OP_DzExpeditionEndsWarning, packet.clone());
        }
    }

    /// EntityList::GateAllClientsToSafeReturn
    pub fn gate_all_clients_to_safe_return(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            self.go_to_dz_safe_return_or_bind(id);
        }
    }

    /// Client::GoToDzSafeReturnOrBind: the dynamic zone's safe return, else the bind point
    pub fn go_to_dz_safe_return_or_bind(&mut self, id: u16) {
        if let Some((zone, x, y, z, h)) = self.dz_safe_return_here() {
            self.move_pc(id, zone, 0, [x, y, z, h]);
            return;
        }
        self.go_to_bind(id);
    }

    /// Client::GoToBind(0): MovePC to the bind point as GateToBindPoint
    pub fn go_to_bind(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let b = c.pp.binds[0];
        log!(Zoning, "[{}] goes to bind zone [{}]", self.name_of(id), {
            b.zone_id
        });
        self.move_pc_mode(
            id,
            b.zone_id,
            b.instance_id,
            [b.x, b.y, b.z, b.heading],
            ZoneMode::GateToBindPoint,
        );
    }

    /// EntityList::MovePlayerCorpsesToGraveyard(force_move_from_instance = true) for a zone without a
    /// graveyard: the corpses go to the non-instanced zone (their rows lose the instance id, the zone
    /// that boots there loads them; SendWorldSpawnPlayerCorpseInZone is not ported).
    pub(crate) async fn move_player_corpses_to_non_instance(&mut self) {
        let ids: Vec<(u16, u32)> = self
            .entity
            .corpses
            .iter()
            .filter_map(|(&id, c)| c.player.as_ref().map(|p| (id, p.db_id)))
            .collect();
        for (id, db_id) in ids {
            if db_id != 0
                && let Ok(mut c) = self.db.conn().await
            {
                let _ = c
                    .query_drop(format!(
                        "UPDATE {} SET instance_id = 0 WHERE id = {db_id}",
                        self.db.t("character_corpses")
                    ))
                    .await;
            }
            self.remove_entity(id, None);
        }
    }

    /// The zone-in notice of a timed instance (Handle_Connect_OP_ZoneEntry's tail)
    pub async fn send_instance_expiry_notice(&mut self, id: u16) {
        let Some((instance_id, desc)) = self
            .zone
            .as_ref()
            .filter(|z| z.instance_timer.is_some())
            .map(|z| (z.instance_id, z.description()))
        else {
            return;
        };
        let (remaining, _) = self
            .db
            .get_time_remaining_instance(instance_id as u16)
            .await;
        let msg = format!(
            "{desc} will expire in {}.",
            crate::strings::seconds_to_time(i64::from(remaining))
        );
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(YELLOW, &msg);
        }
    }

    // ---- the dynamic zone half: replaced by dz.rs ----

    pub(crate) async fn dz_instance_expired(&mut self, _instance_id: u32) {}

    pub(crate) fn dz_has_expedition_here(&self) -> bool {
        false
    }

    pub(crate) fn dz_safe_return_here(&self) -> Option<(u32, f32, f32, f32, f32)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_fire_only_inside_their_five_second_window() {
        assert_eq!(warning_minutes(58_000), 1);
        assert_eq!(warning_minutes(54_000), 0);
        assert_eq!(warning_minutes(297_000), 5);
        assert_eq!(warning_minutes(895_000), 0);
        assert_eq!(warning_minutes(897_000), 15);
        assert_eq!(warning_minutes(1_000_000), 0);
    }

    #[test]
    fn go_to_bind_asks_for_the_bind_zone() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.binds[0].zone_id = 2;
        c.pp.binds[0].x = 10.0;
        let id = s.entity.add_client(c);
        s.go_to_bind(id);
        let c = &s.entity.clients[&id];
        assert_eq!(c.zone_mode, ZoneMode::GateToBindPoint);
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_RequestClientZoneChange)
        );
    }
}
