//! zone/zoning.cpp: Handle_OP_ZoneChange, DoZoneSuccess, SendZoneCancel, SendZoneError,
//! CanEnterZone, and Zone::GetClosestZonePoint(WithoutZone) from zone/zone.cpp.

use std::net::SocketAddr;

use eq_rof2::EmuOp;
use eq_rof2::ops::*;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::client::*;
use crate::pod::{self, strcpy, strn0cpy};
use crate::servertalk::{LinkEvent, OP_ZONE_TO_ZONE_REQUEST};
use crate::structs::emu::*;
use crate::worldserver::chat;
use crate::zone::{Zone, ZonePoint};
use crate::{Server, log};

/// Clicks of one client handled between two ticks; what comes on top waits for the tick.
const CLICKS_PER_TICK: u8 = 8;

/// A packet that may be handled on arrival: nothing in it is paced by the tick (docs/adr/0003 names
/// why each one is here, and what is not).
fn is_click(op: EmuOp, d: &[u8]) -> bool {
    match op {
        // '#' and '^' commands wait: a bot's ^attack or ^cast is combat
        OP_ChannelMessage => {
            let text = d.get(core::mem::offset_of!(ChannelMessage_Struct, message)..);
            !matches!(text.and_then(<[u8]>::first), Some(b'#' | b'^'))
        }
        _ => [
            OP_TargetMouse,
            OP_TargetCommand,
            OP_ClickDoor,
            OP_ClickObject,
            OP_ClickObjectAction,
            OP_GroundSpawn,
            OP_LootRequest,
            OP_EndLootRequest,
            OP_MoveItem,
            OP_MoveCoin,
            OP_DeleteItem,
            OP_ShopRequest,
            OP_ShopPlayerBuy,
            OP_ShopPlayerSell,
            OP_ShopEnd,
            OP_BankerChange,
        ]
        .contains(&op),
    }
}

/// ZONEPOINT_NOZONE_RANGE / ZONEPOINT_ZONE_RANGE (zone/common.h)
const ZONEPOINT_RANGE: f32 = 40000.0;

/// How long the save of a zoning character is waited for when the database is giving its jobs up: about
/// what two such jobs take, the character row and the buffs, which is all that was waited for before.
const HANDOVER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(6);

/// ZoningMessage
const ZONE_SUCCESS: i32 = 1;
const ZONE_NO_EXPANSION: i32 = -6;
const ZONE_NO_EXPERIENCE: i32 = -7;

impl Zone {
    /// Zone::GetClosestZonePointWithoutZone
    pub fn closest_zone_point_without_zone(
        &self,
        x: f32,
        y: f32,
        bit: u32,
        max_distance: f32,
    ) -> Option<&ZonePoint> {
        let max2 = max_distance * max_distance;
        let mut best: Option<&ZonePoint> = None;
        let mut best_d = f32::MAX;
        for zp in &self.zone_point_list {
            if zp.client_version_mask & bit == 0 {
                continue;
            }
            let mut dx = zp.x - x;
            let mut dy = zp.y - y;
            if zp.x == 999999.0 || zp.x == -999999.0 {
                dx = 0.0;
            }
            if zp.y == 999999.0 || zp.y == -999999.0 {
                dy = 0.0;
            }
            let d = dx * dx + dy * dy;
            if d < best_d {
                best = Some(zp);
                best_d = d;
            }
        }
        if best_d > max2 { None } else { best }
    }

    /// Zone::GetClosestZonePoint(location, to). Kept C++ bug: the 2D distance (not squared) is
    /// compared with max_distance squared. The flag is its "zone line warning": the asker (at `loc`) is not
    /// in a zone line of the water map or, without one, the closest line is a long way off.
    pub fn closest_zone_point(
        &self,
        loc: [f32; 3],
        to: u32,
        bit: u32,
        max_distance: f32,
    ) -> (Option<&ZonePoint>, bool) {
        let max2 = max_distance * max_distance;
        let mut best: Option<&ZonePoint> = None;
        let mut best_d = f32::MAX;
        for zp in &self.zone_point_list {
            if zp.client_version_mask & bit == 0 {
                continue;
            }
            if zp.target_zone_id as u32 == to {
                let mut d = ((zp.x - loc[0]).powi(2) + (zp.y - loc[1]).powi(2)).sqrt();
                if (zp.x == 999999.0 || zp.x == -999999.0)
                    && (zp.y == 999999.0 || zp.y == -999999.0)
                {
                    d = 0.0;
                }
                if d < best_d {
                    best = Some(zp);
                    best_d = d;
                }
            }
        }
        let odd = match &self.spawns.water {
            Some(w) => !w.in_zone_line(&eq_map::Vec3::new(loc[0], loc[1], loc[2])),
            None => best_d > 400.0 && best_d < max2,
        };
        if odd {
            log!(
                Info,
                "WARNING: Closest zone point for zone id [{to}] is [{best_d}], you might need to update your zone_points table if you dont arrive at the right spot"
            );
            log!(
                Info,
                "<Real Zone Points>. [({:.3}, {:.3}, {:.3})]",
                loc[0],
                loc[1],
                loc[2]
            );
        }
        if best_d > max2 {
            best = None;
        }
        let best = best
            .or_else(|| self.closest_zone_point_without_zone(loc[0], loc[1], bit, max_distance));
        (best, odd)
    }
}

impl Server {
    /// Client::CanEnterZone(zone_short_name, instance_version)
    pub fn can_enter_zone(&self, id: u16, short_name: &str, instance_version: i32) -> bool {
        let Some(zn) = self.zone.as_ref() else {
            return self.can_enter_zone_id(id, 0, instance_version);
        };
        let zid = if short_name.is_empty() {
            self.store.zone_id(&zn.short_name)
        } else {
            self.store.zone_id(short_name)
        };
        self.can_enter_zone_id(id, zid, instance_version)
    }

