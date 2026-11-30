//! zone/client_packet.cpp: Client::HandlePacket, the connecting handlers in the order the RoF2
//! client walks them (OP_ZoneEntry, ReqNewZone, ReqClientSpawn, WorldObjectsSent, ClientReady),
//! CompleteConnect, and the connected handlers this port has.

use eq_rof2::EmuOp;
use eq_rof2::ops::*;

use crate::client::*;
use crate::pod::{self, strcpy, strn0cpy};
use crate::servertalk::OP_REQUEST_TELL_QUEUE;
use crate::structs::emu::*;
use crate::worldserver::chat;
use crate::zone::{WEATHER_RAINING, WEATHER_SNOWING};
use crate::zonedb::SPELL_GEM_COUNT;
use crate::{Server, log, unix_now};

/// Size check as the C++ does (`app->size != sizeof(T)`), then the struct.
fn exact<T: pod::Pod>(d: &[u8]) -> Option<T> {
    (d.len() == size_of::<T>()).then(|| pod::read(d)).flatten()
}

impl Server {
    pub fn cl(&mut self, id: u16) -> Option<&mut Client> {
        self.entity.clients.get_mut(&id)
    }

    /// Client::HandlePacket. False = the client must go (the connecting code kicked it).
    pub async fn handle_packet(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        if op == OP_AckPacket {
            return true;
        }
        let Some(state) = self.cl(id).map(|c| c.client_state) else {
            return false;
        };
        match state {
            ClientState::Connecting => {
                if !self.handle_connecting(id, op, d).await {
                    log!(
                        Netcode,
                        "Unhandled connecting opcode [{}] ({} bytes)",
                        op.name(),
                        d.len()
                    );
                }
                if self
                    .cl(id)
                    .is_some_and(|c| c.client_state == ClientState::Kicked)
                {
                    return false;
                }
            }
            ClientState::Connected if !self.handle_connected(id, op, d).await => {
                log!(
                    Netcode,
                    "Unhandled opcode [{}] ({} bytes)",
                    op.name(),
                    d.len()
                );
            }
            _ => {}
        }
        true
    }

    /// ConnectingOpcodes. False when the C++ has no handler (or this port has not ported it).
    async fn handle_connecting(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        match op {
            OP_ZoneEntry => self.connect_zone_entry(id, d).await,
            OP_ApproveZone => {
                let Some(mut a) = exact::<ApproveZone_Struct>(d) else {
                    log!(
                        Error,
                        "Invalid size on OP_ApproveZone: Expected [{}], Got [{}]",
                        size_of::<ApproveZone_Struct>(),
                        d.len()
                    );
                    return true;
                };
                a.approve = 1;
                if let Some(c) = self.cl(id) {
                    c.queue(OP_ApproveZone, pod::to_vec(&a));
                }
            }
            OP_ClientError => {
                let Some(e) = exact::<ClientError_Struct>(d) else {
                    log!(
                        Error,
                        "Invalid size on OP_ClientError: Expected [{}], Got [{}]",
                        size_of::<ClientError_Struct>(),
                        d.len()
                    );
                    return true;
                };
                let name = String::from_utf8_lossy(&pod::cstr(&e.character_name)).to_string();
                let msg = eq_db_repos::latin1_decode(&pod::cstr(&e.message));
                log!(Error, "Client error: [{name}]");
                log!(Error, "Error message: [{msg}]");
                if let Some(c) = self.cl(id) {
                    c.message(chat::RED, &msg);
                }
            }
            OP_ClientReady | OP_ClientUpdate => self.connect_client_ready(id).await,
            OP_ReqClientSpawn => self.connect_req_client_spawn(id),
            OP_ReqNewZone => self.connect_req_new_zone(id),
            OP_SendAATable => self.send_aa_table(id),
            OP_UpdateAA => self.send_aa_points(id),
            OP_SendAAStats => {
                // SendAlternateAdvancementTimers (persistent AA timers are not ported), then the empty OP_SendAAStats
                if let Some(c) = self.cl(id) {
                    c.queue(OP_SendAAStats, vec![]);
                }
            }
            OP_SendExpZonein => {
                if let Some(c) = self.cl(id) {
                    c.queue(OP_SendExpZonein, vec![]);
                }
                // SoF and later get the zone-in packets after OP_WorldObjectsSent
            }
            OP_SetServerFilter => {
                if exact::<SetServerFilter_Struct>(d).is_none() {
                    log!(Error, "Received invalid sized OP_SetServerFilter");
                }
                // shortcut: filters are not applied (FilteredMessage is not ported)
            }
            OP_SpawnAppearance | OP_WearChange => {}
            OP_WorldObjectsSent => {
                if let Some(c) = self.cl(id) {
                    c.queue(OP_WorldObjectsSent, vec![]);
                }
                self.send_zone_in_packets(id);
            }
            OP_ZoneComplete => {
                if let Some(c) = self.cl(id) {
                    c.queue(OP_0x0347, vec![]);
                }
            }
            // AA table/points, tributes, TGB, blocked buffs, XTarget, guild list: not ported
            _ => return false,
        }
        true
    }

