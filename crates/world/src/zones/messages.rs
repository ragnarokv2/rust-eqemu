//! What a zone sends to world (ZoneServer::HandleMessage).

use super::*;

impl World {
    // ---- ZoneServer::HandleMessage ----

    pub async fn zone_handle_message(&mut self, zs: u32, op: u16, p: &[u8]) {
        let n = p.len();
        let h = self.hooks.clone();
        if h.zone_message(self, zs, op, p) {
            return;
        }
        match op {
            0 | ops::KeepAlive | ops::ZAAuth => {}
            ops::LSZoneBoot => {
                if n == sz!(ZoneBoot_Struct)
                    && let Some(b) = read::<ZoneBoot_Struct>(p)
                    && let Some(z) = self.zone_mut(zs)
                {
                    z.compiled = cpy(&cstr(&b.compile_time), 25);
                }
            }
            ops::GroupInvite => {
                if n == sz!(GroupInvite_Struct)
                    && let Some(g) = read::<GroupInvite_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.invitee_name), op, p);
                }
            }
            ops::GroupFollow => {
                if n == sz!(ServerGroupFollow_Struct)
                    && let Some(g) = read::<ServerGroupFollow_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.gf.name1), op, p);
                }
            }
            ops::GroupFollowAck => {
                if n == sz!(ServerGroupFollowAck_Struct)
                    && let Some(g) = read::<ServerGroupFollowAck_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.Name), op, p);
                }
            }
            ops::GroupCancelInvite => {
                if n == sz!(GroupCancel_Struct)
                    && let Some(g) = read::<GroupCancel_Struct>(p)
                {
                    self.cl_send_packet(&cstr(&g.name1), op, p);
                }
            }
            ops::GroupIDReq => self.zone_send_group_ids(zs),
            ops::GroupLeave | ops::GroupJoin => {
                if n == sz!(zsz::ServerGroupLeave_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::ForceGroupUpdate | ops::DisbandGroup => {
                if n == sz!(zsz::ServerDisbandGroup_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidAdd
            | ops::RaidRemove
            | ops::RaidDisband
            | ops::RaidLockFlag
            | ops::RaidChangeGroup
            | ops::UpdateGroup
            | ops::RaidGroupDisband
            | ops::RaidGroupLeader
            | ops::RaidLeader
            | ops::DetailsChange => {
                if n == sz!(zsz::ServerRaidGeneralAction_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidGroupAdd | ops::RaidGroupRemove => {
                if n == sz!(zsz::ServerRaidGroupAction_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidMOTD => {
                if n >= sz!(zsz::ServerRaidMOTD_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::RaidNote => {
                if n >= sz!(zsz::ServerRaidNote_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::PlayerEvent => self.player_event(p),
            ops::SpawnCondition => {
                if n == sz!(ServerSpawnCondition_Struct)
                    && let Some(s) = read::<ServerSpawnCondition_Struct>(p)
                {
                    self.zones_send_to_zone_instance(s.zoneID, s.instanceID, op, p);
                }
            }
            ops::SpawnEvent => {
                if n == sz!(ServerSpawnEvent_Struct)
                    && let Some(s) = read::<ServerSpawnEvent_Struct>(p)
                {
                    self.zones_send_to_zone_instance(s.zoneID, 0, op, p);
                }
            }
            ops::ChannelMessage => self.channel_message(zs, p),
            ops::EmoteMessage => {
                // the C++ reads the struct and message without a size check
                if n < sz!(ServerEmoteMessage_Struct) {
                    return;
                }
                let sem: ServerEmoteMessage_Struct = read_padded(p);
                let msg = cstr_at(&p[sz!(ServerEmoteMessage_Struct)..]).to_vec();
                self.send_emote_raw(
                    &cstr(&sem.to),
                    sem.guilddbid,
                    sem.minstatus,
                    sem.r#type,
                    &msg,
                );
            }
            ops::VoiceMacro => {
                if n < sz!(ServerVoiceMacro_Struct) {
                    return;
                }
                let v: ServerVoiceMacro_Struct = read_padded(p);
                if v.Type == VOICE_MACRO_TELL {
                    let to = cstr(&v.To);
                    let cle = self.find_character(&to);
                    let target = cle
                        .and_then(|c| self.cle(c))
                        .filter(|c| c.online >= Status::Zoning && c.server.is_some());
                    match target.and_then(|c| c.server) {
                        Some(s) => self.zone_send(s, op, p),
                        None => self.send_emote(
                            &cstr(&v.From),
                            0,
                            status::PLAYER,
                            chat::WHITE,
                            &format!("'{} is not online at this time'", lossy(&to)),
                        ),
                    }
                } else {
                    self.zones_send_all(op, p);
                }
            }
            ops::RezzPlayer => {
                self.zones_send_all(op, p);
                if n >= sz!(RezzPlayer_Struct) {
                    let r: RezzPlayer_Struct = read_padded(p);
                    eq_log::info!(
                        "[zone] Sent Rez packet for [{}]",
                        lossy(&cstr(&r.rez.your_name))
                    );
                }
            }
            ops::RezzPlayerReject => {
                let to = cstr_at(p).to_vec();
                self.cl_send_packet(&to, op, p);
            }
            ops::MultiLineMsg => {
                if n < sz!(ServerMultiLineMsg_Struct) {
                    return;
                }
                let m: ServerMultiLineMsg_Struct = read_padded(p);
                self.cl_send_packet(&cstr(&m.to), op, p);
            }
            ZONE_ENDING => self.zone_ending(zs, p.first().copied().unwrap_or(0)),
            ops::SetZone => {
                if n != sz!(SetZone_Struct) {
                    return;
                }
                let Some(s) = read::<SetZone_Struct>(p) else {
                    return;
                };
                if s.zoneid != 0 && self.zone_name(s.zoneid).is_some() {
                    self.zone_set_zone(zs, s.zoneid, s.instanceid as u32, s.staticzone != 0);
                } else {
                    self.zone_set_zone(zs, 0, 0, false);
                }
            }
            ops::SetConnectInfo => {
                if n != sz!(ServerConnectInfo) {
                    return;
                }
                let Some(sci) = read::<ServerConnectInfo>(p) else {
                    return;
                };
                if sci.port == 0 {
                    // a zone that could not bind its port asks again: the old port goes to the end
                    // of the free ports
                    let old = self.zone_mut(zs).map_or(0, |z| z.client_port);
                    if old != 0 {
                        eq_log::info!("[zone] Zone gave back port [{old}]");
                        self.ports_free.push_back(old);
                    }
                    let port = self.available_zone_port();
                    if let Some(z) = self.zone_mut(zs) {
                        z.client_port = port;
                    }
                    let mut r: ServerConnectInfo = zeroed();
                    r.port = port;
                    self.zone_send(zs, ops::SetConnectInfo, &to_vec(&r));
                    eq_log::info!(
                        "[zone] Auto zone port configuration. Telling zone to use port [{port}]"
                    );
                } else {
                    if let Some(z) = self.zone_mut(zs) {
                        z.client_port = sci.port;
                    }
                    eq_log::info!("[zone] Zone specified port [{}]", { sci.port });
                }
                let Some(z) = self.zone_mut(zs) else { return };
                if sci.address[0] != 0 {
                    z.client_address = cpy(&cstr(&sci.address), 250);
                    eq_log::info!(
                        "[zone] Zone specified address [{}]",
                        lossy(&z.client_address)
                    );
                }
                if sci.local_address[0] != 0 {
                    z.client_local_address = cpy(&cstr(&sci.local_address), 250);
                    eq_log::info!(
                        "[zone] Zone specified local address [{}]",
                        lossy(&z.client_local_address)
                    );
                }
                if sci.process_id != 0 {
                    z.os_pid = sci.process_id;
                }
            }
            ops::SetLaunchName => {
                if n != sz!(LaunchName_Struct) {
                    return;
                }
                let Some(l) = read::<LaunchName_Struct>(p) else {
                    return;
                };
                if let Some(z) = self.zone_mut(zs) {
                    z.launcher_name = cstr(&l.launcher_name);
                    z.launched_name = cstr(&l.zone_name);
                    eq_log::info!(
                        "[zone] Zone started with name [{}] by launcher [{}]",
                        lossy(&z.launched_name),
                        lossy(&z.launcher_name)
                    );
                }
            }
            ops::ShutdownAll => {
                if n == 0 {
                    self.zones_send_all(op, p);
                    self.run = false;
                } else {
                    let w: WorldShutDown_Struct = read_padded(p);
                    if w.time == 0 && w.interval == 0 && self.shutdown_timer.enabled() {
                        self.shutdown_timer.disable();
                        self.reminder.disable();
                    } else {
                        self.shutdown_timer.set_timer(w.time);
                        self.reminder.set_timer(w.interval.wrapping_sub(1000));
                        self.reminder.set_at_trigger(w.interval);
                        self.shutdown_timer.restart();
                        self.reminder.restart();
                    }
                }
            }
            ops::ZoneShutdown => {
                let s: ServerZoneStateChange_Struct = read_padded(p);
                let admin = cstr(&s.admin_name);
                let target = if s.zone_server_id != 0 {
                    self.zone(s.zone_server_id).map(|z| z.id)
                } else if s.zone_id != 0 {
                    let name = self.zone_name(s.zone_id).map(|n| n.to_vec());
                    name.and_then(|n| self.find_zone_by_name(&n))
                } else if s.instance_id != 0 {
                    self.find_zone_by_instance_id(s.instance_id as u32)
                } else {
                    self.send_emote(
                        &admin,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        "Error: SOP_ZoneShutdown: Zone ID, Instance ID, nor Zone Short Name specified",
                    );
                    None
                };
                match target {
                    Some(t) => self.zone_send(t, op, p),
                    None => self.send_emote(
                        &admin,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        "Error: SOP_ZoneShutdown: zoneserver not found",
                    ),
                }
            }
            ops::ZoneBootup => {
                let s: ServerZoneStateChange_Struct = read_padded(p);
                // ZoneName(zone_id) is nullptr for an unknown zone (UB in the C++ ZoneID(nullptr)
                // path returns 0); an empty name reports "not found" the same way
                let name = self
                    .zone_name(s.zone_id)
                    .map(|n| n.to_vec())
                    .unwrap_or_default();
                self.sop_zone_bootup(
                    &cstr(&s.admin_name),
                    s.zone_server_id,
                    &name,
                    s.is_static != 0,
                );
            }
            ops::ZoneStatus => {
                if n >= 1 {
                    let z: ServerZoneStatus_Struct = read_padded(p);
                    self.send_zone_status(&cstr(&z.name), z.admin, zs);
                }
            }
            ops::AcceptWorldEntrance => {
                if n == sz!(WorldToZone_Struct) {
                    let w: WorldToZone_Struct = read_padded(p);
                    if let Some(c) = self.find_client_by_account_id(w.account_id) {
                        self.client_clearance(c, w.response);
                    }
                }
                // falls through into ZoneToZoneRequest in the C++ (no break), whose size check
                // then fails for this packet: nothing more happens
            }
            ops::ZoneToZoneRequest => self.zone_to_zone(zs, p),
            ops::ClientList => {
                if n != sz!(ServerClientList_Struct) {
                    eq_log::info!(
                        "[zone] Wrong size on ServerOP_ClientList. Got: [{n}], Expected: [{}]",
                        sz!(ServerClientList_Struct)
                    );
                    return;
                }
                if let Some(scl) = read::<ServerClientList_Struct>(p) {
                    self.cl_client_update(zs, &scl);
                }
            }
            ops::ClientListKA => {
                let count = p
                    .get(..4)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
                if n < 4 || n != 4 + 4 * count {
                    eq_log::info!("[zone] Wrong size on ServerOP_ClientListKA. Got: [{n}]");
                    return;
                }
                let wids: Vec<u32> = p[4..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect();
                self.cle_keepalive(&wids);
            }
            ops::Who => self.who_all_from_zone(zs, p).await,
            ops::RequestOnlineGuildMembers => {
                let s: ServerRequestOnlineGuildMembers_Struct = read_padded(p);
                self.send_online_guild_members(s.FromID, s.GuildID);
            }
            ops::ClientVersionSummary => {
                let s: ServerRequestClientVersionSummary_Struct = read_padded(p);
                self.send_client_version_summary(&cstr(&s.Name));
            }
            ops::FriendsWho => self.friends_who(zs, p).await,
            ops::LFGMatches => self.lfg_matches(p),
            ops::LFPMatches => self.lfp_matches(p),
            ops::LFPUpdate => self.lfp_update(p),
            ops::DeleteGuild
            | ops::GuildCharRefresh
            | ops::GuildMemberUpdate
            | ops::GuildPermissionUpdate
            | ops::GuildRankNameChange
            | ops::GuildRankUpdate
            | ops::RefreshGuild
            | ops::GuildMemberLevelUpdate
            | ops::GuildMemberPublicNote
            | ops::GuildChannel
            | ops::GuildURL
            | ops::GuildMemberRemove
            | ops::GuildMemberAdd
            | ops::GuildSendGuildList
            | ops::GuildMembersList => self.guild_zone_packet(op, p).await,
            ops::FlagUpdate => {
                if n >= 6 {
                    let acct = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    let admin = i16::from_le_bytes([p[4], p[5]]);
                    if let Some(c) = self.find_cle_by_account_id(acct)
                        && let Some(c) = self.cle_mut(c)
                    {
                        c.admin = admin as u16 as i16;
                    }
                }
                self.zones_send_all(op, p);
            }
            ops::GMGoto => self.gm_goto(zs, p),
            ops::Lock => {
                if n != sz!(ServerLock_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_Lock. Got: [{n}]");
                    return;
                }
                let l: ServerLock_Struct = read_padded(p);
                self.cfg.locked = l.is_locked != 0;
                let what = if l.is_locked != 0 {
                    "locked"
                } else {
                    "unlocked"
                };
                if self.ls_connected_any() {
                    self.ls_send_status_all();
                    self.zone_send_emote(
                        zs,
                        &cstr(&l.character_name),
                        0,
                        status::PLAYER,
                        chat::YELLOW,
                        &format!("World {what}."),
                    );
                } else {
                    self.zone_send_emote(
                        zs,
                        &cstr(&l.character_name),
                        0,
                        status::PLAYER,
                        chat::YELLOW,
                        &format!("World {what}, but login server not connected."),
                    );
                }
            }
            ops::Motd => {
                if n != sz!(ServerMotd_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_Motd. Got: [{n}]");
                    return;
                }
                // SetRule("MOTD", ...) names no rule, so it changes and saves nothing (kept C++ bug)
                let m: ServerMotd_Struct = read_padded(p);
                self.rules.set("MOTD", &lossy(&cstr(&m.motd)), true);
                self.zones_send_all(op, p);
            }
            ops::Uptime => {
                if n != sz!(ServerUptime_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_Uptime. Got: [{n}]");
                    return;
                }
                let u: ServerUptime_Struct = read_padded(p);
                if u.zoneserverid == 0 {
                    let t = ms_to_time(now_ms());
                    self.zone_send_emote(
                        zs,
                        &cstr(&u.adminname),
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        &format!("Worldserver Uptime | {t}"),
                    );
                } else if self.zone(u.zoneserverid).is_some() {
                    self.zone_send(u.zoneserverid, op, p);
                }
            }
            ops::GetWorldTime => {
                eq_log::info!("[zone] Broadcasting a world time update");
                self.zone_send(zs, ops::SyncWorldTime, &to_vec(&self.worldclock.packet()));
            }
            ops::SetWorldTime => {
                if n < sz!(eqTimeOfDay) {
                    return;
                }
                let t: eqTimeOfDay = read_padded(p);
                self.worldclock.set(t.start_eqtime, t.start_realtime);
                let e = t.start_eqtime;
                eq_log::info!(
                    "[zone] New time = [{}]-[{}]-[{}] [{}]:[{}] ([{}])",
                    { e.year },
                    e.month,
                    e.day,
                    e.hour,
                    e.minute,
                    { t.start_realtime }
                );
                self.db
                    .save_time(e.minute, e.hour, e.day, e.month, e.year as u16)
                    .await;
                self.zones_send_time_sync();
            }
            ops::IPLookup => {
                if n < sz!(ServerGenericWorldQuery_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_IPLookup. Got: [{n}]");
                    return;
                }
                let q: ServerGenericWorldQuery_Struct = read_padded(p);
                let query = if n == sz!(ServerGenericWorldQuery_Struct) {
                    None
                } else {
                    Some(cstr_at(&p[sz!(ServerGenericWorldQuery_Struct)..]).to_vec())
                };
                self.send_cle_list(q.admin, &cstr(&q.from), zs, query.as_deref());
            }
            ops::LockZone => {
                if n < sz!(ServerLockZone_Struct) {
                    eq_log::info!("[zone] Wrong size on ServerOP_LockZone. Got: [{n}]");
                    return;
                }
                let l: ServerLockZone_Struct = read_padded(p);
                let admin = cstr(&l.adminname);
                match l.op {
                    0 => self.list_locked_zones(&admin, zs),
                    1 | 2 => {
                        let lock = l.op == 1;
                        let zid = l.zoneID;
                        let (long, short) = (
                            lossy(&self.zone_long_name_or_unknown(zid as u32)),
                            lossy(&self.zone_name_or_unknown(zid as u32)),
                        );
                        if self.set_locked_zone(zid, lock) {
                            self.send_emote(
                                b"",
                                0,
                                status::QUEST_TROUPE,
                                chat::WHITE,
                                &format!(
                                    "Zone {} | Name: {} ({}) ID: {}",
                                    if lock { "Locked" } else { "Unlocked" },
                                    long,
                                    short,
                                    zid
                                ),
                            );
                        } else {
                            let m = format!(
                                "Zone Failed to {} | Name: {} ({}) ID: {}",
                                if lock { "Lock" } else { "Unlock" },
                                long,
                                short,
                                zid
                            );
                            self.zone_send(
                                zs,
                                ops::EmoteMessage,
                                &emote_packet(&admin, 0, status::PLAYER, chat::WHITE, m.as_bytes()),
                            );
                        }
                    }
                    _ => {}
                }
            }
            ops::Revoke => {
                let r: RevokeStruct = read_padded(p);
                if let Some(c) = self.find_character(&cstr(&r.name))
                    && let Some(s) = self.cle(c).and_then(|c| c.server)
                {
                    self.zone_send(s, op, p);
                }
            }
            ops::SpawnPlayerCorpse => {
                let s: SpawnPlayerCorpse_Struct = read_padded(p);
                if let Some(z) = self.find_zone_by_zone_id(s.zone_id) {
                    self.zone_send(z, op, p);
                }
            }
            ops::Consent_Response => {
                let s: ServerOP_Consent_Struct = read_padded(p);
                let owner = if s.instance_id != 0 {
                    self.find_zone_by_instance_id(s.instance_id as u32)
                } else {
                    self.find_zone_by_zone_id(s.zone_id)
                };
                match owner {
                    Some(o) => self.zone_send(o, op, p),
                    None => eq_log::error!(
                        "[zone] Unable to locate zone record for zone id [{}] or instance id [{}] in zoneserver list for ServerOP_Consent_Response operation",
                        { s.zone_id },
                        { s.instance_id }
                    ),
                }
                // EQ::consent::Normal == 0
                if s.consent_type == 0
                    && let Some(c) = self.find_character(&cstr(&s.grantname))
                    && let Some(c) = self.cle(c)
                {
                    let granted = if c.instance != 0 {
                        self.find_zone_by_instance_id(c.instance as u32)
                    } else {
                        self.find_zone_by_zone_id(c.zone)
                    };
                    if let Some(g) = granted
                        && Some(g) != owner
                    {
                        self.zone_send(g, op, p);
                    }
                }
            }
            ops::InstanceUpdateTime => {
                let s: ServerInstanceUpdateTime_Struct = read_padded(p);
                if let Some(z) = self.find_zone_by_instance_id(s.instance_id as u32) {
                    self.zone_send(z, op, p);
                }
            }
            ops::QGlobalUpdate => {
                if n == sz!(zsz::ServerQGlobalUpdate_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::QGlobalDelete => {
                if n == sz!(zsz::ServerQGlobalDelete_Struct) {
                    self.zones_send_all(op, p);
                }
            }
            ops::AdventureRequest
            | ops::AdventureRequestCreate
            | ops::AdventureDataRequest
            | ops::AdventureFinish
            | ops::AdventureClickDoor
            | ops::AdventureLeave
            | ops::AdventureCountUpdate
            | ops::AdventureAssaCountUpdate
            | ops::AdventureZoneData
            | ops::AdventureLeaderboard => self.adventure_message(op, p).await,
            ops::LSAccountUpdate => self.ls_send_account_update(p),
            ops::DiscordWebhookMessage | ops::UCSMailMessage => self.ucs_send(op, p),
            ops::UCSServerStatusRequest => {
                // UCSServerStatus_Struct: available (u8), then port (u16) in the union
                if n < 3 {
                    return;
                }
                let port = u16::from_le_bytes([p[1], p[2]]);
                if let Some(z) = self.find_zone_by_port(port) {
                    let mut r = vec![0u8; 5];
                    r[0] = self.ucs_available as u8;
                    r[1..5].copy_from_slice(&now_ms().to_le_bytes());
                    self.zone_send(z, ops::UCSServerStatusReply, &r);
                }
            }
            ops::QueryServGeneric => self.qs_send(op, p),
            ops::CZDialogueWindow
            | ops::CZLDoNUpdate
            | ops::CZMarquee
            | ops::CZMessage
            | ops::CZMove
            | ops::CZSetEntityVariable
            | ops::CZSignal
            | ops::CZSpell
            | ops::CZTaskUpdate
            | ops::CameraShake
            | ops::Consent
            | ops::DepopAllPlayersCorpses
            | ops::DepopPlayerCorpse
            | ops::ItemStatus
            | ops::KickPlayer
            | ops::KillPlayer
            | ops::OOCMute
            | ops::OOZGroupMessage
            | ops::Petition
            | ops::RaidGroupSay
            | ops::RaidSay
            | ops::RefreshCensorship
            | ops::RezzPlayerAccept
            | ops::SpawnStatusChange
            | ops::TraderMessaging
            | ops::UpdateSpawn
            | ops::WWDialogueWindow
            | ops::WWLDoNUpdate
            | ops::WWMarquee
            | ops::WWMessage
            | ops::WWMove
            | ops::WWSetEntityVariable
            | ops::WWSignal
            | ops::WWSpell
            | ops::WWTaskUpdate
            | ops::ZonePlayer => self.zones_send_all(op, p),
            ops::ServerReloadRequest => {
                let r: Request = read_padded(p);
                self.send_server_reload(r.r#type, Some(p)).await;
            }
            ops::IsOwnerOnline => {
                if n != sz!(ServerIsOwnerOnline_Struct) {
                    return;
                }
                let Some(mut o) = read::<ServerIsOwnerOnline_Struct>(p) else {
                    return;
                };
                o.online = self.find_cle_by_account_id(o.account_id).is_some() as u8;
                if let Some(z) = self.find_zone_by_zone_id(o.zone_id as u32) {
                    self.zone_send(z, op, &to_vec(&o));
                }
            }
            ops::ChangeSharedMem => {
                // world reloads its item cache (shared memory) here; this port reads items from
                // the database when it needs them, so there is nothing to reload
                eq_log::info!("[zone] Loading items");
                self.zones_send_all(op, p);
            }
            ops::RequestTellQueue => {
                let r: ServerRequestTellQueue_Struct = read_padded(p);
                if let Some(c) = self.find_character(&cstr(&r.name))
                    && self.cle(c).is_some_and(|c| !c.tell_queue.is_empty())
                {
                    self.cle_process_tell_queue(c);
                }
            }
            ops::CZClientMessageString => {
                let b: CZClientMessageString_Struct = read_padded(p);
                self.cl_send_packet(&cstr(&b.client_name), op, p);
            }
            ops::SharedTaskRequest
            | ops::SharedTaskAddPlayer
            | ops::SharedTaskQuit
            | ops::SharedTaskUpdate
            | ops::SharedTaskRequestMemberlist
            | ops::SharedTaskRemovePlayer
            | ops::SharedTaskInviteAcceptedPlayer
            | ops::SharedTaskMakeLeader
            | ops::SharedTaskCreateDynamicZone
            | ops::SharedTaskPurgeAllCommand
            | ops::SharedTaskPlayerList
            | ops::SharedTaskLock
            | ops::SharedTaskEndByDz
            | ops::SharedTaskEnd
            | ops::SharedTaskKickPlayers => self.shared_task_zone_message(op, p).await,
            ops::DzCreated
            | ops::DzAddPlayer
            | ops::DzSaveInvite
            | ops::DzRequestInvite
            | ops::DzMakeLeader
            | ops::DzAddRemoveMember
            | ops::DzSwapMembers
            | ops::DzRemoveAllMembers
            | ops::DzGetMemberStatuses
            | ops::DzGetBulkMemberStatuses
            | ops::DzSetSecondsRemaining
            | ops::DzSetCompass
            | ops::DzSetSafeReturn
            | ops::DzSetZoneIn
            | ops::DzSetSwitchID
            | ops::DzMovePC
            | ops::DzLock
            | ops::DzReplayOnJoin
            | ops::DzLockout
            | ops::DzLockoutDuration
            | ops::DzCharacterLockout
            | ops::DzUpdateMemberStatus => self.dz_zone_message(op, p).await,
            ops::GuildTributeUpdate
            | ops::GuildTributeActivate
            | ops::GuildTributeOptInToggle
            | ops::RequestGuildActiveTributes
            | ops::RequestGuildFavorAndTimer
            | ops::GuildTributeUpdateDonations => self.guild_tribute_packet(op, p).await,
            ops::ParcelDelivery => {
                let s: Parcel_Struct = read_padded(p);
                if cstr(&s.send_to).is_empty() {
                    eq_log::error!(
                        "[zone] ServerOP_ParcelDelivery pack received with invalid character name of []"
                    );
                    return;
                }
                self.zones_send_booted(op, p);
            }
            ops::BazaarPurchase => {
                let s: BazaarPurchaseMessaging_Struct = read_padded(p);
                let trader = { s.trader_buy_struct.trader_id };
                let (marker, buyer) = ({ s.trader_buy_struct.already_sold }, { s.buyer_id });
                if marker != 0 {
                    // the trader's zone answered: it goes to the buyer's zone
                    self.bazaar_answer_buyer(buyer, marker, p);
                    return;
                }
                if trader == 0 {
                    return;
                }
                let served = self
                    .find_cle_by_character_id(trader)
                    .and_then(|c| self.cle(c))
                    .is_some_and(|c| {
                        self.zones_send_to_zone_instance(c.zone, c.instance as u32, op, p)
                    });
                if !served {
                    // nobody can take the item: the buyer's zone gives the coin back
                    let mut m = p.to_vec();
                    if m.len() >= 276 {
                        m[272..276].copy_from_slice(&2u32.to_le_bytes());
                    }
                    self.bazaar_answer_buyer(buyer, 2, &m);
                }
            }
            ops::BuyerMessaging => {
                let s: BuyerMessaging_Struct = read_padded(p);
                // BarterBuyerActions (eq_packet_structs.h)
                let action = s.action;
                match action {
                    BARTER_ADD | BARTER_REMOVE => {
                        if { s.buyer_id } == 0 {
                            return;
                        }
                        self.zones_send_booted(op, p);
                    }
                    BARTER_SELL | BARTER_QUERY => {
                        if let Some(c) = self.find_character(&cstr(&s.buyer_name))
                            && let Some(c) = self.cle(c)
                        {
                            self.zones_send_to_zone_instance(c.zone, c.instance as u32, op, p);
                        }
                    }
                    BARTER_FAILED | BARTER_COMPLETE => {
                        // the answer goes to the zone that asked (its zone and instance ride in the packet), not
                        // to wherever the seller is by now: the seller's items are held by the zone he sold from
                        let (zone, instance) = (s.zone_id, s.sub_action);
                        let routed =
                            zone != 0 && self.zones_send_to_zone_instance(zone, instance, op, p);
                        if !routed
                            && let Some(c) = self.find_character(&cstr(&s.seller_name))
                            && let Some(c) = self.cle(c)
                        {
                            self.zones_send_to_zone_instance(c.zone, c.instance as u32, op, p);
                        }
                    }
                    _ => {}
                }
                // (the C++ BuyerMessaging case has no break after its inner switch: it falls into
                // default and logs every routed message as an unknown opcode; that line is left out)
            }
            _ => eq_log::info!("[zone] Unknown ServerOPcode from zone {op:#06x}, size [{n}]"),
        }
    }

    /// ServerOP_ChannelMessage: UCS relay, tells (with the tell queue), and channel broadcast.
    fn channel_message(&mut self, zs: u32, p: &[u8]) {
        const HDR: usize = size::<ServerChannelMessage_Struct>();
        if p.len() < HDR {
            return;
        }
        let Some(mut scm) = read::<ServerChannelMessage_Struct>(p) else {
            return;
        };
        let msg = cstr_at(&p[HDR..]).to_vec();
        let from = cstr(&scm.from);
        let echo = |w: &World, scm: &mut ServerChannelMessage_Struct, queued: u8| {
            let Some(sender) = w.find_character(&from) else {
                return;
            };
            let Some(s) = w.cle(sender).and_then(|c| c.server) else {
                return;
            };
            scm.noreply = 1;
            scm.queued = queued;
            scm.chan_num = CHAN_TELL_ECHO;
            scm.deliverto = scm.from;
            let mut b = to_vec(scm);
            b.extend_from_slice(&p[HDR..]);
            w.zone_send(s, ops::ChannelMessage, &b);
        };
        if scm.chan_num == CHAN_UCS_RELAY {
            self.ucs_send_message(&from, &msg);
            return;
        }
        if scm.chan_num == CHAN_TELL || scm.chan_num == CHAN_TELL_ECHO {
            let deliverto = cstr(&scm.deliverto);
            if deliverto.first() == Some(&b'*') {
                // a tell to a console user (ConsoleServer::FindByAccountName, the first of that name): shown
                // there when it accepts messages, and the sender gets the tell back as its echo (deliverto =
                // from, noreply); no such user, or one that refuses messages, tells the sender it is offline
                let to = lossy(&deliverto[1..]).to_string();
                let con = self
                    .console
                    .iter()
                    .filter(|(_, c)| c.session.user == to)
                    .map(|(i, _)| *i)
                    .min();
                let accepted = con.is_some_and(|id| {
                    self.console
                        .get(&id)
                        .is_some_and(|c| c.session.accept_messages)
                });
                if let (Some(id), true) = (con, accepted) {
                    let m = lossy(&msg).to_string();
                    if let Some(c) = self.console.get_mut(&id) {
                        c.session.queue_message(&format!(
                            "[{}] tells {}, '{m}'",
                            lossy(&from),
                            lossy(&cstr(&scm.to))
                        ));
                    }
                    self.console_flush(id);
                    let mut back = scm;
                    back.deliverto = back.from;
                    back.noreply = 1;
                    let mut b = to_vec(&back);
                    b.extend_from_slice(&p[HDR..]);
                    self.cl_send_packet(&from, ops::ChannelMessage, &b);
                } else if con.is_none() || scm.noreply == 0 {
                    // (`!con || (!SendChannelMessage && !noreply)`: no such user ignores noreply)
                    self.send_emote(
                        &from,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        &format!("{} is not online at this time.", lossy(&cstr(&scm.to))),
                    );
                }
                return;
            }
            let cle = self.find_character(&deliverto).and_then(|c| self.cle(c));
            let Some(c) = cle else {
                if scm.noreply == 0 {
                    echo(self, &mut scm, 3);
                }
                return;
            };
            let (online, tells_off, admin, server, id) =
                (c.online, c.tells_off, c.admin, c.server, c.id);
            if online < Status::Zoning
                || (tells_off != 0
                    && ((scm.fromadmin as i16) < admin
                        || (scm.fromadmin as i16) < status::QUEST_TROUPE))
            {
                if scm.noreply == 0 {
                    echo(self, &mut scm, 3);
                }
            } else if online == Status::Zoning {
                if scm.noreply == 0 {
                    let full = self
                        .cle(id)
                        .is_some_and(|c| c.tell_queue_full(self.rules.i("World:TellQueueSize")));
                    if full {
                        echo(self, &mut scm, 2);
                    } else {
                        let mut q = scm;
                        q.noreply = 1;
                        self.cle_push_tell(id, &q, &msg);
                        echo(self, &mut scm, 1);
                    }
                }
            } else if server.is_none() {
                if scm.noreply == 0 {
                    let to = lossy(&cstr(&scm.to));
                    self.send_emote(
                        &from,
                        0,
                        status::PLAYER,
                        chat::WHITE,
                        &format!("You told {to}, '{to} is not contactable at this time'"),
                    );
                }
            } else if let Some(s) = server {
                self.zone_send(s, ops::ChannelMessage, p);
            }
            let _ = zs;
            return;
        }
        // Guild/Auction/OOC/Broadcast/GMSay also go to every telnet console that accepts messages
        {
            let (f, m) = (lossy(&from).to_string(), lossy(&msg).to_string());
            self.console_channel_message(scm.chan_num, &f, "", scm.guilddbid, &m);
        }
        if scm.guilddbid > 0 {
            self.zones_send_with_guild(scm.guilddbid, ops::ChannelMessage, p);
        } else if scm.chan_num == CHAN_GMSAY {
            self.zones_send_with_gms(ops::ChannelMessage, p);
        } else {
            self.zones_send_all(ops::ChannelMessage, p);
        }
    }

    /// ServerOP_ZoneToZoneRequest: egress zone asks; world finds/boots the ingress zone and
    /// tells both; the ingress zone's answer is passed back to the egress zone.
    fn zone_to_zone(&mut self, zs: u32, p: &[u8]) {
        if p.len() != size::<ZoneToZone_Struct>() {
            return;
        }
        let Some(mut ztz) = read::<ZoneToZone_Struct>(p) else {
            return;
        };
        let client = if self.cfg.update_stats {
            self.find_character(&cstr(&ztz.name))
        } else {
            None
        };
        let Some(me) = self.zone(zs) else { return };
        if me.zone_id == ztz.current_zone_id && me.instance_id == ztz.current_instance_id {
            if ztz.admin < status::QUEST_TROUPE
                && ztz.ignorerestrictions < 2
                && self.is_zone_locked(ztz.requested_zone_id as u16)
            {
                ztz.response = 0;
                self.zone_send(zs, ops::ZoneToZoneRequest, &to_vec(&ztz));
                return;
            }
            let mut ingress = if ztz.requested_instance_id != 0 {
                self.find_zone_by_instance_id(ztz.requested_instance_id)
            } else {
                self.find_zone_by_zone_id(ztz.requested_zone_id)
            };
            if ingress.is_some() {
                ztz.response = 1;
            } else {
                let id =
                    self.zones_trigger_bootup(ztz.requested_zone_id, ztz.requested_instance_id);
                if id != 0 {
                    eq_log::info!(
                        "[zone] ZoneToZone successfully booted a zone for character [{}] zone [{}] ({}) instance [{}] ({})",
                        lossy(&cstr(&ztz.name)),
                        lossy(&self.zone_name_or_unknown(ztz.requested_zone_id)),
                        { ztz.requested_zone_id },
                        { ztz.requested_instance_id },
                        id
                    );
                    ztz.response = 1;
                    ingress = self.zone(id).map(|z| z.id);
                } else {
                    eq_log::error!(
                        "[zone] failed to boot a zone for [{}]",
                        lossy(&cstr(&ztz.name))
                    );
                    ztz.response = 0;
                }
            }
            if ztz.response != 0
                && let Some(c) = client
            {
                self.cle_ls_zone_change(c, &ztz);
            }
            let b = to_vec(&ztz);
            self.zone_send(zs, ops::ZoneToZoneRequest, &b);
            if let Some(i) = ingress {
                self.zone_send(i, ops::ZoneToZoneRequest, &b);
            }
        } else {
            let egress = if ztz.current_instance_id != 0 {
                self.find_zone_by_instance_id(ztz.current_instance_id)
            } else {
                self.find_zone_by_zone_id(ztz.current_zone_id)
            };
            if let Some(e) = egress {
                self.zone_send(e, ops::ZoneToZoneRequest, p);
            }
        }
    }

    fn gm_goto(&mut self, zs: u32, p: &[u8]) {
        if p.len() != size::<ServerGMGoto_Struct>() {
            eq_log::info!("[zone] Wrong size on ServerOP_GMGoto. Got: [{}]", p.len());
            return;
        }
        let Some(g) = read::<ServerGMGoto_Struct>(p) else {
            return;
        };
        let (me, target) = (cstr(&g.myname), cstr(&g.gotoname));
        let t = lossy(&target);
        let err = |w: &World, m: String| {
            w.zone_send_emote(zs, &me, 0, status::PLAYER, chat::RED, &m);
        };
        match self.find_character(&target).and_then(|c| self.cle(c)) {
            Some(c) => match c.server {
                None => err(self, format!("Error: Cannot identify {t}'s zoneserver.")),
                Some(_) if c.anon == 1 && c.admin > g.admin => {
                    err(self, format!("Error: {t} not found."))
                }
                Some(s) => self.zone_send(s, ops::GMGoto, p),
            },
            None => err(self, format!("Error: {t} not found")),
        }
    }
}
