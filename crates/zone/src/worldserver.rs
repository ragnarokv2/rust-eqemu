//! zone/worldserver.cpp: what zone tells world when the link comes up, and the world messages
//! this port handles. Messages the C++ reads without a size check are dropped here when shorter
//! than their struct (the C++ reads past the buffer).

use crate::pod::{self, strn0cpy};
use crate::servertalk::*;
use crate::structs::emu::*;
use crate::{Server, log};

/// `Chat::` colours used here (common/eq_constants.h)
pub mod chat {
    pub const WHITE: u32 = 0;
    pub const RED: u32 = 13;
    pub const YELLOW: u32 = 15;
    pub const EMOTE: u32 = 263;
    pub const NON_MELEE: u32 = 283;
    pub const MELEE_CRIT: u32 = 301;
    pub const SPELL_CRIT: u32 = 302;
    pub const DAMAGE_SHIELD: u32 = 329;
    pub const FOCUS_EFFECT: u32 = 333;
    pub const SHOUT: u32 = 262;
    pub const DEFAULT_TEXT: u32 = 273;
    pub const ECHO_TELL: u32 = 308;
    pub const SYSTEM: u32 = 335;
}

/// The compile_time sent in ServerOP_LSZoneBoot (`LAST_MODIFIED` = `__TIMESTAMP__` in the C++).
const COMPILE_TIME: &str = concat!("rust-zone ", env!("CARGO_PKG_VERSION"));

impl Server {
    /// WorldServer::OnConnected
    pub fn world_on_connected(&mut self) {
        let mut ln: LaunchName_Struct = pod::zeroed();
        strn0cpy(&mut ln.launcher_name, self.launcher_name.as_bytes());
        strn0cpy(&mut ln.zone_name, self.launched_name.as_bytes());
        self.world.send(OP_SET_LAUNCH_NAME, pod::bytes(&ln));
        self.send_connect_info();

        if let Some(z) = &self.zone {
            let (id, inst, desc) = (z.zone_id, z.instance_id, z.description());
            self.set_zone_data(id, inst);
            self.update_who_all(true);
            self.send_emote_message(None, 0, chat::YELLOW, &format!("Zone Connected | {desc}"));
            self.get_time_sync();
        } else {
            self.set_zone_data(0, 0);
        }

        let mut zb: ZoneBoot_Struct = pod::zeroed();
        strn0cpy(&mut zb.compile_time, COMPILE_TIME.as_bytes());
        self.world.send(OP_LS_ZONE_BOOT, pod::bytes(&zb));
    }

    /// ServerOP_SetConnectInfo: this zone's port and addresses. Without a port (0) world assigns the next
    /// free one of its range and answers with it.
    pub fn send_connect_info(&mut self) {
        let mut sci: ServerConnectInfo = pod::zeroed();
        sci.port = self.cfg.zone_port;
        if !self.cfg.world_address.is_empty() {
            strn0cpy(&mut sci.address, self.cfg.world_address.as_bytes());
        }
        if !self.cfg.local_address.is_empty() {
            strn0cpy(&mut sci.local_address, self.cfg.local_address.as_bytes());
        }
        sci.process_id = std::process::id();
        self.world.send(OP_SET_CONNECT_INFO, pod::bytes(&sci));
    }

    /// WorldServer::SendEmoteMessage(to, guilddbid, minstatus = Player, type, message).
    /// Without a world link and no `to`, the C++ shows it to this zone's clients instead.
    pub fn send_emote_message(
        &mut self,
        to: Option<&[u8]>,
        guilddbid: u32,
        typ: u32,
        msg: &str,
    ) -> bool {
        self.send_emote_message_min(to, guilddbid, 0, typ, msg)
    }