    /// ConnectedOpcodes (the ones this port has).
    async fn handle_connected(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        let hooks = self.hooks.clone();
        if hooks.client_packet(self, id, op, d).await {
            return true;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return true;
        };
        if c.combat.dead && matches!(op, OP_ClientUpdate) {
            // The pending bind transfer owns the position until the client zones.
            return true;
        }
        match op {
            OP_AAAction => self.handle_aa_action(id, d).await,
            OP_ResetAA => self.handle_reset_aa(id).await,
            OP_CastSpell => self.handle_cast_spell(id, d).await,
            OP_PetCommands => self.handle_pet_commands(id, d).await,
            OP_AutoAttack => self.handle_auto_attack(id, d),
            OP_TargetMouse | OP_TargetCommand => self.handle_melee_target(id, op, d),
            OP_SpawnAppearance => self.handle_melee_appearance(id, d),
            OP_ClientUpdate => self.handle_client_update(id, d),
            OP_Camp => self.handle_camp(id).await,
            OP_Logout => {
                log!(Debug, "[{}] sent a logout packet", self.name_of(id));
                if let Some(c) = self.cl(id) {
                    c.send_logout_packets();
                    c.queue(OP_LogoutReply, vec![]);
                    c.disconnect();
                }
            }
            OP_Save | OP_SaveOnZoneReq => {
                self.client_save(id, 0).await;
            }
            OP_ZoneChange => self.handle_zone_change(id, d).await,
            OP_ChannelMessage => self.handle_channel_message(id, d).await,
            OP_WhoAllRequest => self.handle_who_all_request(id, d),
            OP_ClickDoor => self.handle_click_door(id, d).await,
            OP_ClickObject => self.handle_click_object(id, d).await,
            OP_ClickObjectAction => self.handle_click_object_action(id, d),
            OP_MoveItem => self.handle_move_item(id, d).await,
            OP_DeleteItem => self.handle_delete_item(id, d).await,
            OP_ItemLinkResponse => self.handle_item_link_response(id, d).await,
            OP_LootRequest => self.handle_loot_request(id, d).await,
            OP_LootItem => self.handle_loot_item(id, d).await,
            OP_EndLootRequest => self.handle_end_loot_request(id, d),
            OP_ShopRequest => self.handle_shop_request(id, d).await,
            OP_ShopEnd => self.handle_shop_end(id, d),
            OP_ShopPlayerBuy => self.handle_shop_player_buy(id, d).await,
            OP_ShopPlayerSell => self.handle_shop_player_sell(id, d).await,
            OP_GroupInvite | OP_GroupInvite2 => self.handle_group_invite(id, op, d).await,
            OP_GroupFollow | OP_GroupFollow2 => self.handle_group_follow(id, d).await,
            OP_GroupCancelInvite => self.handle_group_cancel_invite(id, d).await,
            OP_GroupDisband => self.handle_group_disband(id, d).await,
            OP_GroupUpdate => self.handle_group_update(id, d).await,
            OP_GroupAcknowledge | OP_GroupDelete => {}
            OP_TradeRequest => self.handle_trade_request(id, d).await,
            OP_TradeAcceptClick => self.handle_trade_accept_click(id, d).await,
            OP_CancelTrade => self.handle_cancel_trade(id, d).await,
            OP_MoveCoin => self.handle_move_coin(id, d),
            OP_TradeSkillCombine => self.handle_trade_skill_combine(id, d).await,
            OP_RecipeAutoCombine => self.handle_recipe_auto_combine(id, d).await,
            OP_RecipesFavorite => self.handle_recipes_favorite(id, d).await,
            OP_RecipesSearch => self.handle_recipes_search(id, d).await,
            OP_RecipeDetails => self.handle_recipe_details(id, d).await,
            OP_AcceptNewTask => self.handle_accept_new_task(id, d).await,
            OP_CancelTask => self.handle_cancel_task(id, d).await,
            OP_Jump => {}
            _ => return false,
        }
        true
    }

    pub fn name_of(&self, id: u16) -> String {
        self.entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
            .unwrap_or_default()
    }