    /// `can_enter_zone` with the zone id looked up already (the quest call looks the name up beside the zone)
    pub fn can_enter_zone_id(&self, id: u16, zid: u32, instance_version: i32) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        if c.admin as i32 >= self.rules.i("GM:MinStatusToZoneAnywhere") {
            return true;
        }
        let Some(zn) = self.zone.as_ref() else {
            return false;
        };
        let v = if instance_version == -1 {
            zn.instance_version as i32
        } else {
            instance_version
        };
        let Some(z) = self.store.zone_with_fallback(&self.rules, zid, v) else {
            return false;
        };
        let gm = c.get_gm();
        if !gm && c.level < z.min_level {
            log!(
                Info,
                "Character [{}] does not meet minimum level requirement ([{}] < [{}])!",
                String::from_utf8_lossy(&c.name),
                c.level,
                z.min_level
            );
            return false;
        }
        if !gm && c.level > z.max_level {
            log!(
                Info,
                "Character [{}] does not meet maximum level requirement ([{}] > [{}])!",
                String::from_utf8_lossy(&c.name),
                c.level,
                z.max_level
            );
            return false;
        }
        if (c.admin as i32) < z.min_status as i32 {
            log!(
                Info,
                "Character [{}] does not meet minimum status requirement ([{}] < [{}])!",
                String::from_utf8_lossy(&c.name),
                c.admin,
                z.min_status
            );
            return false;
        }
        if !gm
            && !z.flag_needed.is_empty()
            && crate::strings::is_number(&z.flag_needed)
            && crate::strings::to_bool(&z.flag_needed)
            && !c.zone_flags.contains(&(z.zoneidnumber as u32))
        {
            log!(
                Info,
                "Character [{}] does not have the flag to be in this zone [{}]!",
                String::from_utf8_lossy(&c.name),
                z.flag_needed
            );
            return false;
        }
        true
    }

    /// A datagram from `addr` was taken in. The packets of a client that is zoning (entering, or asking
    /// to leave) are handled now and answered at once, not at the next 32 ms tick and stream tick: a
    /// zoning is a row of such round trips. So are the clicks of a client in the zone (`clicks`). Packet
    /// order is the stream's; everything else waits for the tick as before.
    ///
    /// This half is what needs no await, and says whose packets are left: none for most datagrams, which
    /// so cost no boxed future.
    pub(crate) fn take_datagram(&mut self, addr: SocketAddr) -> Option<u16> {
        let loaded = self.is_zone_loaded();
        let n = self.net.as_mut()?;
        // the session response leaves at once, as SendSessionResponse sends it
        n.send_now(&addr, false);
        if !loaded || !n.has_input(&addr) {
            return None;
        }
        if n.waiting(&addr) {
            n.identify_one(&addr);
            for a in std::mem::take(&mut n.identified) {
                log!(Info, "New client from [{}]:[{}]", a.ip(), a.port());
                self.client_new(a);
            }
        }
        let (&id, c) = self.entity.clients.iter().find(|(_, c)| c.addr == addr)?;
        match c.client_state {
            ClientState::Connecting => Some(id),
            ClientState::Connected if self.net.as_ref()?.queued(&addr, OP_ZoneChange).is_some() => {
                Some(id)
            }
            ClientState::Connected => self.click_next(id).then_some(id),
            _ => None,
        }
    }

    /// The other half, for the client `take_datagram` named.
    pub(crate) async fn datagram_packets(
        &mut self,
        id: u16,
        addr: SocketAddr,
        rx: &mut UnboundedReceiver<(&'static str, LinkEvent)>,
    ) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let Some(n) = self.net.as_ref() else { return };
        // a client in the zone: its packets up to the zone request, what follows is the tick's
        let until = (c.client_state == ClientState::Connected).then_some(OP_ZoneChange);
        // only the request itself: the OP_DeleteSpawn that follows it waits for the tick, which reads
        // world first, so its OP_LogoutReply stays behind world's OP_ZoneChange
        if c.client_state == ClientState::Connected && n.queued(&addr, OP_ZoneChange).is_none() {
            return Box::pin(self.clicks(id, addr, rx)).await;
        }
        if c.conn_state == ConnState::NoPacketsReceived {
            // world's word of this client may still be on its way, and an OP_ZoneEntry handled without
            // it is dropped for good: taken now only with an unused admission, else by the tick
            let Some(cze) = n
                .queued(&addr, OP_ZoneEntry)
                .and_then(|d| pod::read::<ClientZoneEntry_Struct>(&d))
            else {
                return;
            };
            crate::drain_link_events(self, rx).await;
            let name = pod::cstr(&cze.char_name);
            let admitted = self.zone.as_ref().is_some_and(|z| {
                z.client_auth_list
                    .iter()
                    .any(|a| !a.stale && a.charname.eq_ignore_ascii_case(&name))
            });
            if !admitted {
                return;
            }
        }
        self.client_packets(id, until, false).await;
        self.send_client_now(id);
    }

    #[cfg(test)]
    pub(crate) async fn zoning_datagram(
        &mut self,
        addr: SocketAddr,
        rx: &mut UnboundedReceiver<(&'static str, LinkEvent)>,
    ) {
        if let Some(id) = self.take_datagram(addr) {
            self.datagram_packets(id, addr, rx).await;
        }
    }

    /// The clicks at the head of a client's stream, handled on arrival (docs/adr/0003). Stream order
    /// holds: the first packet that is not a click waits for the tick, and so does all behind it.
    async fn clicks(
        &mut self,
        id: u16,
        addr: SocketAddr,
        rx: &mut UnboundedReceiver<(&'static str, LinkEvent)>,
    ) {
        // world is read before the clients, as in a tick: a kick of this one may be waiting
        crate::drain_link_events(self, rx).await;
        self.pump_zoning();
        if !self.click_next(id) {
            return;
        }
        self.client_packets(id, None, true).await;
        // a kick or a death by one of them is dealt with as after the tick's packets
        if !Box::pin(self.client_after_packets(id, addr)).await {
            Box::pin(self.client_destroy(id)).await;
        }
        // what the others see of it leaves as after a tick; the answer to the clicker leaves now
        self.pump_all();
        if let Some(n) = self.net.as_mut() {
            n.flush();
        }
        self.send_client_now(id);
    }

    /// Whether the next packet of client `id` may be handled before the tick.
    pub(crate) fn click_next(&self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        c.client_state == ClientState::Connected
            && !c.zoning
            && matches!(c.zone_request, crate::client::ZoneRequest::Idle)
            // the tick ends a cast that is due before it reads the packets: an item move in a cast kicks
            && !c.casting.is_casting()
            && c.early_taken < CLICKS_PER_TICK
            && self
                .net
                .as_ref()
                .is_some_and(|n| n.established(&c.addr) && n.next_where(&c.addr, is_click))
    }

    /// The answers that a world message or a finished read queued for a zoning client leave now.
    pub(crate) fn pump_zoning(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| {
                (c.client_state == ClientState::Connecting || c.zoning)
                    && (!c.outbox.is_empty() || c.close_stream)
            })
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.send_client_now(id);
        }
    }

    pub(crate) fn send_client_now(&mut self, id: u16) {
        self.pump_client(id);
        let Some(addr) = self.entity.clients.get(&id).map(|c| c.addr) else {
            return;
        };
        if let Some(n) = self.net.as_mut() {
            n.send_now(&addr, true);
        }
    }

    /// Handle_OP_ZoneChange
    pub async fn handle_zone_change(&mut self, id: u16, d: &[u8]) {
        // Fixed vs C++ (which starts over): one request at a time. Another before world's answer would save
        // and ask again, or cancel the one that is under way.
        if self.cl(id).is_some_and(|c| c.zone_request.open()) {
            return;
        }
        if self.rules.b("Bots:Enabled") {
            self.bot_process_client_zone_change(id).await;
        }
        self.trade_cancel_for(id, false).await;
        if let Some(c) = self.cl(id) {
            c.zoning = true;
        }
        if d.len() != size_of::<ZoneChange_Struct>() {
            log!(
                Debug,
                "Wrong size: OP_ZoneChange, size=[{}], expected [{}]",
                d.len(),
                size_of::<ZoneChange_Struct>()
            );
            return;
        }
        let Some(mut zc) = pod::read::<ZoneChange_Struct>(d) else {
            return;
        };
        let (cur_zone, _cur_inst) = match &self.zone {
            Some(z) => (z.zone_id, z.instance_id),
            None => return,
        };
        // WorldContentService::HandleZoneRoutingMiddleware
        let routed =
            self.content
                .route_instance(&self.store.zones, zc.zoneID as u32, zc.instanceID as u32);
        zc.instanceID = routed as u16;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (mode, pos, binds0, summon_id) =
            (c.zone_mode, c.position, c.pp.binds[0], c.zonesummon_id);
        let mut target_zone_id: u32 = 0;
        let mut target_instance_id: u32 = zc.instanceID as u32;
        let mut zone_point: Option<ZonePoint> = None;
        let z = self.zone.as_ref().expect("zone checked above");
        if zc.zoneID == 0 {
            match mode {
                ZoneMode::EvacToSafeCoords | ZoneMode::ZoneToSafeCoords => {
                    target_zone_id = cur_zone
                }
                ZoneMode::GMSummon | ZoneMode::GMHiddenSummon | ZoneMode::ZoneSolicited => {
                    target_zone_id = summon_id as u32
                }
                ZoneMode::GateToBindPoint | ZoneMode::ZoneToBindPoint => {
                    target_zone_id = binds0.zone_id;
                    target_instance_id = binds0.instance_id;
                }
                ZoneMode::ZoneUnsolicited => {
                    zone_point = z
                        .closest_zone_point_without_zone(pos[0], pos[1], BIT_ROF2, ZONEPOINT_RANGE)
                        .cloned();
                    match &zone_point {
                        Some(p) => {
                            target_zone_id = p.target_zone_id as u32;
                            target_instance_id = p.target_zone_instance as u32;
                        }
                        None => {
                            if let Some(c) = self.cl(id) {
                                c.message(chat::RED, "Invalid unsolicited zone request.");
                            }
                            log!(
                                Error,
                                "Zoning [{}]: Invalid unsolicited zone request to zone id [{target_zone_id}]",
                                self.name_of(id)
                            );
                            self.cheat_bad_zone_request(id, target_zone_id, [zc.x, zc.y, zc.z]);
                            self.send_zone_cancel(id, &zc);
                            return;
                        }
                    }
                }
                _ => {}
            }
        } else {
            target_zone_id = if mode == ZoneMode::EvacToSafeCoords && summon_id != 0 {
                summon_id as u32
            } else {
                zc.zoneID as u32
            };
            if mode == ZoneMode::ZoneUnsolicited {
                if target_zone_id == cur_zone {
                    self.send_zone_cancel(id, &zc);
                    return;
                }
                let loc = [pos[0], pos[1], pos[2]];
                let (found, odd) =
                    z.closest_zone_point(loc, target_zone_id, BIT_ROF2, ZONEPOINT_RANGE);
                zone_point = found.cloned();
                if odd
                    && self
                        .cl(id)
                        .is_some_and(|c| !c.cheat.exempt(crate::cheat_manager::Exempt::Port))
                {
                    self.cheat_detected(
                        id,
                        crate::cheat_manager::Cheat::ZoneUnknownDest,
                        loc,
                        [0.0; 3],
                    );
                }
                if zone_point
                    .as_ref()
                    .is_none_or(|p| p.target_zone_id as u32 != target_zone_id)
                {
                    log!(
                        Error,
                        "Zoning [{}]: Invalid unsolicited zone request to zone id [{target_zone_id}]",
                        self.name_of(id)
                    );
                    self.cheat_bad_zone_request(id, target_zone_id, [zc.x, zc.y, zc.z]);
                    self.send_zone_cancel(id, &zc);
                    return;
                }
            }
        }
        // zone sharding (ProcessMovePC): a client moved into a sharded zone gets a shard
        if mode != ZoneMode::ZoneUnsolicited && target_instance_id == 0 {
            let skip = self
                .cl(id)
                .is_some_and(|c| std::mem::take(&mut c.shard_skip));
            if !skip {
                target_instance_id = self.pick_shard(id, target_zone_id, 0).await;
            }
        }
        if target_instance_id != 0 {
            log!(
                Zoning,
                "Client [{}] attempting zone to instance_id [{target_instance_id}] zone [{}] ({target_zone_id})",
                self.name_of(id),
                self.store.zone_name(target_zone_id).unwrap_or("Unknown")
            );
            // make sure we are in it and it's unexpired
            let character_id = self.cl(id).map_or(0, |c| c.character_id);
            let alive = self
                .db
                .verify_instance_alive(target_instance_id as u16, character_id, &self.rules)
                .await;
            if !alive {
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat::RED,
                        &format!(
                            "Instance ID {target_instance_id} was expired or you were not a member of it."
                        ),
                    );
                }
                log!(
                    Zoning,
                    "Client [{}] Invalid zone instance request to zone id [{target_zone_id}]",
                    self.name_of(id)
                );
                self.send_zone_cancel(id, &zc);
                return;
            }
            if !self
                .db
                .verify_zone_instance(target_zone_id, target_instance_id as u16)
                .await
            {
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat::RED,
                        &format!(
                            "Instance ID was {target_instance_id}, this does not match Zone ID {target_zone_id}."
                        ),
                    );
                }
                log!(
                    Zoning,
                    "Client [{}] Invalid zone instance request to zone id [{target_zone_id}]",
                    self.name_of(id)
                );
                self.send_zone_cancel(id, &zc);
                return;
            }
        }
        let Some(target_name) = self.store.zone_name(target_zone_id).map(str::to_string) else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Invalid target zone ID.");
            }
            log!(
                Error,
                "Zoning [{}]: Unable to get zone name for zone id [{target_zone_id}]",
                self.name_of(id)
            );
            self.send_zone_cancel(id, &zc);
            return;
        };
        let target_instance_version = self.instance_version(target_instance_id).await;
        let zid = self.store.zone_id(&target_name);
        let Some(zd) = self
            .store
            .zone_with_fallback(&self.rules, zid, target_instance_version as i32)
            .cloned()
        else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Invalid target zone while getting safe points.");
            }
            self.send_zone_cancel(id, &zc);
            return;
        };
        // EVENT_ZONE: "from zone, instance, version, to zone, instance, version"; a script that
        // returns non-zero cancels the zoning
        if let Some(z) = self.zone.as_ref() {
            let data = format!(
                "{} {} {} {target_zone_id} {target_instance_id} {target_instance_version}",
                z.zone_id, z.instance_id, z.instance_version
            );
            let cancelled = self.quest_event_player(crate::quest::Event::Zone, id, &data) != 0;
            // what the script asked for is done before the zone change (offers handed back, items summoned)
            Box::pin(self.quest_flush()).await;
            if cancelled {
                self.send_zone_cancel(id, &zc);
                return;
            }
        }
        {
            let to_long = self
                .store
                .zone_long_name(target_zone_id)
                .unwrap_or("")
                .to_string();
            self.pe_zoning(
                id,
                &to_long,
                &target_name,
                target_zone_id,
                target_instance_id,
                target_instance_version as u32,
            );
        }
        self.cheat_set_exempt(id, crate::cheat_manager::Exempt::Port, true);
        let Some(c) = self.cl(id) else { return };
        let mut ignore_restrictions = c.zonesummon_ignorerestrictions;
        c.zonesummon_ignorerestrictions = 0;
        let (sl, bind) = (c.zone_summon_location, c.pp.binds[0]);
        let (mut tx, mut ty, mut tz, mut th) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        match mode {
            ZoneMode::EvacToSafeCoords | ZoneMode::ZoneToSafeCoords => {
                (tx, ty, tz, th) = (zd.safe_x, zd.safe_y, zd.safe_z, zd.safe_heading);
            }
            ZoneMode::GMSummon | ZoneMode::GMHiddenSummon => {
                (tx, ty, tz, th) = (sl[0], sl[1], sl[2], sl[3]);
                ignore_restrictions = 1;
            }
            ZoneMode::GateToBindPoint => (tx, ty, tz, th) = (bind.x, bind.y, bind.z, bind.heading),
            ZoneMode::ZoneToBindPoint => {
                (tx, ty, tz, th) = (bind.x, bind.y, bind.z, bind.heading);
                ignore_restrictions = 1;
            }
            ZoneMode::ZoneSolicited => (tx, ty, tz, th) = (sl[0], sl[1], sl[2], sl[3]),
            ZoneMode::ZoneUnsolicited => match &zone_point {
                Some(p) => {
                    // 999999 means "same as where they were"
                    tx = if p.target_x == 999999.0 {
                        pos[0]
                    } else {
                        p.target_x
                    };
                    ty = if p.target_y == 999999.0 {
                        pos[1]
                    } else {
                        p.target_y
                    };
                    tz = if p.target_z == 999999.0 {
                        pos[2]
                    } else {
                        p.target_z
                    };
                    th = if p.target_heading == 999.0 {
                        pos[3]
                    } else {
                        p.target_heading
                    };
                }
                None => {
                    log!(
                        Error,
                        "Zoning [{}]: Invalid unsolicited zone request to zone id [{target_name}]. Not near a zone point",
                        self.name_of(id)
                    );
                    self.cheat_bad_zone_request(id, target_zone_id, [zc.x, zc.y, zc.z]);
                    self.send_zone_cancel(id, &zc);
                    return;
                }
            },
            _ => {}
        }
        let mut zoning_message = ZONE_SUCCESS;
        if ignore_restrictions == 0
            && !self.can_enter_zone(id, &target_name, target_instance_version as i32)
        {
            zoning_message = ZONE_NO_EXPERIENCE;
        }
        let gm = self.cl(id).is_some_and(|c| c.get_gm());
        let cur_exp = self.content.current_expansion;
        if cur_exp >= 0 && !gm {
            let z0 = self.store.zone_with_fallback(&self.rules, zid, 0);
            let ok =
                z0.is_some_and(|z| z.expansion as i32 <= cur_exp || z.bypass_expansion_check != 0);
            if !ok {
                zoning_message = ZONE_NO_EXPANSION;
            }
        }
        if cur_exp >= 0
            && gm
            && let Some(c) = self.cl(id)
        {
            c.message(
                chat::WHITE,
                "Your GM flag allows you to bypass zone expansion checks.",
            );
        }
        if zoning_message == ZONE_SUCCESS {
            self.do_zone_success(
                id,
                &zc,
                target_zone_id as u16,
                target_instance_id,
                [tx, ty, tz, th],
                ignore_restrictions,
            )
            .await;
        } else {
            log!(
                Debug,
                "Zoning [{}]: Rules prevent this char from zoning into [{target_name}]",
                self.name_of(id)
            );
            self.send_zone_error(id, &zc, zoning_message);
        }
    }

    /// Client::SendZoneCancel: zone them back to their rewind point in this zone.
    pub fn send_zone_cancel(&mut self, id: u16, zc: &ZoneChange_Struct) {
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let Some(c) = self.cl(id) else { return };
        let mut zc2: ZoneChange_Struct = pod::zeroed();
        strn0cpy(&mut zc2.char_name, &pod::cstr(&zc.char_name));
        zc2.zoneID = zid as u16;
        zc2.success = 1;
        zc2.instanceID = inst as u16;
        c.position[0] = c.rewind[0];
        c.position[1] = c.rewind[1];
        c.position[2] = c.rewind[2];
        zc2.x = c.position[0];
        zc2.y = c.position[1];
        zc2.z = c.position[2];
        c.queue(OP_ZoneChange, pod::to_vec(&zc2));
        c.zone_mode = ZoneMode::ZoneUnsolicited;
        c.zoning = false;
        c.lock_save_position = false;
    }

    /// Client::SendZoneError
    pub fn send_zone_error(&mut self, id: u16, zc: &ZoneChange_Struct, err: i32) {
        let Some(c) = self.cl(id) else { return };
        let mut zc2: ZoneChange_Struct = pod::zeroed();
        strcpy(&mut zc2.char_name, &pod::cstr(&zc.char_name));
        zc2.zoneID = zc.zoneID;
        zc2.success = err;
        c.queue(OP_ZoneChange, pod::to_vec(&zc2));
        c.zone_mode = ZoneMode::ZoneUnsolicited;
        c.zoning = false;
        c.lock_save_position = false;
    }

    /// Client::DoZoneSuccess
    pub async fn do_zone_success(
        &mut self,
        id: u16,
        zc: &ZoneChange_Struct,
        zone_id: u16,
        instance_id: u32,
        dest: [f32; 4],
        ignore_r: u8,
    ) {
        let (cur_zone, cur_inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        let sync = self.writer.is_sync();
        // (the C++ closes it in ~Client; here its writes go before the save the next zone reads)
        self.close_object_of(id).await;
        let Some(c) = self.cl(id) else { return };
        // the client goes to world on these: with the async writer they wait for the character row
        // (the new zone) to be written and world asked, or world would send it back here
        if sync {
            c.send_logout_packets();
        }
        // hate lists, pets: not in this port; live re-invites if the client zoned with a pending invite
        self.dz_save_pending_invite(id);
        let Some(c) = self.cl(id) else { return };
        log!(
            Zoning,
            "Client [{}] char_name [{}] zoning to [{zone_id}] instance_id [{instance_id}] x [{}] y [{}] z [{}] zone_reason [{}] success [{}] zone_mode [{:?}] ({})",
            String::from_utf8_lossy(&c.name),
            String::from_utf8_lossy(&pod::cstr(&zc.char_name)),
            dest[0],
            dest[1],
            dest[2],
            { zc.zone_reason },
            { zc.success },
            // GetZoneModeString: the variant names are the C++ ones
            c.zone_mode,
            c.zone_mode as i32
        );
        c.position = dest;
        c.pp.heading = dest[3];
        c.pp.zone_id = zone_id;
        c.pp.zoneInstance = instance_id as u16;
        c.pp.x = dest[0];
        c.pp.y = dest[1];
        c.pp.z = dest[2];
        c.pp.heading = dest[3];
        // The whole of Client::Save, not just the character row: the next zone reads the pet, its items,
        // the timers, tasks and coin too, and the save that ~Client queues here may land after that read.
        self.do_parcel_cancel(id).await;
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        let lost = self.writer.lost(cid);
        if !self.client_save(id, 0).await {
            self.client_save_character_data(id).await;
        }
        // to another zone the write waits for world's yes (zone_to_zone_reply)
        if zone_id as u32 == cur_zone && instance_id == cur_inst {
            self.write_offline(id).await;
        }
        let Some(c) = self.cl(id) else { return };
        c.lock_save_position = true;
        if zone_id as u32 == cur_zone && instance_id == cur_inst {
            if !sync {
                c.send_logout_packets();
            }
            // zoning to ourselves: no need to ask world
            let mut zc2: ZoneChange_Struct = pod::zeroed();
            strcpy(&mut zc2.char_name, &c.name);
            zc2.zoneID = zone_id;
            zc2.instanceID = instance_id as u16;
            zc2.success = 1;
            c.queue(OP_ZoneChange, pod::to_vec(&zc2));
            c.zone_request = ZoneRequest::Granted(std::time::Instant::now());
        } else {
            let mut ztz: ZoneToZone_Struct = pod::zeroed();
            ztz.response = 0;
            ztz.current_zone_id = cur_zone;
            ztz.current_instance_id = cur_inst;
            ztz.requested_zone_id = zone_id as u32;
            ztz.requested_instance_id = instance_id;
            ztz.admin = c.admin;
            ztz.ignorerestrictions = ignore_r;
            strcpy(&mut ztz.name, &c.name);
            ztz.guild_id = c.guild_id;
            // the next zone reads the character row: world is asked once it is written
            let req = pod::bytes(&ztz).to_vec();
            c.zone_request = ZoneRequest::Saving(std::time::Instant::now());
            if self.writer.is_sync() {
                self.world.send(OP_ZONE_TO_ZONE_REQUEST, &req);
                if let Some(c) = self.cl(id) {
                    c.zone_request = ZoneRequest::Asked(std::time::Instant::now());
                }
            } else {
                let (w, ev) = (self.writer.clone(), self.events.clone());
                tokio::spawn(async move {
                    let held = w.flush_handover(cid, lost, HANDOVER_PATIENCE).await;
                    // its own queue not written (the process is going down): the next zone would read
                    // old rows
                    if !held && !w.is_shared() && w.pending(cid) {
                        return;
                    }
                    if !held {
                        log!(
                            Error,
                            "Character [{cid}] is not wholly saved (the database is failing), world is asked for the next zone anyway"
                        );
                    }
                    let _ = ev.send((
                        "zone_request",
                        crate::servertalk::LinkEvent::Message(id, req),
                    ));
                });
            }
        }
        let Some(c) = self.cl(id) else { return };
        c.zone_mode = ZoneMode::ZoneUnsolicited;
        c.zone_summon_location = [0.0; 4];
        c.zonesummon_id = 0;
        c.zonesummon_ignorerestrictions = 0;
        // zone->ResetShutdownTimer()
        if let Some(z) = self.zone.as_mut() {
            let d = z.autoshutdown_timer.duration();
            z.autoshutdown_timer.start(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GetZoneModeString: the names (and numbers) the zoning log shows are the C++ ones. Before, the log left
    /// the zone mode out.
    #[test]
    fn zone_mode_names_match_get_zone_mode_string() {
        use crate::client::ZoneMode;
        assert_eq!(
            format!("{:?}", ZoneMode::ZoneToSafeCoords),
            "ZoneToSafeCoords"
        );
        assert_eq!(
            format!("{:?}", ZoneMode::EvacToSafeCoords),
            "EvacToSafeCoords"
        );
        assert_eq!(ZoneMode::EvacToSafeCoords as i32, 9);
    }
    use crate::rules::Rules;
    use crate::structs::emu::{ClientZoneEntry_Struct, ServerZoneIncomingClient_Struct};
    use crate::zone_store::ZoneStore;

    /// A new connection for character 7, "Ghosty"; `drop` is a client whose disconnect comes while the rows are
    /// being read. The new client and the `ingame` its zone-in read.
    async fn zone_in(
        s: &mut Server,
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<(&'static str, crate::servertalk::LinkEvent)>,
        drop: Option<u16>,
    ) -> (u16, Option<bool>) {
        let mut auth: ServerZoneIncomingClient_Struct = pod::zeroed();
        (auth.accid, auth.charid) = (1, 7);
        pod::strn0cpy(&mut auth.charname, b"Ghosty");
        let mut entry: ClientZoneEntry_Struct = pod::zeroed();
        pod::strn0cpy(&mut entry.char_name, b"Ghosty");
        s.zone.as_mut().unwrap().add_auth(&auth);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        s.connect_zone_entry(id, pod::bytes(&entry)).await;
        // (one thread: the read task has not run yet)
        if let Some(d) = drop {
            s.write_offline(d).await;
        }
        while rx.recv().await.unwrap().0 != "zone_entry" {}
        let mut reads = s.zone_entry_mailbox.lock().unwrap();
        let ingame = reads.drain().next().unwrap().1.entry_rows[0].ingame;
        (id, ingame)
    }

    /// `character_data.ingame` with the queued writer: a relogin over a client still in keeps world's 1 for
    /// the next read (EVENT_CONNECT), after a move inside the zone the 0 is in before it (no EVENT_CONNECT),
    /// and a session writes its 0 once
    #[tokio::test]
    async fn the_next_zone_in_reads_this_logins_ingame() {
        let tables = [("character_data", ""), ("guild_members", "")];
        crate::itest::with_scratch(&tables, |db| async move {
            let t = db.t("character_data");
            db.raw(&format!(
                "INSERT INTO {t} (id, account_id, name, ingame) VALUES (7, 1, 'Ghosty', 1)"
            ))
            .await;
            let (mut s, mut rx) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.writer.set_sync(false);
            s.zone = Some(Zone::new(&s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0));
            let old = s.client_new("127.0.0.1:2".parse().unwrap());
            let c = s.cl(old).unwrap();
            (c.name, c.character_id, c.account_id) = (b"Ghosty".to_vec(), 7, 1);

            let (b, ingame) = zone_in(&mut s, &mut rx, Some(old)).await;
            assert_eq!(ingame, Some(true), "relogin over the old client");
            s.entity.clients.remove(&old);

            s.do_zone_success(b, &pod::zeroed(), 2, 0, [0.0; 4], 0)
                .await;
            let (c, ingame) = zone_in(&mut s, &mut rx, Some(b)).await;
            assert_eq!(ingame, Some(false), "a move inside the zone");

            // world's 1 for the next login, then this session's disconnect
            s.write_offline(c).await;
            s.writer.flush(7).await.unwrap();
            db.set_ingame(7, 1).await;
            s.write_offline(c).await;
            s.writer.flush(7).await.unwrap();
            assert_eq!(db.zone_entry_row(7).await[0].ingame, Some(true), "once");
        })
        .await;
    }

    #[test]
    fn closest_zone_points_like_zone_cpp() {
        let s = ZoneStore::default();
        let mut z = Zone::new(&s, &Rules::default(), 2, 0, 0, "qeynos2", 0, 0);
        z.zone_point_list = vec![
            ZonePoint {
                number: 1,
                x: 100.0,
                y: 0.0,
                target_zone_id: 1,
                client_version_mask: u32::MAX,
                ..Default::default()
            },
            ZonePoint {
                number: 2,
                x: 999999.0,
                y: 999999.0,
                target_zone_id: 9,
                client_version_mask: u32::MAX,
                ..Default::default()
            },
            ZonePoint {
                number: 3,
                x: 5.0,
                y: 0.0,
                target_zone_id: 1,
                client_version_mask: 0x20,
                ..Default::default()
            },
        ];
        // the RoF-only point is skipped for RoF2
        assert_eq!(
            z.closest_zone_point([0.0, 0.0, 0.0], 1, BIT_ROF2, ZONEPOINT_RANGE)
                .0
                .map(|p| p.number),
            Some(1)
        );
        // 999999/999999 counts as distance 0
        assert_eq!(
            z.closest_zone_point([7000.0, 0.0, 0.0], 9, BIT_ROF2, ZONEPOINT_RANGE)
                .0
                .map(|p| p.number),
            Some(2)
        );
        assert_eq!(
            z.closest_zone_point_without_zone(90.0, 0.0, BIT_ROF2, ZONEPOINT_RANGE)
                .map(|p| p.number),
            Some(2)
        );
        assert!(
            z.closest_zone_point_without_zone(0.0, 0.0, BIT_ROF2, 0.0)
                .is_some_and(|p| p.number == 2)
        );
    }
}

#[cfg(test)]
pub(crate) mod wake_tests {
    use super::*;
    use crate::itest::{dead_db, server, test_zone_row};
    use std::time::Instant;

    /// A server with its socket and one client stream that is connected to it, both in memory.
    async fn streamed() -> (Server, eq_stream::Connection, SocketAddr) {
        streamed_with(dead_db()).await
    }

    pub(crate) async fn streamed_with(
        db: crate::db::Db,
    ) -> (Server, eq_stream::Connection, SocketAddr) {
        let (mut s, _rx) = server(0, db, vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let ops = eq_rof2::OpcodeMap::parse(include_str!("../../eq-rof2/data/patch_RoF2.conf"));
        s.net = Some(crate::net::Net::new(sock, Default::default(), ops));
        let mut c = eq_stream::Connection::new_client(1, Instant::now());
        let addr = SocketAddr::from(([127, 0, 0, 1], 9));
        exchange(&mut s, &mut c, addr);
        assert_eq!(c.status, eq_stream::Status::Connected);
        (s, c, addr)
    }

    /// What the client has to send goes to the server, and the server's answers back.
    fn exchange(s: &mut Server, c: &mut eq_stream::Connection, addr: SocketAddr) {
        c.tick(Instant::now());
        let n = s.net.as_mut().unwrap();
        for d in c.outgoing.drain(..) {
            n.on_udp(addr, &d);
        }
        if let Some(p) = n.peers.get_mut(&addr) {
            for d in std::mem::take(&mut p.conn.outgoing) {
                c.process_packet(&d, Instant::now());
            }
        }
    }

    fn send(
        s: &mut Server,
        c: &mut eq_stream::Connection,
        addr: SocketAddr,
        op: eq_rof2::EmuOp,
        body: &[u8],
    ) {
        let mut app = s
            .net
            .as_ref()
            .unwrap()
            .ops
            .emu_to_eq(op)
            .to_le_bytes()
            .to_vec();
        app.extend_from_slice(body);
        c.queue_packet(&app, Instant::now());
        exchange(s, c, addr);
    }

    fn entry(name: &[u8]) -> Vec<u8> {
        let mut b = vec![0; size_of::<crate::structs::rof2::ClientZoneEntry_Struct>()];
        b[4..4 + name.len()].copy_from_slice(name);
        b
    }

    /// An OP_ZoneEntry that arrives before world's admission stays in the stream for the tick: handled
    /// now it would fail the auth check and the client would never get in. With the admission it is
    /// handled as soon as it arrives.
    #[tokio::test]
    async fn a_zone_entry_without_an_admission_is_left_for_the_tick() {
        let (mut s, mut c, addr) = streamed().await;
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        send(&mut s, &mut c, addr, OP_ZoneEntry, &entry(b"Early"));
        s.zoning_datagram(addr, &mut rx).await;
        let id = *s.entity.clients.keys().next().expect("identified");
        assert_eq!(
            s.entity.clients[&id].conn_state,
            ConnState::NoPacketsReceived
        );
        assert!(
            s.net
                .as_ref()
                .unwrap()
                .queued(&addr, OP_ZoneEntry)
                .is_some()
        );

        let mut a: crate::structs::emu::ServerZoneIncomingClient_Struct = pod::zeroed();
        strn0cpy(&mut a.charname, b"Early");
        s.zone.as_mut().unwrap().add_auth(&a);
        s.zoning_datagram(addr, &mut rx).await;
        assert_ne!(
            s.entity.clients[&id].conn_state,
            ConnState::NoPacketsReceived
        );
        assert!(!s.net.as_ref().unwrap().has_input(&addr));
    }

    /// A zone that has shut down cannot admit anyone: a client still on its way is disconnected.
    #[tokio::test]
    async fn a_client_of_a_zone_that_has_ended_is_let_go() {
        let (mut s, mut c, addr) = streamed().await;
        s.zone_shutdown(true).await;
        send(&mut s, &mut c, addr, OP_ZoneEntry, &entry(b"Late"));
        s.process().await;
        assert!(s.entity.clients.is_empty());
        let peer = s.net.as_ref().unwrap().peers.get(&addr);
        assert!(peer.is_none_or(|p| p.conn.status != eq_stream::Status::Connected));
    }

    /// A client in the zone is served ahead of the tick only for its zone request. What follows it
    /// (OP_DeleteSpawn, answered by OP_LogoutReply) waits, so that world's answer goes first.
    #[tokio::test]
    async fn only_the_zone_request_of_a_client_in_the_zone_is_taken_early() {
        let (mut s, mut c, addr) = streamed().await;
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let id = s.client_new(addr);
        let cl = s.cl(id).unwrap();
        cl.client_state = ClientState::Connected;
        cl.conn_state = ConnState::ClientConnectFinished;
        cl.zoning = true;
        s.net.as_mut().unwrap().peers.get_mut(&addr).unwrap().ident = crate::net::Ident::Identified;
        send(&mut s, &mut c, addr, OP_DeleteSpawn, &[0; 4]);
        s.zoning_datagram(addr, &mut rx).await;
        assert!(
            s.net.as_ref().unwrap().has_input(&addr),
            "left for the tick"
        );
        let zc: ZoneChange_Struct = pod::zeroed();
        let wire = eq_rof2::encode(&Default::default(), OP_ZoneChange, pod::bytes(&zc)).unwrap();
        send(&mut s, &mut c, addr, OP_ZoneChange, &wire[0].data);
        s.zoning_datagram(addr, &mut rx).await;
        assert!(!s.net.as_ref().unwrap().has_input(&addr));
    }

    /// A client in the zone whose stream holds an OP_DeleteSpawn, with its zone request in `state`:
    /// whether the packet was served.
    async fn delete_spawn_served(state: ZoneRequest) -> bool {
        let (mut s, mut c, addr) = streamed().await;
        let id = s.client_new(addr);
        let cl = s.cl(id).unwrap();
        cl.client_state = ClientState::Connected;
        cl.conn_state = ConnState::ClientConnectFinished;
        cl.zoning = true;
        cl.zone_request = state;
        send(&mut s, &mut c, addr, OP_DeleteSpawn, &[0; 4]);
        s.client_packets(id, None, false).await;
        !s.net.as_ref().unwrap().has_input(&addr)
    }

    /// OP_LogoutReply ends the client: while world has not answered its zone request, the OP_DeleteSpawn
    /// that asks for it stays in the stream, or world's OP_ZoneChange would have no client to go to.
    #[tokio::test]
    async fn delete_spawn_waits_for_worlds_answer_to_the_zone_request() {
        use std::time::{Duration, Instant};
        assert!(!delete_spawn_served(ZoneRequest::Saving(Instant::now())).await);
        assert!(!delete_spawn_served(ZoneRequest::Asked(Instant::now())).await);
        assert!(delete_spawn_served(ZoneRequest::Granted(Instant::now())).await);
        assert!(delete_spawn_served(ZoneRequest::Idle).await);
        // world never answered
        let long_ago = Instant::now() - Duration::from_secs(6);
        assert!(delete_spawn_served(ZoneRequest::Asked(long_ago)).await);
    }

    /// A datagram costs a look at its own stream only: a peer that sends an OP_AckPacket and nothing
    /// else stays unidentified, and looking at all sessions for each of its datagrams would let one peer
    /// make the zone do thousands of times its own work. The tick looks at all of them.
    #[tokio::test]
    async fn a_datagram_identifies_its_own_stream_only() {
        let (mut s, mut c, addr) = streamed().await;
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let other = SocketAddr::from(([127, 0, 0, 1], 10));
        let mut c2 = eq_stream::Connection::new_client(2, Instant::now());
        exchange(&mut s, &mut c2, other);
        send(&mut s, &mut c2, other, OP_ZoneEntry, &entry(b"Other"));
        send(&mut s, &mut c, addr, OP_AckPacket, &[0; 4]);
        s.zoning_datagram(addr, &mut rx).await;
        assert!(s.net.as_ref().unwrap().waiting(&other));
        assert!(s.entity.clients.is_empty());
        s.zoning_datagram(other, &mut rx).await;
        assert_eq!(s.entity.clients.len(), 1);
    }

    /// Served ahead of the tick for its zone request, a client in the zone has its packets taken up to
    /// that one: what follows it waits for the tick.
    #[tokio::test]
    async fn the_early_path_stops_at_the_zone_request() {
        let (mut s, mut c, addr) = streamed().await;
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let id = s.client_new(addr);
        let cl = s.cl(id).unwrap();
        cl.client_state = ClientState::Connected;
        cl.conn_state = ConnState::ClientConnectFinished;
        s.net.as_mut().unwrap().peers.get_mut(&addr).unwrap().ident = crate::net::Ident::Identified;
        let zc: ZoneChange_Struct = pod::zeroed();
        let wire = eq_rof2::encode(&Default::default(), OP_ZoneChange, pod::bytes(&zc)).unwrap();
        send(&mut s, &mut c, addr, OP_ZoneChange, &wire[0].data);
        send(&mut s, &mut c, addr, OP_Jump, &[]);
        s.zoning_datagram(addr, &mut rx).await;
        let n = s.net.as_ref().unwrap();
        assert!(n.next_is(&addr, OP_Jump), "left for the tick");
    }

    /// A client that is in the zone, and nothing in its stream yet.
    async fn in_zone() -> (Server, eq_stream::Connection, SocketAddr, u16) {
        let (mut s, c, addr) = streamed().await;
        let id = s.client_new(addr);
        let cl = s.cl(id).unwrap();
        cl.client_state = ClientState::Connected;
        cl.conn_state = ConnState::ClientConnectFinished;
        s.net.as_mut().unwrap().peers.get_mut(&addr).unwrap().ident = crate::net::Ident::Identified;
        (s, c, addr, id)
    }

    /// How many packets of the stream of `addr` are waiting for the tick.
    fn left(s: &Server, addr: SocketAddr) -> usize {
        s.net.as_ref().unwrap().peers[&addr].conn.incoming.len()
    }

    async fn arrive(s: &mut Server, addr: SocketAddr) {
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.zoning_datagram(addr, &mut rx).await;
    }

    fn say(text: &str) -> Vec<u8> {
        let mut b = vec![0; size_of::<ChannelMessage_Struct>()];
        b.extend_from_slice(text.as_bytes());
        b.push(0);
        b
    }

    /// `say(text)` as the RoF2 client writes it: two names, 4 bytes, language, channel, 5, skill, text.
    fn say_wire(text: &str) -> Vec<u8> {
        let mut b = vec![0; 2 + 4 + 4 + 4 + 5 + 4];
        b.extend_from_slice(text.as_bytes());
        b.push(0);
        b
    }

    /// A click is handled when it arrives, but never ahead of an earlier packet: what follows a packet
    /// that waits for the tick waits with it.
    #[tokio::test]
    async fn clicks_are_taken_on_arrival_up_to_the_first_packet_that_is_not_one() {
        let (mut s, mut c, addr, _id) = in_zone().await;
        for op in [OP_ShopEnd, OP_ShopEnd, OP_AutoAttack, OP_ShopEnd] {
            send(&mut s, &mut c, addr, op, &[0; 4]);
        }
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 2);
        assert!(s.net.as_ref().unwrap().next_is(&addr, OP_AutoAttack));
        // a click that arrives later does not pass them either
        send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 3);

        // movement ahead of a click holds it
        let (mut s, mut c, addr, _id) = in_zone().await;
        send(&mut s, &mut c, addr, OP_Jump, &[]);
        send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 2);
    }

    /// Combat, movement, item clicks and '#' / '^' commands keep the tick's pace; talking does not.
    #[tokio::test]
    async fn combat_and_commands_are_left_for_the_tick() {
        for op in [
            OP_AutoAttack,
            OP_AutoFire,
            OP_CastSpell,
            OP_CombatAbility,
            OP_Taunt,
            OP_ClientUpdate,
            OP_SpawnAppearance,
            OP_ItemVerifyRequest,
            // a corpse refuses a second one within 10 ms
            OP_LootItem,
        ] {
            assert!(!is_click(op, &[0; 64]), "{op:?}");
        }
        assert!(is_click(OP_ChannelMessage, &say("Hail, a guard")));
        for command in ["^attack", "#kill"] {
            assert!(!is_click(OP_ChannelMessage, &say(command)), "{command}");
        }
        for (text, waits) in [("Hail, a guard", 0), ("^attack", 1)] {
            let (mut s, mut c, addr, _id) = in_zone().await;
            send(&mut s, &mut c, addr, OP_ChannelMessage, &say_wire(text));
            arrive(&mut s, addr).await;
            assert_eq!(left(&s, addr), waits, "{text}");
        }
    }

    /// A client gets `CLICKS_PER_TICK` of them between two ticks; the tick takes the rest and starts the
    /// count again.
    #[tokio::test]
    async fn a_flood_of_clicks_is_limited_between_ticks() {
        let (mut s, mut c, addr, id) = in_zone().await;
        for _ in 0..20 {
            send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
        }
        arrive(&mut s, addr).await;
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 20 - CLICKS_PER_TICK as usize);
        assert!(s.client_process(id).await);
        assert_eq!(left(&s, addr), 0);
        send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 0);
    }

    /// A client that is zoning, waits for world, is linkdead or was kicked: its clicks are the tick's.
    #[tokio::test]
    async fn a_client_on_its_way_out_keeps_its_clicks_for_the_tick() {
        let out: [fn(&mut Client); 5] = [
            |c| c.zoning = true,
            |c| c.zone_request = ZoneRequest::Asked(std::time::Instant::now()),
            |c| c.zone_request = ZoneRequest::Granted(std::time::Instant::now()),
            |c| c.client_state = ClientState::LinkDead,
            |c| c.client_state = ClientState::Kicked,
        ];
        for (i, leave) in out.into_iter().enumerate() {
            let (mut s, mut c, addr, id) = in_zone().await;
            leave(s.cl(id).unwrap());
            send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
            arrive(&mut s, addr).await;
            assert_eq!(left(&s, addr), 1, "case {i}");
        }
    }

    /// World is read before the clients: its kick that waits beside a click comes first, and the click
    /// is not handled.
    #[tokio::test]
    async fn a_kick_from_world_comes_before_a_click() {
        for kicked in [true, false] {
            let (mut s, mut c, addr, id) = in_zone().await;
            s.cl(id).unwrap().account_id = 7;
            send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut k: crate::structs::emu::ServerKickPlayer_Struct = pod::zeroed();
            k.account_id = if kicked { 7 } else { 8 };
            let kick = LinkEvent::Message(crate::servertalk::OP_KICK_PLAYER, pod::to_vec(&k));
            tx.send(("world", kick)).unwrap();
            s.zoning_datagram(addr, &mut rx).await;
            let state = s.cl(id).unwrap().client_state;
            assert_eq!(state == ClientState::Kicked, kicked);
            assert_eq!(left(&s, addr), usize::from(kicked));
        }
    }

    /// A click that gets its client kicked (a bank move with no banker near) ends it as the tick would:
    /// the click behind it is not handled.
    #[tokio::test]
    async fn a_click_that_kicks_ends_the_row() {
        let (mut s, mut c, addr, id) = in_zone().await;
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1001;
        let item = crate::item_instance::ItemInstance::create_base(
            std::sync::Arc::new(d),
            1,
            &mut s.items.serials,
        );
        s.cl(id).unwrap().character_id = 9;
        let items = &mut s.cl(id).unwrap().items;
        items.loaded = true;
        items.inv.put_item(2000, item);
        let b = crate::itest_items::mv(2000, 23, 0);
        send(&mut s, &mut c, addr, OP_MoveItem, &b);
        send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
        arrive(&mut s, addr).await;
        assert!(
            s.cl(id)
                .is_none_or(|c| c.client_state != ClientState::Connected),
            "kicked"
        );
        let peer = s.net.as_ref().unwrap().peers.get(&addr);
        assert!(peer.is_none_or(|p| p.conn.incoming.len() == 1));
    }

    /// A click in a cast waits for the tick, which ends a cast that is due before it reads the packets:
    /// before, an item moved right as the cast bar was full kicked the client.
    #[tokio::test]
    async fn a_click_in_a_cast_waits_for_the_tick() {
        let (mut s, mut c, addr, id) = in_zone().await;
        let spell = crate::spell_effects::tests::spell(200, 0, 0, 0, false);
        s.cl(id).unwrap().casting.active =
            Some(crate::spells::Cast::npc(spell.into(), id, 0, 0, 0));
        send(&mut s, &mut c, addr, OP_ShopEnd, &[]);
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 1);
        s.cl(id).unwrap().casting.active = None;
        arrive(&mut s, addr).await;
        assert_eq!(left(&s, addr), 0);
    }

    /// One zone request at a time: a second OP_ZoneChange before world answered neither saves nor asks
    /// again (nor cancels the one that is under way).
    #[tokio::test]
    async fn a_repeated_zone_change_is_ignored_while_the_request_is_open() {
        // zone id 0 with no zone line nearby: an idle client gets a cancel
        let zc: ZoneChange_Struct = pod::zeroed();
        for open in [true, false] {
            let (mut s, _c, addr) = streamed().await;
            let id = s.client_new(addr);
            let cl = s.cl(id).unwrap();
            cl.client_state = ClientState::Connected;
            cl.zoning = true;
            cl.lock_save_position = true;
            if open {
                cl.zone_request = ZoneRequest::Asked(Instant::now());
            }
            s.handle_zone_change(id, pod::bytes(&zc)).await;
            let cl = s.cl(id).unwrap();
            assert_eq!(cl.outbox.is_empty(), open);
            assert_eq!((cl.zoning, cl.lock_save_position), (open, open));
        }
    }

    /// What a world message queued for a zoning client is on the wire at once; another client's packets
    /// wait for the tick.
    #[tokio::test]
    async fn pump_zoning_sends_to_zoning_clients_only() {
        let (mut s, _c, _addr) = streamed().await;
        let mut ends = vec![];
        for zoning in [true, false] {
            let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            sock.set_read_timeout(Some(std::time::Duration::from_millis(200)))
                .unwrap();
            let addr = sock.local_addr().unwrap();
            let mut c = eq_stream::Connection::new_client(3, Instant::now());
            exchange(&mut s, &mut c, addr);
            let id = s.client_new(addr);
            let cl = s.cl(id).unwrap();
            cl.client_state = ClientState::Connected;
            cl.zoning = zoning;
            cl.queue(OP_ZoneChange, vec![0; size_of::<ZoneChange_Struct>()]);
            ends.push((id, sock));
        }
        s.net.as_ref().unwrap().sock.writable().await.unwrap();
        s.pump_zoning();
        let mut buf = [0u8; 2048];
        assert!(ends[0].1.recv(&mut buf).is_ok(), "sent without a tick");
        assert!(ends[1].1.recv(&mut buf).is_err());
        assert_eq!(s.cl(ends[1].0).unwrap().outbox.len(), 1);
    }

    fn traveller(s: &mut Server, addr: SocketAddr, state: ZoneRequest) -> u16 {
        let id = s.client_new(addr);
        let cl = s.cl(id).unwrap();
        cl.name = b"Tester".to_vec();
        cl.client_state = ClientState::Connected;
        cl.conn_state = ConnState::ClientConnectFinished;
        cl.zoning = true;
        cl.lock_save_position = true;
        cl.zone_request = state;
        id
    }

    fn zone_change(zone_id: u16) -> Vec<u8> {
        let mut zc: ZoneChange_Struct = pod::zeroed();
        zc.zoneID = zone_id;
        let wire = eq_rof2::encode(&Default::default(), OP_ZoneChange, pod::bytes(&zc)).unwrap();
        wire[0].data.clone()
    }

    fn refusal() -> crate::structs::emu::ZoneToZone_Struct {
        let mut z: crate::structs::emu::ZoneToZone_Struct = pod::zeroed();
        pod::strn0cpy(&mut z.name, b"Tester");
        z.current_zone_id = 2;
        z.requested_zone_id = 4;
        z
    }

    /// An item move served while world has not answered would save behind the flush the request waits
    /// for, and the next zone process would read the item where it was: everything waits.
    #[tokio::test]
    async fn every_packet_waits_for_worlds_answer_to_the_zone_request() {
        for state in [
            ZoneRequest::Saving(Instant::now()),
            ZoneRequest::Asked(Instant::now()),
        ] {
            let (mut s, mut c, addr) = streamed().await;
            let id = traveller(&mut s, addr, state);
            send(&mut s, &mut c, addr, OP_MoveItem, &[0; 28]);
            s.client_packets(id, None, false).await;
            assert!(s.net.as_ref().unwrap().has_input(&addr), "{state:?}");
        }
    }

    /// From world's yes only the OP_DeleteSpawn is served: a repeated OP_ZoneChange would be a cheat
    /// report and a cancel. After a few seconds a client that stayed is served as before.
    #[tokio::test]
    async fn after_the_grant_only_delete_spawn_is_served() {
        use std::time::Duration;
        let long_ago = Instant::now() - Duration::from_secs(6);
        for (granted, ignored) in [(Instant::now(), true), (long_ago, false)] {
            let (mut s, mut c, addr) = streamed().await;
            let id = traveller(&mut s, addr, ZoneRequest::Granted(granted));
            send(&mut s, &mut c, addr, OP_ZoneChange, &zone_change(0));
            send(&mut s, &mut c, addr, OP_DeleteSpawn, &[0; 4]);
            s.client_packets(id, None, false).await;
            let cl = s.cl(id).unwrap();
            // the cancel clears both
            assert_eq!((cl.zoning, cl.lock_save_position), (ignored, ignored));
            assert_eq!(cl.client_state, ClientState::Disconnected);
        }
    }

    /// A summon (respawn, evac) while the first request is open: its OP_ZoneChange is not lost when
    /// world refuses the first, and runs with its zone mode.
    #[tokio::test]
    async fn a_zone_change_that_waited_runs_when_world_refuses_the_first() {
        use crate::client::ZoneMode;
        let (mut s, mut c, addr) = streamed().await;
        let id = traveller(&mut s, addr, ZoneRequest::Asked(Instant::now()));
        s.move_pc_mode(id, 2, 0, [10.0, 20.0, 3.0, 0.0], ZoneMode::GMSummon);
        send(&mut s, &mut c, addr, OP_ZoneChange, &zone_change(2));
        s.client_packets(id, None, false).await;
        assert!(s.net.as_ref().unwrap().has_input(&addr), "waits");
        s.zone_to_zone_reply(&refusal()).await;
        s.client_packets(id, None, false).await;
        let cl = s.cl(id).unwrap();
        assert!(matches!(cl.zone_request, ZoneRequest::Granted(_)));
        assert_eq!(cl.position[..3], [10.0, 20.0, 3.0]);
        assert_eq!(cl.zone_mode, ZoneMode::ZoneUnsolicited);
    }

    #[tokio::test]
    async fn a_held_delete_spawn_is_served_after_a_refusal() {
        let (mut s, mut c, addr) = streamed().await;
        let id = traveller(&mut s, addr, ZoneRequest::Asked(Instant::now()));
        send(&mut s, &mut c, addr, OP_DeleteSpawn, &[0; 4]);
        s.client_packets(id, None, false).await;
        assert_eq!(s.cl(id).unwrap().client_state, ClientState::Connected);
        s.zone_to_zone_reply(&refusal()).await;
        s.client_packets(id, None, false).await;
        assert_eq!(s.cl(id).unwrap().client_state, ClientState::Disconnected);
    }

    /// The entity id a request was saved for changes when the client dies meanwhile.
    #[tokio::test]
    async fn a_client_rekeyed_while_saving_is_still_asked_and_saving_ends() {
        let (mut s, _c, addr) = streamed().await;
        let old = traveller(&mut s, addr, ZoneRequest::Saving(Instant::now()));
        let new = s.entity.rekey_client(old).unwrap();
        let req = pod::to_vec(&refusal());
        s.on_link_event(
            "zone_request",
            crate::servertalk::LinkEvent::Message(old, req),
        );
        assert!(matches!(
            s.cl(new).unwrap().zone_request,
            ZoneRequest::Asked(_)
        ));
        let long_ago = Instant::now() - std::time::Duration::from_secs(31);
        assert!(!ZoneRequest::Saving(long_ago).open());
    }
}