    /// `send_emote_message` with the minimum account status that sees it
    pub fn send_emote_message_min(
        &mut self,
        to: Option<&[u8]>,
        guilddbid: u32,
        min_status: i16,
        typ: u32,
        msg: &str,
    ) -> bool {
        // vsnprintf into a 4096 byte buffer
        let mut m = eq_db_repos::latin1_encode(msg);
        m.truncate(4095);
        if !self.world.connected() && to.is_none() {
            self.message_status(guilddbid, min_status, typ, &m);
            return false;
        }
        let mut sem: ServerEmoteMessage_Struct = pod::zeroed();
        sem.r#type = typ;
        if let Some(t) = to {
            strn0cpy(&mut sem.to, t);
        }
        sem.guilddbid = guilddbid;
        sem.minstatus = min_status as _;
        let mut b = pod::to_vec(&sem);
        // message[0] is the flexible tail: sizeof(struct) + strlen + 1
        b.truncate(core::mem::offset_of!(ServerEmoteMessage_Struct, message));
        b.extend_from_slice(&m);
        b.push(0);
        let want = size_of::<ServerEmoteMessage_Struct>() + m.len() + 1;
        b.resize(want, 0);
        self.world.send(OP_EMOTE_MESSAGE, &b)
    }

    /// WorldServer::HandleMessage
    pub fn world_handle_message(&mut self, op: u16, d: &[u8]) {
        let hooks = self.hooks.clone();
        if hooks.world_message(self, op, d) {
            return;
        }
        match op {
            0 | OP_KEEP_ALIVE => {}
            OP_SET_CONNECT_INFO => {
                let Some(sci) = exact::<ServerConnectInfo>(d) else {
                    return;
                };
                if sci.port == 0 {
                    log!(
                        Error,
                        "World did not have a port to assign from this server, the port range was not large enough."
                    );
                    self.running = false;
                } else {
                    log!(Info, "World assigned Port [{}] for this zone", { sci.port });
                    self.cfg.zone_port = sci.port;
                }
            }
            OP_ACCEPT_WORLD_ENTRANCE => {
                let Some(mut wtz) = exact::<WorldToZone_Struct>(d) else {
                    return;
                };
                let Some(z) = &self.zone else { return };
                wtz.response = if z.is_full(self.numclients) { -1 } else { 1 };
                self.world.send(op, pod::bytes(&wtz));
            }
            OP_ZONE_TO_ZONE_REQUEST => self.world_zone_to_zone(d),
            OP_CONSENT => self.world_consent(d),
            OP_CONSENT_RESPONSE => self.world_consent_response(d),
            OP_TRADER_MESSAGING => self.world_trader_messaging(d),
            OP_PARCEL_DELIVERY => self.defer(Deferred::Parcel(op, d.to_vec())),
            OP_PARCEL_PRUNE => self.defer(Deferred::Parcel(op, d.to_vec())),
            OP_BAZAAR_PURCHASE => self.defer(Deferred::Parcel(op, d.to_vec())),
            OP_REZZ_PLAYER => self.world_rezz_player(d),
            OP_REZZ_PLAYER_REJECT => self.world_rezz_reject(&pod::cstr_u8(d)),
            OP_IS_OWNER_ONLINE => self.world_owner_online(d),
            OP_DEPOP_ALL_PLAYERS_CORPSES | OP_DEPOP_PLAYER_CORPSE => {
                self.world_depop_player_corpses(op, d)
            }
            OP_ZONE_ENDING => {
                if self.retire_decide() {
                    self.defer(Deferred::ZoneShutdown);
                }
            }
            OP_SHUTDOWN_ALL => {
                self.defer(Deferred::ShutdownAll);
            }
            OP_ZONE_SHUTDOWN => {
                let Some(s) = exact::<ServerZoneStateChange_Struct>(d) else {
                    log!(
                        Error,
                        "Wrong size on ServerOP_ZoneShutdown. Got: [{}] Expected: [{}]",
                        d.len(),
                        size_of::<ServerZoneStateChange_Struct>()
                    );
                    return;
                };
                match &self.zone {
                    None => self.set_zone_data(0, 0),
                    Some(z) => {
                        let desc = z.description();
                        self.send_emote_message(
                            None,
                            0,
                            chat::YELLOW,
                            &format!("Zone Shutdown | {desc}"),
                        );
                        log!(
                            Info,
                            "Zone shutdown by {}.",
                            String::from_utf8_lossy(&pod::cstr(&s.admin_name))
                        );
                        self.defer(Deferred::ZoneShutdown);
                    }
                }
            }
            OP_ZONE_BOOTUP => {
                let Some(s) = exact::<ServerZoneStateChange_Struct>(d) else {
                    log!(
                        Error,
                        "Wrong size on ServerOP_ZoneShutdown. Got: [{}] Expected: [{}]",
                        d.len(),
                        size_of::<ServerZoneStateChange_Struct>()
                    );
                    return;
                };
                if let Some(z) = &self.zone {
                    let (id, inst, desc) = (z.zone_id, z.instance_id, z.description());
                    self.set_zone_data(id, inst);
                    if s.zone_id != id {
                        let admin = pod::cstr(&s.admin_name);
                        self.send_emote_message(
                            Some(&admin),
                            0,
                            chat::WHITE,
                            &format!("Zone Bootup Failed | {desc} Already running"),
                        );
                    }
                    return;
                }
                if s.admin_name[0] != 0 {
                    log!(
                        Info,
                        "Zone bootup by {}.",
                        String::from_utf8_lossy(&pod::cstr(&s.admin_name))
                    );
                }
                self.defer(Deferred::Bootup {
                    zone_id: s.zone_id,
                    instance_id: s.instance_id as u32,
                    is_static: s.is_static != 0,
                    zone_server_id: Some(s.zone_server_id),
                    auth: None,
                });
            }
            OP_ZONE_INC_CLIENT => {
                let Some(szic) = exact::<ServerZoneIncomingClient_Struct>(d) else {
                    log!(
                        Error,
                        "Wrong size on ServerOP_ZoneIncClient. Got: {}, Expected: {}",
                        d.len(),
                        size_of::<ServerZoneIncomingClient_Struct>()
                    );
                    return;
                };
                if let Some(z) = &self.zone {
                    let (id, inst) = (z.zone_id, z.instance_id);
                    self.set_zone_data(id, inst);
                    if szic.zoneid == id {
                        self.defer(Deferred::KickLsid(
                            szic.lsid,
                            "Dropped by world CLE subsystem",
                        ));
                        if let Some(z) = self.zone.as_mut() {
                            z.remove_auth_lsid(szic.lsid);
                            z.add_auth(&szic);
                        }
                    }
                } else if self.asleep {
                    // Unlike zone/worldserver.cpp:642-646, which boots here: world may have sent this
                    // before it read `OP_ZONE_ENDING` and can boot the zone elsewhere by now. Only a
                    // `ZoneBootup` brings this one back.
                    log!(Info, "Ignoring an incoming client after shutdown");
                } else {
                    self.defer(Deferred::Bootup {
                        zone_id: szic.zoneid,
                        instance_id: szic.instanceid as u32,
                        is_static: false,
                        zone_server_id: None,
                        auth: Some(Box::new(szic)),
                    });
                }
            }
            OP_DROP_CLIENT => {
                let Some(drop) = exact::<ServerZoneDropClient_Struct>(d) else {
                    return;
                };
                if let Some(z) = self.zone.as_mut() {
                    z.remove_auth_lsid(drop.lsid);
                    self.defer(Deferred::KickLsid(
                        drop.lsid,
                        "Dropped by world CLE subsystem",
                    ));
                }
            }
            OP_UPTIME => {
                let Some(sus) = exact::<ServerUptime_Struct>(d) else {
                    log!(
                        Error,
                        "Wrong size on ServerOP_Uptime. Got: {}, Expected: {}",
                        d.len(),
                        size_of::<ServerUptime_Struct>()
                    );
                    return;
                };
                let ms = crate::timer::current_time();
                let admin = pod::cstr(&sus.adminname);
                self.send_emote_message(
                    Some(&admin),
                    0,
                    chat::WHITE,
                    &format!(
                        "Zoneserver {} | Uptime: {}",
                        { sus.zoneserverid },
                        milliseconds_to_time(ms)
                    ),
                );
                // the C++ case has no break and falls into ServerOP_Petition (the list is the table here)
                log!(Info, "Got Server Requested Petition List Refresh");
            }
            OP_ZONE_REBOOT => log!(Info, "Got Server Requested Zone reboot"),
            OP_SYNC_WORLD_TIME => self.world_sync_time(d),
            OP_CHANGE_WID => {
                let Some(b) = d.get(..8).filter(|_| d.len() == 8) else {
                    log!(
                        Error,
                        "Wrong size on ServerChangeWID_Struct. Got: {}, Expected: 8",
                        d.len()
                    );
                    return;
                };
                let charid = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let newwid = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
                self.set_client_wid(charid, newwid);
            }
            crate::worldops::OP_VOICE_MACRO => self.world_voice_macro(d),
            crate::worldops::OP_KILL_PLAYER => self.world_kill_player(d),
            crate::worldops::OP_GM_GOTO => self.world_gm_goto(d),
            crate::worldops::OP_REVOKE => self.world_revoke(d),
            crate::worldops::OP_CAMERA_SHAKE => self.world_camera_shake(d),
            crate::worldops::OP_FLAG_UPDATE
            | crate::worldops::OP_SPAWN_STATUS_CHANGE
            | crate::worldops::OP_UPDATE_SPAWN
            | OP_ZONE_PLAYER => self.defer(Deferred::WorldOp(op, d.to_vec())),
            // the LDoN updates belong to the adventure code (the cross-zone range below drops them)
            OP_CZ_LDON_UPDATE | OP_WW_LDON_UPDATE => {
                self.defer(Deferred::Adventure(op, d.to_vec()))
            }
            0x4500..=0x4509 | 0x4750..=0x4758 => self.defer(Deferred::CzWw(op, d.to_vec())),
            OP_SPAWN_CONDITION | OP_SPAWN_EVENT => {
                self.defer(Deferred::Spawn(op, d.to_vec()));
            }
            OP_REFRESH_CENSORSHIP => self.defer(Deferred::Profanity),
            crate::worldops::OP_SPAWN_PLAYER_CORPSE => {
                self.defer(Deferred::SpawnCorpse(d.to_vec()))
            }
            OP_OOC_MUTE => {
                // ServerOP_OOCMute (ServerOOCMute_Struct { bool is_muted; })
                if let Some(&m) = d.first() {
                    self.ooc_muted = m != 0;
                }
            }
            OP_UCS_SERVER_STATUS_REPLY => {
                let Some(u) = pod::read::<UCSServerStatus_Struct>(d) else {
                    return;
                };
                if let Some(z) = self.zone.as_mut() {
                    if z.set_ucs_server_available(u.available != 0, u.timestamp) {
                        self.request_ucs_server_status();
                    }
                    // every client here is told the chat server again
                    let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
                    for id in ids {
                        self.reconnect_ucs(id);
                    }
                    log!(
                        Info,
                        "UCS Server is now [{}]",
                        if u.available == 1 {
                            "online"
                        } else {
                            "offline"
                        }
                    );
                }
            }
            0x0450..=0x0469 => {
                self.defer(Deferred::Dz(op, d.to_vec()));
            }
            OP_INSTANCE_UPDATE_TIME => {
                // ServerInstanceUpdateTime_Struct {instance_id u16, new_duration u32}
                if d.len() >= 6 {
                    let id = u16::from_le_bytes([d[0], d[1]]);
                    let secs = u32::from_le_bytes([d[2], d[3], d[4], d[5]]);
                    if self
                        .zone
                        .as_ref()
                        .is_some_and(|z| z.instance_id == u32::from(id))
                    {
                        self.set_instance_timer(secs);
                    }
                }
            }
            OP_GROUP_ID_REPLY
            | OP_GROUP_LEAVE
            | OP_GROUP_JOIN
            | OP_FORCE_GROUP_UPDATE
            | OP_OOZ_GROUP_MESSAGE
            | OP_DISBAND_GROUP
            | OP_SERVER_GROUP_INVITE
            | OP_SERVER_GROUP_FOLLOW
            | OP_SERVER_GROUP_FOLLOW_ACK
            | OP_SERVER_GROUP_CANCEL_INVITE => {
                self.defer(Deferred::Group(op, d.to_vec()));
            }
            0x0100..=0x010E | 0x0113 | 0x0114 => {
                self.defer(Deferred::Raid(op, d.to_vec()));
            }
            OP_REFRESH_GUILD
            | OP_DELETE_GUILD
            | OP_GUILD_RANK_UPDATE
            | OP_GUILD_CHAR_REFRESH
            | OP_GUILD_MEMBER_UPDATE
            | OP_REQUEST_ONLINE_GUILD_MEMBERS
            | OP_ONLINE_GUILD_MEMBERS_RESPONSE
            | OP_GUILD_PERMISSION_UPDATE
            | OP_GUILD_RANK_NAME_CHANGE
            | OP_GUILD_MEMBER_LEVEL_UPDATE
            | OP_GUILD_MEMBER_PUBLIC_NOTE
            | OP_GUILD_MEMBER_REMOVE
            | OP_GUILD_MEMBER_ADD
            | OP_GUILD_CHANNEL
            | OP_GUILD_URL
            | OP_GUILD_SEND_GUILD_LIST
            | OP_GUILD_MEMBERS_LIST
            | crate::lfg::OP_LFGUILD_UPDATE
            | 0x0070
            | 0x0072..=0x0077 => {
                self.defer(Deferred::Guild(op, d.to_vec()));
            }
            0x0304 | 0x0305 | 0x0306 | 0x0308 | 0x0309 | 0x0312 | 0x0314 | 0x0319 => {
                self.defer(Deferred::SharedTask(op, d.to_vec()));
            }
            OP_ADVENTURE_REQUEST_ACCEPT
            | OP_ADVENTURE_REQUEST_DENY
            | OP_ADVENTURE_CREATE_DENY
            | OP_ADVENTURE_DATA
            | OP_ADVENTURE_DATA_CLEAR
            | OP_ADVENTURE_CLICK_DOOR_REPLY
            | OP_ADVENTURE_CLICK_DOOR_ERROR
            | OP_ADVENTURE_LEAVE_REPLY
            | OP_ADVENTURE_LEAVE_DENY
            | OP_ADVENTURE_COUNT_UPDATE
            | OP_ADVENTURE_ZONE_DATA
            | OP_ADVENTURE_FINISH
            | OP_ADVENTURE_LEADERBOARD => self.defer(Deferred::Adventure(op, d.to_vec())),
            crate::lfg::OP_LFG_MATCHES => self.world_lfg_matches(d),
            crate::lfg::OP_LFP_MATCHES => self.world_lfp_matches(d),
            crate::lfg::OP_QUERY_SERV_GENERIC => self.world_query_serv_generic(d),
            OP_BUYER_MESSAGING => self.defer(Deferred::Barter(d.to_vec())),
            // ServerOP_ServerReloadRequest: type (i32) first; world fans it out to the zones
            // ServerReload::Request {type, requires_zone_booted, reload_at_unix @8, ...}: WorldServer::QueueReload,
            // one per type (a later request of the type replaces it)
            OP_SERVER_RELOAD_REQUEST if d.len() >= 24 => {
                let kind = i32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                let at = i64::from_le_bytes(d[8..16].try_into().unwrap_or_default());
                self.reload_queue.insert(kind, at);
            }
            // ServerOP_UpdateSchedulerEvents
            0x4007 => self.defer(Deferred::SchedulerReload),
            // ServerOP_HotReloadQuests
            0x4001 => self.world_hot_reload_quests(d),
            // ServerOP_ChangeSharedMem (hotfix name): the items and spells are read again. The hotfix name
            // picks upstream's shared memory files; this zone reads both from the database.
            0x0065 => {
                self.defer(Deferred::Reload(crate::hot_reload::kind::ITEMS));
                self.defer(Deferred::Reload(crate::hot_reload::kind::SPELLS));
            }
            // ServerOP_QGlobalUpdate / QGlobalDelete: upstream updates its cache of another zone's quest
            // global; this zone keeps no cache (the quest globals are read from the table on every call)
            0x0061 | 0x0062 => {}
            _ => self.world_handle_client_message(op, d),
        }
    }