    /// Handle_Connect_OP_ZoneEntry
    async fn connect_zone_entry(&mut self, id: u16, d: &[u8]) {
        let Some(cze) = exact::<ClientZoneEntry_Struct>(d) else {
            return;
        };
        // strlen(cze->char_name) > 63: an unterminated name is refused
        if !cze.char_name.contains(&0) {
            return;
        }
        let char_name = pod::cstr(&cze.char_name);
        if let Some(c) = self.cl(id) {
            c.conn_state = ConnState::ReceivedZoneEntry;
            c.pp.m_player_profile_version = CLIENT_VERSION_ROF2 as u32;
        }
        // Antighost: an older client with this name is saved and kicked/disconnected
        let ghost = self.entity.by_name(&char_name).filter(|&g| g != id);
        let auth = self.zone.as_mut().and_then(|z| z.get_auth(&char_name));
        let Some(auth) = auth else {
            log!(
                ClientLogin,
                "[{}] failed zone auth check",
                String::from_utf8_lossy(&char_name)
            );
            if let Some(g) = ghost {
                self.client_save(g, 0).await;
                if let Some(c) = self.cl(g) {
                    c.kick("Failed auth check");
                }
            }
            return;
        };
        if let Some(g) = ghost {
            log!(
                Error,
                "Ghosting client: Character:[{}]",
                String::from_utf8_lossy(&char_name)
            );
            self.client_save(g, 0).await;
            if let Some(c) = self.cl(g) {
                c.disconnect();
            }
        }
        let cid = auth.charid;
        {
            let Some(c) = self.cl(id) else { return };
            c.name = char_name.clone();
            c.wid = auth.wid;
            c.account_id = auth.accid;
            c.character_id = cid;
            c.admin = auth.admin;
            c.lskey = auth.lskey.clone();
            c.tellsoff = auth.tellsoff;
        }
        let db = self.db.clone();
        // database.RemoveTempFactions / LoadCharacterFactionValues: factions are not ported
        let a = db.load_account(auth.accid).await;
        if let Some(c) = self.cl(id)
            && a.found
        {
            c.account_name = a.name.clone();
            c.account_name.truncate(29);
            c.loginserver = a.ls_id.clone();
            c.loginserver.truncate(63);
            c.admin = a.status;
            c.lsaccountid = a.lsaccount_id;
            c.gmspeed = a.gmspeed;
            c.revoked = a.revoked;
            c.gm_hide_me = a.hideme;
            c.gminvul = a.invulnerable;
            c.flymode = a.flymode;
            c.tellsoff = a.hideme;
            // TotalKarma = database.GetKarma(AccountID()) (CompleteConnect)
            c.total_karma = a.karma;
        }
        for row in db.zone_entry_row(cid).await {
            let Some(c) = self.cl(id) else { return };
            if let Some((g, rank, opt)) = row.guild {
                c.guild_id = g;
                c.guildrank = rank.map_or(0xFF, |r| r as u8); // GUILD_RANK_NONE
                c.guild_tribute_opt_in = opt.unwrap_or(false);
            }
            c.exp_enabled = row.exp_enabled;
            c.illusion_block = row.illusion_block;
            // kept C++ quirk: LFP/LFG only change when already set (they start false)
            if c.lfp {
                c.lfp = row.lfp != 0;
            }
            if c.lfg {
                c.lfg = row.lfg != 0;
            }
            if let Some(f) = row.first_login {
                c.first_login = f;
            }
            if let Some(i) = row.ingame {
                c.ingame = i;
            }
        }
        db.set_ingame(cid, 1).await;
        let shared_plat = if self.rules.b("Character:SharedBankPlat") {
            Some(db.shared_platinum(auth.accid).await)
        } else {
            None
        };
        let Some(c) = self.cl(id) else { return };
        let mut pp = std::mem::replace(&mut c.pp, Box::new(pod::zeroed()));
        let mut epp = std::mem::replace(&mut c.epp, Box::new(pod::zeroed()));
        if let Some(sp) = shared_plat {
            pp.platinum_shared = sp;
        }
        // ClearOldRecastTimestamps, SetGMInventory(true), GetInventory
        let loaditems = self.load_inventory(id).await;
        let loaded = db
            .load_character_data(&self.rules, cid, &mut pp, &mut epp)
            .await;
        let hooks = self.hooks.clone();
        hooks.character_loaded(self, id, cid, &mut pp).await;
        let (currency_loaded, binds_loaded) =
            db.load_character_tables(cid, &self.spells, &mut pp).await;
        let buffs = crate::buffs::Buffs::load(&db, &self.spells, cid).await;
        let factions = crate::combat_data::character_factions(&db, cid).await;
        let (mk, mk_full) = db.mail_key(cid).await;
        let entitled = db.total_time_played(auth.accid).await;
        let safe = self.safe_point();
        let (zone_id, instance_id, pvpzone) = self
            .zone
            .as_ref()
            .map_or((0, 0, false), |z| (z.zone_id, z.instance_id, z.pvpzone));
        let rules = self.rules.clone();
        let spell_records = self.spells.records;
        let Some(c) = self.cl(id) else { return };
        c.ingame = true;
        (c.data_loaded, c.currency_loaded, c.binds_loaded) =
            (loaded, currency_loaded, binds_loaded);
        if !loaded {
            log!(
                Error,
                "Character [{cid}] not found for [{}]",
                String::from_utf8_lossy(&c.name)
            );
        }
        c.mail_key = mk;
        c.mail_key_full = mk_full;
        // item tint: UseTint 1 or 255 becomes 0xFF
        for t in pp.item_tint.Slot.iter_mut() {
            let mut b = t.Color.to_le_bytes();
            if b[3] == 1 || b[3] == 255 {
                b[3] = 0xFF;
            }
            t.Color = u32::from_le_bytes(b);
        }
        if c.flymode > 0 {
            // SendAppearancePacket(FlyMode): sent to others once spawned; the client knows its own
        }
        c.conn_state = ConnState::PlayerProfileLoaded;
        pp.zone_id = zone_id as u16;
        pp.zoneInstance = instance_id as u16;
        c.total_seconds_played = pp.timePlayedMin.wrapping_mul(60);
        if !rules.b("Character:MaintainIntoxicationAcrossZones") {
            pp.intoxication = 0;
        }
        c.name = pod::cstr(&pp.name);
        c.lastname = pod::cstr(&pp.last_name);
        // weird coordinates: the zone's safe point
        let (x, y, z) = (pp.x, pp.y, pp.z);
        if (x == -1.0 && y == -1.0 && z == -1.0) || (x == -2.0 && y == -2.0 && z == -2.0) {
            pp.x = safe[0];
            pp.y = safe[1];
            pp.z = safe[2];
            pp.heading = safe[3];
        }
        c.class_ = pp.class_ as u8;
        c.level = pp.level as u8;
        c.position = [pp.x, pp.y, pp.z, pp.heading];
        c.rewind = [pp.x, pp.y, pp.z];
        c.race = pp.race as u16;
        c.gender = pp.gender as u8;
        c.deity = pp.deity;
        // Client::InitInnates (after the class and race are known)
        let mut innates = [0u32; 25];
        crate::innates::init_innates(&mut innates, c.race, c.class_);
        pp.InnateSkills = innates;
        if !c.is_in_a_guild() {
            pp.guild_id = crate::client::GUILD_NONE;
        } else {
            pp.guild_id = c.guild_id;
        }
        pp.guildbanker = 0;
        c.size = race_size(c.race);
        // invalid LDoN points are cleared
        macro_rules! clamp_ldon {
            ($($f:ident),*) => { $( if pp.$f < 0 || pp.$f > 2_000_000_000 { pp.$f = 0; } )* };
        }
        clamp_ldon!(
            ldon_points_guk,
            ldon_points_mir,
            ldon_points_mmc,
            ldon_points_ruj,
            ldon_points_tak,
            ldon_points_available
        );
        // ReloadExpansionProfileSetting: the client's own mask (RoF2: 0x7FFFF) unless the rule is off
        pp.expansions = if rules.b("World:UseClientBasedExpansionSettings") {
            0x7_FFFF
        } else {
            rules.i("World:ExpansionSettings") as u32
        };
        // LoadAlternateAdvancement
        let admin = self.cl(id).map_or(0, |c| c.admin);
        let (aa_state, _) = self.load_alternate_advancement(id, &mut pp, admin).await;
        // bot settings, key ring and group are not ported.
        if spell_records > 0 {
            let mut gems = pp.mem_spells;
            for g in gems.iter_mut().take(SPELL_GEM_COUNT) {
                if *g >= spell_records {
                    *g = u32::MAX; // UnmemSpell(z, false)
                }
            }
            pp.mem_spells = gems;
        }
        buffs.fill_profile(&mut pp);
        // no group: clear the group members in the PP
        for m in pp.groupMembers.iter_mut() {
            *m = [0; 64];
        }
        pp.air_remaining = 60;
        if pvpzone {
            pp.pvp = 1;
        }
        pp.timeentitledonaccount = entitled / 1440;
        let rest = rules.i("Character:RestRegenTimeToActivate");
        let rest_raid = rules.i("Character:RestRegenRaidTimeToActivate");
        if pp.RestTimer as i64 > rest as i64 && pp.RestTimer as i64 > rest_raid as i64 {
            pp.RestTimer = 0;
        }
        pp.entityid = id as u32;
        let mut extra_aa = Vec::new();
        let hooks = self.hooks.clone();
        hooks
            .before_profile_send(self, id, &mut pp, &mut extra_aa)
            .await;
        let Some(c) = self.cl(id) else { return };
        c.buffs = buffs;
        c.aa = aa_state;
        c.combat.hp = None;
        c.pp = pp;
        c.epp = epp;
        c.combat.factions = factions;
        c.extra_aa = extra_aa;

        // CalcBonuses, the logged-off replenishment, then SetHP/SetMana/SetEndurance (the profile
        // below keeps the saved values: the C++ only changes the mob's current ones)
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.calc_bonuses(&self.combat_data, &self.rules);
        if rules.b("Zone:EnableLoggedOffReplenishments")
            && unix_now() - c.pp.lastlogin as i64
                >= rules.i("Zone:MinOfflineTimeToReplenishments") as i64
        {
            c.pp.cur_hp = c.vitals.max_hp as u32;
            c.pp.mana = c.vitals.max_mana as u32;
            c.pp.endurance = c.vitals.max_end as u32;
        }
        if c.pp.cur_hp == 0 {
            c.pp.cur_hp = c.vitals.max_hp as u32;
        }
        // OP_PlayerProfile
        let ppb = pod::to_vec(&*c.pp);
        let (saved_hp, saved_mana, saved_end) = (
            i64::from(c.pp.cur_hp),
            i64::from(c.pp.mana),
            i64::from(c.pp.endurance),
        );
        c.set_hp(saved_hp);
        c.vitals.mana = saved_mana; // Mob::SetMana: not clamped until the next tic
        c.set_endurance(saved_end);
        c.queue(OP_PlayerProfile, ppb);
        self.recalculate_buffs(id);
        // Load Pet (NPC:PetZoneWithOwner); familiars and suspended minions are not ported
        self.restore_pet(id).await;
        let Some(c) = self.cl(id) else { return };
        // OP_ZoneEntry: our spawn, hp 1, NPC 0, z lifted by 6 (EQ19 units)
        let mut sze = c.fill_spawn_struct(true);
        sze.spawn.curHp = 1;
        sze.spawn.NPC = 0;
        let z19 = sze.spawn.z();
        sze.spawn.set_z(z19 + 6);
        c.queue(OP_ZoneEntry, pod::to_vec(&sze));
        let _ = self.cl(id).map(|_| ());
        self.send_zone_spawns_bulk(id);
        // corpses, PVP and seasonal updates: no corpses here; SendZonePVPUpdates is per client below
        let tod = self
            .zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(unix_now()))
            .unwrap_or(pod::zeroed());
        let weather = self.zone.as_ref().map_or(0, |z| z.zone_weather);
        let Some(c) = self.cl(id) else { return };
        c.queue(OP_TimeOfDay, pod::to_vec(&tod));
        // DoTributeUpdate: tribute is not ported
        // SetGMInventory(pp.gm) for CalcBonuses (stats are not ported), then the inventory
        // packets; none when GetInventory found no rows ("Don't load if a length error occurs")
        let gm = c.get_gm();
        c.items.inv.set_gm_inventory(gm);
        if loaditems {
            self.send_zone_in_inventory(id).await;
        }
        let Some(c) = self.cl(id) else { return };
        // dynamic zone safe returns: not ported (instances)
        // OP_XTargetResponse (UF and later): max xtargets, then 0
        let mut x = (5u32).to_le_bytes().to_vec();
        x.extend(0u32.to_le_bytes());
        c.queue(OP_XTargetResponse, x);
        // OP_Weather: the client moves on to ReqNewZone after this one
        let mut ws: Weather_Struct = pod::zeroed();
        ws.val1 = 0xFF;
        let mut wb;
        if weather == WEATHER_RAINING {
            ws.r#type = 0x31;
            wb = pod::to_vec(&ws);
        } else if weather == WEATHER_SNOWING {
            ws.r#type = WEATHER_SNOWING as u32;
            wb = pod::to_vec(&ws);
            wb[8] = 0x01;
        } else {
            wb = pod::to_vec(&ws);
        }
        c.queue(OP_Weather, wb);
        // RoF and later: Handle_Connect_OP_ReqNewZone(nullptr)
        self.connect_req_new_zone(id);
        if let Some(c) = self.cl(id) {
            c.conn_state = ConnState::ZoneInfoSent;
            c.zoneinpacket_timer.start(0);
        }
    }

    /// Handle_Connect_OP_ReqNewZone
    fn connect_req_new_zone(&mut self, id: u16) {
        let Some(nz) = self
            .zone
            .as_ref()
            .zip(self.entity.clients.get(&id))
            .map(|(z, c)| z.new_zone_packet(&pod::cstr(&c.pp.name)))
        else {
            return;
        };
        if let Some(c) = self.cl(id) {
            c.conn_state = ConnState::NewZoneRequested;
            c.queue(OP_NewZone, nz);
        }
    }

    /// Handle_Connect_OP_ReqClientSpawn
    fn connect_req_client_spawn(&mut self, id: u16) {
        let zp = self.zone.as_ref().map(|z| z.zone_points_packet(BIT_ROF2));
        let doors = self.make_door_spawn_packet();
        let Some(c) = self.cl(id) else { return };
        c.conn_state = ConnState::ClientSpawnRequested;
        // doors (MakeDoorSpawnPacket) and objects
        if let Some(doors) = doors {
            c.queue(OP_SpawnDoor, doors);
        }
        self.send_zone_objects(id);
        let Some(c) = self.cl(id) else { return };
        if let Some(zp) = zp {
            c.queue(OP_SendZonepoints, zp);
        }
        c.queue(OP_SendAAStats, vec![]);
        c.queue(OP_ZoneServerReady, vec![]);
        c.queue(OP_SendExpZonein, vec![]);
        // RoF and later
        c.queue(OP_ClientReady, vec![]);
        c.queue(OP_WorldObjectsSent, vec![]);
        c.conn_state = ConnState::ZoneContentsSent;
    }

    /// Handle_Connect_OP_ClientReady (and OP_ClientUpdate while connecting)
    async fn connect_client_ready(&mut self, id: u16) {
        let spawned = {
            let Some(c) = self.cl(id) else { return };
            c.conn_state = ConnState::ClientReadyReceived;
            c.spawned
        };
        if !spawned {
            self.send_zone_in_packets(id);
        }
        self.complete_connect(id).await;
        // SendHPUpdate needs max HP (formulas): not ported
    }

    /// Client::SendZoneInPackets
    pub fn send_zone_in_packets(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let mut sa: SpawnAppearance_Struct = pod::zeroed();
        sa.r#type = APPEARANCE_SPAWN_ID;
        sa.parameter = id as u32;
        c.queue(OP_SpawnAppearance, pod::to_vec(&sa));
        let ns = c.fill_spawn_struct(false);
        let hide = c.gm_hide_me;
        let pvp = c.pp.pvp != 0;
        c.spawned = true;
        if !hide {
            self.entity
                .queue_clients(Some(id), true, OP_NewSpawn, pod::bytes(&ns));
        }
        if pvp {
            // SendAppearancePacket(AppearanceType::PVP, 1) to everyone
            self.send_appearance(id, 4, 1, true);
        }
        // AA stats; OP_ExpUpdate (needs the exp table) and the AA timers are not ported
        if self.cl(id).is_some_and(|c| c.level >= 51) {
            self.send_aa_stats(id);
        }
        let Some(c) = self.cl(id) else { return };
        let mut zsn: ZoneInSendName_Struct = pod::zeroed();
        strcpy(&mut zsn.name, &pod::cstr(&c.pp.name));
        strcpy(&mut zsn.name2, &pod::cstr(&c.pp.name));
        zsn.unknown0 = 0x0A;
        c.queue(OP_RaidUpdate, pod::to_vec(&zsn));
        // guild members/URL/channel/LFGuild and SendGuildMOTD: guilds are not ported
    }

    /// EntityList::SendZoneSpawnsBulk: every spawned mob (clients and NPCs, in entity id order),
    /// up to 100 per OP_ZoneSpawns; far ones (and illusion-race clients) as OP_NewSpawn later.
    fn send_zone_spawns_bulk(&mut self, id: u16) {
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (pos, admin, my_class) = (me.position, me.admin, me.class_);
        let max =
            100.min(self.entity.clients.len() + self.npcs.npcs.len() + self.entity.corpses.len());
        let cross = self.rules.b("Character:AllowCrossClassTrainers");
        let mut bulk: Vec<u8> = vec![];
        let mut n = 0;
        let mut delayed: Vec<Vec<u8>> = vec![];
        let mut full: Vec<Vec<u8>> = vec![];
        // mob_list is a std::unordered_map in the C++ (implementation-defined order); this walks
        // the ids in order (see PORTING_STATUS.md)
        let mut ids: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.npcs.npcs.keys())
            .chain(self.entity.corpses.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        for sid in ids {
            let (spos, ns, illusion, far_ns) = if let Some(s) = self.entity.clients.get(&sid) {
                if s.id == 0 || !s.spawned || s.combat.dead {
                    continue;
                }
                // Client::ShouldISpawnFor: not GM-hidden from this client
                if s.gm_hide_me && s.admin > admin {
                    continue;
                }
                let ns = s.fill_spawn_struct(false);
                (s.position, ns, s.race == 142 || s.race == 143, ns)
            } else if let Some(npc) = self.npcs.npcs.get(&sid) {
                if npc.id == 0 || !npc.spawned {
                    continue;
                }
                (
                    npc.position,
                    npc.fill_spawn_struct(Some(my_class), cross),
                    false,
                    npc.create_spawn_packet(&self.rules),
                )
            } else if let Some(corpse) = self.entity.corpses.get(&sid) {
                (corpse.position, corpse.spawn, false, corpse.spawn)
            } else {
                continue;
            };
            let (dx, dy, dz) = (spos[0] - pos[0], spos[1] - pos[1], spos[2] - pos[2]);
            let far = dx * dx + dy * dy + dz * dz > 600.0 * 600.0;
            if far || illusion {
                // Race::MinorIllusion / Tree clients, or far away: an OP_NewSpawn once connected
                delayed.push(pod::to_vec(&far_ns));
            } else {
                bulk.extend_from_slice(pod::bytes(&ns));
                n += 1;
                if n >= max {
                    full.push(std::mem::take(&mut bulk));
                    n = 0;
                }
            }
            // SendArmorAppearance: no items or texture profiles here, so no wear changes
        }
        let Some(c) = self.cl(id) else { return };
        for b in full {
            c.queue(OP_ZoneSpawns, b);
        }
        if n > 0 {
            c.queue(OP_ZoneSpawns, bulk);
        }
        for d in delayed {
            c.queue_connected(OP_NewSpawn, d);
        }
    }

    /// Client::CompleteConnect (the parts this port has, in order).
    async fn complete_connect(&mut self, id: u16) {
        let hooks = self.hooks.clone();
        hooks.complete_connect(self, id).await;
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // account kill counters: not ported (only written back when they change)
        self.client_update_who(id, 0);
        let flags = self.db.zone_flags(cid).await;
        let tellsoff_msg;
        {
            let Some(c) = self.cl(id) else { return };
            c.client_state = ClientState::Connected;
            c.send_all_packets();
            c.hpupdate_timer.start(0);
            c.autosave_timer.start(0);
            c.zone_flags = flags.into_iter().collect();
            tellsoff_msg = c.get_gm()
                && (c.gm_hide_me || c.gmspeed || c.gminvul || c.flymode != 0 || c.tellsoff);
        }
        self.entering_messages(id).await;
        // EVENT_ENTER_ZONE (the zone-wide script variant is not ported)
        self.quest_event_player(crate::quest::Event::EnterZone, id, "");
        self.quest_flush().await;
        if tellsoff_msg && let Some(c) = self.cl(id) {
            let mut state = vec![];
            if c.gm_hide_me {
                state.push("hidden to all clients");
            }
            if c.gmspeed {
                state.push("running at GM speed");
            }
            if c.gminvul {
                state.push("invulnerable to all damage");
            }
            match c.flymode {
                1 => state.push("flying"),
                2 => state.push("levitating"),
                _ => {}
            }
            if c.tellsoff {
                state.push("ignoring tells");
            }
            if !state.is_empty() {
                let m = format!("[GM] You are currently {}.", state.join(", "));
                c.message(chat::RED, &m);
            }
        }
        self.client_connect_group(id).await;
        self.send_pet_buff_window_to(id);
        // raids, buffs, zone appearances, nimbus/illusion effects, wear change: not ported
        if let Some(c) = self.cl(id) {
            c.conn_state = ConnState::ClientConnectFinished;
        }
        if let Some(w) = self.zone.as_ref().map(|z| z.weather_packet())
            && let Some(c) = self.cl(id)
        {
            c.queue(OP_Weather, w);
        }
        let ingame = self.cl(id).is_some_and(|c| c.ingame);
        if ingame {
            let (_, _, first) = self.db.update_login_times(cid).await;
            if first {
                // TraderRepository::DeleteWhere(char_id) on the first login
                let _ = self
                    .db
                    .raw(&format!(
                        "DELETE FROM `{}` WHERE `char_id` = '{cid}'",
                        self.db.t("trader")
                    ))
                    .await;
            }
        }
        if let Some(c) = self.cl(id) {
            // client_data_loaded: Save() writes from now on
            c.client_data_loaded = true;
        }
        if self.rules.b("TaskSystem:EnableTaskSystem") {
            let mut cts = crate::tasks::ClientTaskState::new();
            if self
                .tasks
                .load_client_state(&self.db, cid, &mut cts, true)
                .await
                .is_ok()
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.tasks = cts;
                self.tasks.send_active_tasks_to_client(c);
                self.tasks.send_completed_tasks_to_client(c);
            }
        }
        // alternate currency, guilds, dynamic zones, adventures, buffs packet, bazaar: not ported
        // worldserver.RequestTellQueue(GetName())
        let mut rq = [0i8; 64];
        if let Some(c) = self.cl(id) {
            strn0cpy(&mut rq, &c.name);
        }
        self.world.send(OP_REQUEST_TELL_QUEUE, pod::bytes(&rq));
        self.auto_grant_aa_points(id);
        // set initial position for mob tracking
        self.init_last_seen(id);
        if !self.can_enter_zone(id, "", -1) {
            log!(
                Info,
                "Kicking character [{}] from zone, not allowed here (missing requirements)",
                self.name_of(id)
            );
            // GoToBind: zoning to the bind point is not ported
        }
    }

    /// Client::EnteringMessages: the server rules prompt.
    async fn entering_messages(&mut self, id: u16) {
        let mut rules = self.rules.s("World:Rules").to_string();
        if rules.is_empty() {
            rules = self.variable("Rules").unwrap_or("").to_string();
        }
        if rules.is_empty() {
            return;
        }
        let aid = self.cl(id).map_or(0, |c| c.account_id);
        let flag = self
            .db
            .raw(&format!(
                "SELECT rulesflag FROM {} WHERE id = {aid}",
                self.db.t("account")
            ))
            .await
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .map_or(0, |v| crate::strings::to_int(&v));
        if flag == 0
            && let Some(c) = self.cl(id)
        {
            c.message(
                chat::WHITE,
                "You must agree to the rules before you can move.",
            );
            // SendAppearancePacket(Animation, Freeze)
        }
        if flag == 0 {
            self.send_appearance(id, 14, 102, true);
        }
    }
}