    /// ServerOP_ZoneToZoneRequest: a request for this zone (answer full/ok) or world's answer to
    /// one of our clients zoning out.
    fn world_zone_to_zone(&mut self, d: &[u8]) {
        let Some(mut ztz) = exact::<ZoneToZone_Struct>(d) else {
            return;
        };
        let Some(z) = &mut self.zone else { return };
        if ztz.current_zone_id == z.zone_id && ztz.current_instance_id == z.instance_id {
            self.defer(Deferred::ZoneToZoneReply(Box::new(ztz)));
        } else {
            ztz.response = if z.is_full(self.numclients) { -1 } else { 1 };
            // (guard, not in the C++) an accepted client takes seconds to come over: the idle
            // countdown starts again. A slower one finds world booting the zone again.
            if ztz.response == 1 {
                let d = z.autoshutdown_timer.duration();
                z.autoshutdown_timer.start(d);
                // it has asked world whether it may shut down: no longer, this client is coming
                if z.retiring.take().is_some() {
                    self.tell_world_ending(false);
                }
            }
            self.world.send(OP_ZONE_TO_ZONE_REQUEST, pod::bytes(&ztz));
        }
    }

    /// ServerOP_SyncWorldTime
    fn world_sync_time(&mut self, d: &[u8]) {
        let Some(z) = self.zone.as_mut() else { return };
        if z.is_zone_time_localized {
            log!(
                Info,
                "Received request to sync time from world, but our time is localized currently"
            );
            return;
        }
        let Some(t) = pod::read::<eqTimeOfDay>(d) else {
            return;
        };
        log!(Info, "[HandleMessage] Received Message SyncWorldTime");
        z.zone_time
            .set_current_eq_time_of_day(t.start_eqtime, t.start_realtime);
        let now = crate::unix_now();
        let tod = z
            .zone_time
            .get_current_eq_time_of_day(now)
            .unwrap_or(pod::zeroed());
        z.zone_has_current_time = true;
        let h = tod.hour as i32;
        log!(
            Info,
            "Time Broadcast Packet: EQTime [{:02}:{}{} {}]",
            if (h - 1) % 12 == 0 { 12 } else { (h - 1) % 12 },
            if tod.minute < 10 { "0" } else { "" },
            tod.minute,
            if h >= 13 { "pm" } else { "am" }
        );
        self.queue_clients_time_of_day(&tod);
    }
}

/// `pack->size == sizeof(T)` then the struct.
pub fn exact<T: pod::Pod>(d: &[u8]) -> Option<T> {
    if d.len() != size_of::<T>() {
        return None;
    }
    pod::read(d)
}

/// Strings::MillisecondsToTime (SecondsToTime(ms, true))
pub fn milliseconds_to_time(ms: u32) -> String {
    let duration = ms as i32;
    if duration <= 0 {
        return "Unknown".into();
    }
    if duration < 1000 {
        return format!(
            "{duration} Millisecond{}",
            if duration != 1 { "s" } else { "" }
        );
    }
    let mut t = (duration as f32 / 1000.0).ceil() as i32;
    let days = t / 86400;
    t %= 86400;
    let hours = t / 3600;
    t %= 3600;
    let minutes = t / 60;
    let seconds = t % 60;
    let p: Vec<String> = [
        (days, "Day"),
        (hours, "Hour"),
        (minutes, "Minute"),
        (seconds, "Second"),
    ]
    .into_iter()
    .filter(|(v, _)| *v != 0)
    .map(|(v, n)| format!("{v} {n}{}", if v == 1 { "" } else { "s" }))
    .collect();
    match p.len() {
        0 => "Unknown".into(),
        1 => p[0].clone(),
        2 => format!("{} and {}", p[0], p[1]),
        n => format!("{}, and {}", p[..n - 1].join(", "), p[n - 1]),
    }
}