/// The spawn size by race of Handle_Connect_OP_ZoneEntry.
pub fn race_size(race: u16) -> f32 {
    match race {
        10 => 9.0,                    // OGRE
        9 => 8.0,                     // TROLL
        130 | 2 => 7.0,               // VAHSHIR, BARBARIAN
        1 | 5 | 3 | 128 | 522 => 6.0, // HUMAN, HIGH_ELF, ERUDITE, IKSAR, DRAKKIN
        7 => 5.5,                     // HALF_ELF
        4 | 6 | 330 => 5.0,           // WOOD_ELF, DARK_ELF, FROGLOK
        8 => 4.0,                     // DWARF
        11 => 3.5,                    // HALFLING
        12 => 3.0,                    // GNOME
        _ => 0.0,
    }
}

impl Client {
    /// Client::SendLogoutPackets: OP_CancelTrade (groupActUpdate) and OP_PreLogoutReply.
    pub fn send_logout_packets(&mut self) {
        let mut ct: CancelTrade_Struct = pod::zeroed();
        ct.fromid = self.id as u32;
        ct.action = 7; // groupActUpdate
        self.queue(OP_CancelTrade, pod::to_vec(&ct));
        self.queue(OP_PreLogoutReply, vec![]);
    }
}

#[cfg(test)]
mod empty_buff_tests {
    #[test]
    fn empty_buff_slot_is_spellbook_unknown() {
        let mut pp: crate::structs::emu::PlayerProfile_Struct = crate::pod::zeroed();
        crate::buffs::Buffs::default().fill_profile(&mut pp);
        assert!(
            pp.buffs
                .iter()
                .all(|b| b.spellid == 0xFFFF_FFFF && b.bard_modifier == 10)
        );
    }
}

#[cfg(test)]
mod numclients_tests {
    use crate::itest::{dead_db, server};

    /// Client::Client counts a client once and Client::~Client uncounts it once, loaded or not.
    #[tokio::test]
    async fn numclients_counts_each_client_once() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        let b = s.client_new("127.0.0.1:2".parse().unwrap());
        assert_eq!(s.numclients, 2);
        s.complete_connect(a).await;
        assert_eq!(s.numclients, 2);
        // b never finished loading
        s.client_destroy(b).await;
        assert_eq!(s.numclients, 1);
        s.client_destroy(a).await;
        assert_eq!(s.numclients, 0);
    }
}