/// Work a world message asks for that needs the database or touches the whole zone: the C++ does
/// it inside HandleMessage; here it runs right after, on the same task, in the same order.
pub enum Deferred {
    Bootup {
        zone_id: u32,
        instance_id: u32,
        is_static: bool,
        zone_server_id: Option<u32>,
        auth: Option<Box<ServerZoneIncomingClient_Struct>>,
    },
    ZoneShutdown,
    ShutdownAll,
    /// ServerOP_ServerReloadRequest (a `ServerReload::Type`)
    Reload(i32),
    SchedulerReload,
    /// ServerOP_RefreshCensorship
    Profanity,
    /// ServerOP_SpawnPlayerCorpse
    SpawnCorpse(Vec<u8>),
    KickLsid(u32, &'static str),
    ZoneToZoneReply(Box<ZoneToZone_Struct>),
    /// ServerOP_SpawnCondition / ServerOP_SpawnEvent (they touch the database)
    Spawn(u16, Vec<u8>),
    Group(u16, Vec<u8>),
    Raid(u16, Vec<u8>),
    Dz(u16, Vec<u8>),
    Guild(u16, Vec<u8>),
    SharedTask(u16, Vec<u8>),
    CzWw(u16, Vec<u8>),
    /// the zone-in reads of a client are in the mailbox (zone_entry.rs)
    ZoneEntry(Vec<u8>),
    WorldOp(u16, Vec<u8>),
    Barter(Vec<u8>),
    /// ServerOP_ParcelDelivery / ServerOP_ParcelPrune
    Parcel(u16, Vec<u8>),
    Adventure(u16, Vec<u8>),
    /// a sale to a merchant whose transaction is over, and whether it is written
    Sale(Box<crate::merchant::Sale>, bool),
}

impl Server {
    pub fn defer(&mut self, d: Deferred) {
        if matches!(
            d,
            Deferred::Raid(..) | Deferred::SharedTask(..) | Deferred::Dz(..)
        ) {
            // what a client zoning in has prefetched about them may be stale now (zone_entry.rs)
            self.connect_seq
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.deferred.push(d);
    }

    /// WorldServer::Process: the first queued reload whose time has passed runs (one per pass).
    pub(crate) async fn process_reload_queue(&mut self) {
        let now = crate::unix_now();
        let Some((&kind, _)) = self.reload_queue.iter().find(|e| *e.1 < now) else {
            return;
        };
        self.reload_queue.remove(&kind);
        for l in self.server_reload(kind, None).await {
            eq_log::info!("[zone] {l}");
        }
    }

    /// [`Self::run_deferred`] with its future built here, not in the caller's frame: a second unboxed
    /// call in the zone loop takes 44 KB more of a debug build's stack.
    pub(crate) fn run_deferred_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(self.run_deferred())
    }

    pub async fn run_deferred(&mut self) {
        while !self.deferred.is_empty() {
            let d = self.deferred.remove(0);
            match d {
                Deferred::Bootup {
                    zone_id,
                    instance_id,
                    is_static,
                    zone_server_id,
                    auth,
                } => {
                    let ok = self.zone_bootup(zone_id, instance_id, is_static).await;
                    if let Some(z) = self.zone.as_mut() {
                        if let Some(id) = zone_server_id {
                            z.zone_server_id = id;
                        }
                        if ok && let Some(a) = auth {
                            z.add_auth(&a);
                        }
                    }
                }
                Deferred::Reload(kind) => {
                    for l in self.server_reload(kind, None).await {
                        eq_log::info!("[zone] {l}");
                    }
                }
                Deferred::Profanity => self.load_profanity().await,
                Deferred::SpawnCorpse(d) => self.world_spawn_player_corpse(&d).await,
                Deferred::SchedulerReload => {
                    log!(Info, "Received signal from world to update");
                    self.scheduler_load().await;
                }
                Deferred::ZoneShutdown => self.zone_shutdown(false).await,
                Deferred::ShutdownAll => {
                    self.save_all().await;
                    self.shutdown_process().await;
                }
                Deferred::KickLsid(lsid, why) => self.kick_and_save_lsid(lsid, why).await,
                Deferred::ZoneToZoneReply(z) => self.zone_to_zone_reply(&z).await,
                Deferred::Spawn(OP_SPAWN_CONDITION, d) => self.world_spawn_condition(&d).await,
                Deferred::Spawn(_, d) => self.world_spawn_event(&d).await,
                Deferred::Group(op, d) => self.world_handle_group_message(op, &d).await,
                Deferred::Raid(op, d) => self.world_handle_raid_message(op, &d).await,
                Deferred::Dz(op, d) => self.world_handle_dz_message(op, &d).await,
                Deferred::Guild(op, d) => self.world_handle_guild_message(op, &d).await,
                Deferred::SharedTask(op, d) => self.world_shared_task_message(op, &d).await,
                Deferred::CzWw(op, d) => self.world_cz_ww(op, &d).await,
                Deferred::ZoneEntry(d) => self.zone_entry_ready(&d).await,
                Deferred::WorldOp(op, d) => self.world_op_deferred(op, &d).await,
                Deferred::Barter(d) => self.world_buyer_messaging(&d).await,
                Deferred::Parcel(OP_PARCEL_DELIVERY, d) => self.world_parcel_delivery(&d).await,
                Deferred::Parcel(OP_BAZAAR_PURCHASE, d) => self.world_bazaar_purchase(&d).await,
                Deferred::Parcel(_, _) => self.world_parcel_prune().await,
                Deferred::Adventure(op, d) => self.world_adventure(op, &d).await,
                // boxed: this frame is under a whole zone boot
                Deferred::Sale(sale, written) => Box::pin(self.finish_sale(*sale, written)).await,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ServerOP_ChangeSharedMem queues the item and spell reloads; ServerOP_QGlobalUpdate / QGlobalDelete are
    /// taken and dropped (no quest global cache). Before, all three fell through to the client messages.
    #[test]
    fn shared_mem_change_reloads_items_and_spells_and_qglobals_are_dropped() {
        use crate::hot_reload::kind;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.world_handle_message(0x0065, b"hotfix_\0");
        let kinds: Vec<i32> = s
            .deferred
            .iter()
            .filter_map(|d| match d {
                Deferred::Reload(k) => Some(*k),
                _ => None,
            })
            .collect();
        assert_eq!(kinds, [kind::ITEMS, kind::SPELLS]);
        let before = s.deferred.len();
        s.world_handle_message(0x0061, &[0u8; 220]);
        s.world_handle_message(0x0062, &[0u8; 80]);
        assert_eq!(s.deferred.len(), before);
    }

    #[test]
    fn uptime_text_like_strings_cpp() {
        // the cases of Strings::SecondsToTime(duration, true)
        assert_eq!(milliseconds_to_time(0), "Unknown");
        assert_eq!(milliseconds_to_time(1), "1 Millisecond");
        assert_eq!(milliseconds_to_time(999), "999 Milliseconds");
        assert_eq!(milliseconds_to_time(1001), "2 Seconds");
        assert_eq!(milliseconds_to_time(61_000), "1 Minute and 1 Second");
        assert_eq!(milliseconds_to_time(120_000), "2 Minutes");
        assert_eq!(
            milliseconds_to_time(90_061_000),
            "1 Day, 1 Hour, 1 Minute, and 1 Second"
        );
        assert_eq!(milliseconds_to_time(86_460_000), "1 Day and 1 Minute");
    }
}
