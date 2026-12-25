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
pub(crate) fn exact<T: pod::Pod>(d: &[u8]) -> Option<T> {
    (d.len() == size_of::<T>()).then(|| pod::read(d)).flatten()
}

/// `Box::pin(make())` with the future built in this function's own frame: in a debug build a `Box::pin(f())`
/// in a big `match` of an async fn builds every arm's future in the caller's poll frame before moving it to the
/// heap, and that frame is on the stack of every packet.
#[inline(never)]
pub(crate) fn heap<F: std::future::Future>(make: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(make())
}

impl Server {
    pub fn cl(&mut self, id: u16) -> Option<&mut Client> {
        self.entity.clients.get_mut(&id)
    }

    /// Client::Handle_OP_DeleteSpawn: the client sends it with its own id when it zones (after the
    /// OP_PreLogoutReply) or logs out, and waits for the OP_LogoutReply before it connects to world
    /// (without it the client waits out a two minute timeout).
    pub(crate) fn handle_delete_spawn(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        c.queue(OP_LogoutReply, vec![]);
        let packet = crate::structs::emu::DeleteSpawn_Struct {
            spawn_id: u32::from(id),
            Decay: 0,
        };
        self.entity
            .queue_clients(Some(id), false, OP_DeleteSpawn, pod::bytes(&packet));
        if let Some(c) = self.cl(id) {
            c.disconnect();
        }
    }

    /// OP_Logout, once the character's saves are written: the reply and the disconnect. The
    /// entity id may have been reused while the saves were written: only the same character
    /// is logged out.
    pub(crate) fn logout_reply(&mut self, id: u16, cid: u32) {
        if let Some(c) = self.cl(id).filter(|c| c.character_id == cid) {
            c.send_logout_packets();
        }
        self.camp_reply(id, cid);
    }

    /// The OP_LogoutReply of a GM's /camp (`Client::OnDisconnect`, no logout packets) and the disconnect
    pub(crate) fn camp_reply(&mut self, id: u16, cid: u32) {
        if let Some(c) = self.cl(id).filter(|c| c.character_id == cid) {
            c.queue(OP_LogoutReply, vec![]);
            c.disconnect();
        }
    }

    /// The reply a "logout" or "camp" event stands for
    pub(crate) fn reply_after_saves(&mut self, event: &str, id: u16, cid: u32) {
        if event == "camp" {
            self.camp_reply(id, cid);
        } else {
            self.logout_reply(id, cid);
        }
    }

    /// `database.SetIngame(cid, 0)` (client_process.cpp:729; world writes the 1 at character select), queued once a
    /// session: a second one, from the disconnect after a logout or zone-out, could land after the next login's 1
    pub(crate) async fn write_offline(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        // no account: never zoned in, nothing to write (as SaveCharacterData)
        if c.account_id == 0 || std::mem::replace(&mut c.ingame_cleared, true) {
            return;
        }
        let cid = c.character_id;
        self.writer
            .submit(cid, move |db| async move { db.set_ingame(cid, 0).await })
            .await;
    }

    /// The client goes to character select on OP_LogoutReply and world reads the rows there: the C++ has saved by then
    /// (synchronously), so the reply (`event`: "logout" or "camp") waits for the queued saves, without holding the loop
    /// (the writer reports back through the event)
    pub(crate) async fn save_then_reply(&mut self, id: u16, event: &'static str) {
        // the C++ closes an open container in ~Client; here its writes go before the flush
        self.close_object_of(id).await;
        self.client_save(id, 0).await;
        let Some(c) = self.cl(id) else { return };
        c.logout_saved = true;
        let cid = c.character_id;
        self.write_offline(id).await;
        if self.writer.is_sync() {
            self.reply_after_saves(event, id, cid);
        } else {
            let (w, ev) = (self.writer.clone(), self.events.clone());
            tokio::spawn(async move {
                // the character is read again once this is answered
                if w.hold_at(cid, "logout (background)").await.is_err() {
                    return;
                }
                let b = [id.to_le_bytes().as_slice(), cid.to_le_bytes().as_slice()].concat();
                let _ = ev.send((event, crate::servertalk::LinkEvent::Message(0, b)));
            });
        }
    }

    /// An opcode without a handler: logged by name the first time (the C++ only raises
    /// EVENT_UNHANDLED_OPCODE; its PacketClientServer category is off by default, so this uses
    /// Info to reach a default log), counted for the summary at shutdown.
    fn note_unhandled_opcode(&mut self, op: EmuOp, len: usize, connecting: bool) {
        if let Some(m) = &self.metrics {
            m.opcode_unhandled(op.name());
        }
        let n = self
            .unhandled_opcodes
            .entry(op.name().to_string())
            .or_insert(0);
        *n += 1;
        let upstream_list = if connecting {
            crate::upstream_opcodes::UPSTREAM_CONNECTING
        } else {
            crate::upstream_opcodes::UPSTREAM_CONNECTED
        };
        if !upstream_list.contains(&op.name()) {
            // upstream drops it without a word (it only raises EVENT_UNHANDLED_OPCODE)
            if *n == 1 {
                log!(
                    PacketClientServer,
                    "Client opcode [{}] has no upstream handler ({len} bytes): ignored",
                    op.name()
                );
            }
            return;
        }
        if *n == 1 {
            log!(
                Info,
                "Unhandled{} client opcode [{}] ({len} bytes)",
                if connecting { " connecting" } else { "" },
                op.name()
            );
        }
    }

    /// The count of every unhandled client opcode seen since boot.
    pub fn log_unhandled_opcodes(&self) {
        for (name, n) in &self.unhandled_opcodes {
            log!(
                Info,
                "Unhandled client opcode [{name}] received [{n}] time(s)"
            );
        }
    }

    /// EVENT_UNHANDLED_OPCODE of a packet without a handler, when a player script has the event:
    /// the script gets the packet (`e.packet`) and whether the client was still connecting.
    fn unhandled_opcode_event(
        &mut self,
        id: u16,
        op: EmuOp,
        wire: u16,
        d: &[u8],
        connecting: bool,
    ) {
        let event = crate::quest::Event::UnhandledOpcode;
        if !self
            .quests
            .as_ref()
            .is_some_and(|q| q.player_has_sub(event))
        {
            return;
        }
        let data = eq_quest_lua::unhandled_opcode_data(connecting, op.0, wire, d);
        self.quest_event_player(event, id, &data);
    }

    /// Client::HandlePacket for a packet whose opcode on the wire is not known (tests, a packet
    /// the zone hands itself): the number the patch file has for the emu opcode.
    pub async fn handle_packet(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        let wire = eq_rof2::opcodes().emu_to_eq(op);
        self.handle_packet_wire(id, op, d, wire).await
    }

    /// Client::HandlePacket. False = the client must go (the connecting code kicked it). `wire`
    /// is the opcode the packet came with (`GetProtocolOpcode` of the packet a script sees).
    pub async fn handle_packet_wire(&mut self, id: u16, op: EmuOp, d: &[u8], wire: u16) -> bool {
        if op == OP_AckPacket {
            return true;
        }
        // what scripts asked for is done before a packet of any client, and after it (upstream runs a script
        // call at once): a timer, a signal or another client's event may have queued something since
        self.run_script_actions().await;
        // read after it: a death run by it gave the client a new id, and this packet reaches nothing
        let Some(state) = self.cl(id).map(|c| c.client_state) else {
            return false;
        };
        // ClearMappedOpcode: no handler in either table
        let cleared = self.cleared_opcodes.contains(&op);
        match state {
            ClientState::Connecting => {
                if cleared || !self.handle_connecting(id, op, d).await {
                    self.note_unhandled_opcode(op, d.len(), true);
                    self.unhandled_opcode_event(id, op, wire, d, true);
                }
                if self
                    .cl(id)
                    .is_some_and(|c| c.client_state == ClientState::Kicked)
                {
                    self.run_script_actions().await;
                    return false;
                }
            }
            ClientState::Connected if cleared || !self.handle_connected(id, op, d).await => {
                self.note_unhandled_opcode(op, d.len(), false);
                self.unhandled_opcode_event(id, op, wire, d, false);
            }
            _ => {}
        }
        self.run_script_actions().await;
        // the skill-ups this packet earned are saved at once (SetSkill -> SaveCharacterSkill upstream), not at the
        // next fight: a skill raised by Sense Heading, a cast or a tradeskill reaches the database before camping
        if !self.skill_saves.is_empty() {
            self.flush_skill_saves().await;
        }
        true
    }

    /// The item, coin and other actions scripts left for the database (`quest_pending`, and a mod's) are run
    /// now, and a trade's returns. Kicks and signals stay for the tick (`waits_for_tick`).
    pub(crate) async fn run_script_actions(&mut self) {
        if let Some(a) = self
            .quests
            .as_ref()
            .map(crate::quest::Quests::take_mod_actions)
            && !a.is_empty()
        {
            self.quest_apply(a);
        }
        if !self.quest_pending.is_empty()
            || self.entity.clients.values().any(|c| c.trade.return_items)
        {
            // held by `quest_do`, not filtered here: a flushed action can raise an event that asks for one
            let outer = self.held_for_tick.replace(Vec::new());
            Box::pin(self.quest_flush()).await;
            let held = std::mem::replace(&mut self.held_for_tick, outer);
            self.quest_pending
                .extend(held.into_iter().flatten().map(crate::quest::Action::Do));
        }
    }

    /// ConnectingOpcodes. False when the C++ has no handler (or this port has not ported it).
    pub(crate) async fn handle_connecting(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        match op {
            OP_ZoneEntry => heap(|| self.connect_zone_entry(id, d)).await,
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
            OP_ClientReady | OP_ClientUpdate => heap(|| self.connect_client_ready(id)).await,
            OP_ReqClientSpawn => self.connect_req_client_spawn(id),
            OP_ReqNewZone => self.connect_req_new_zone(id),
            OP_SendAATable => self.send_aa_table(id),
            OP_UpdateAA => self.send_aa_points(id),
            OP_SendAAStats => {
                // SendAlternateAdvancementTimers, then the empty OP_SendAAStats
                self.send_aa_timers(id);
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
            OP_SetServerFilter => self.handle_set_server_filter(id, d),
            OP_TGB => {
                if d.len() != 4 {
                    log!(
                        Error,
                        "Invalid size on OP_TGB: Expected [4], Got [{}]",
                        d.len()
                    );
                } else {
                    self.handle_tgb(id, d);
                }
            }
            OP_SendTributes => heap(|| self.send_tributes(id)).await,
            OP_RequestGuildTributes => heap(|| self.send_guild_tributes(id)).await,
            OP_BlockedBuffs => self.handle_blocked_buffs(id, d),
            // the connecting table holds these three too (`// temporary hack` for the guild list)
            OP_GetGuildsList => self.handle_get_guilds_list(id),
            OP_XTargetRequest => self.handle_xtarget_request(id, d),
            OP_XTargetAutoAddHaters => self.handle_xtarget_auto_add(id, d),
            // Handle_Connect_OP_WearChange: "not sure what these are supposed to mean to us"
            OP_SpawnAppearance | OP_WearChange => {}
            OP_WorldObjectsSent => {
                if let Some(c) = self.cl(id) {
                    c.queue(OP_WorldObjectsSent, vec![]);
                }
                self.send_zone_in_packets(id);
                if self.rules.b("Mercs:AllowMercs") {
                    heap(|| self.spawn_merc_on_zone(id)).await;
                }
            }
            OP_ZoneComplete => {
                if let Some(c) = self.cl(id) {
                    c.queue(OP_0x0347, vec![]);
                }
            }
            // the rest of the connecting table is not ported
            _ => return false,
        }
        true
    }

    /// ConnectedOpcodes (the ones this port has).
    pub(crate) async fn handle_connected(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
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
        if let Some(r) = heap(|| self.connected_group_a(id, op, d)).await {
            return r;
        }
        if let Some(r) = heap(|| self.connected_group_b(id, op, d)).await {
            return r;
        }
        if let Some(r) = heap(|| self.connected_group_c(id, op, d)).await {
            return r;
        }
        if let Some(r) = heap(|| self.connected_group_d(id, op, d)).await {
            return r;
        }
        if heap(|| self.handle_ops_w3(id, op, d)).await {
            return true;
        }
        // the small opcodes and the guild bank (ops_ad.rs); false = no handler
        heap(|| self.handle_ops_ad(id, op, d)).await
    }

    /// One quarter of the connected opcodes: its own function keeps the frame of the dispatch small.
    async fn connected_group_a(&mut self, id: u16, op: EmuOp, d: &[u8]) -> Option<bool> {
        match op {
            OP_AAAction => heap(|| self.handle_aa_action(id, d)).await,
            OP_ResetAA => heap(|| self.handle_reset_aa(id)).await,
            OP_BlockedBuffs => self.handle_blocked_buffs(id, d),
            OP_ClearBlockedBuffs => self.handle_clear_blocked_buffs(id, d),
            OP_RemoveBlockedBuffs => self.handle_remove_blocked_buffs(id, d),
            OP_CastSpell => heap(|| self.handle_cast_spell(id, d)).await,
            OP_Dye => heap(|| self.handle_dye(id, d)).await,
            OP_FaceChange => heap(|| self.handle_face_change(id, d)).await,
            OP_Illusion => self.handle_illusion(id, d),
            OP_Bandolier => heap(|| self.handle_bandolier(id, d)).await,
            OP_PotionBelt => heap(|| self.handle_potion_belt(id, d)).await,
            OP_ApplyPoison => heap(|| self.handle_apply_poison(id, d)).await,
            OP_Buff => self.handle_buff(id, d),
            OP_BuffRemoveRequest => self.handle_buff_remove_request(id, d),
            OP_SwapSpell => heap(|| self.handle_swap_spell(id, d)).await,
            OP_DeleteSpell => heap(|| self.handle_delete_spell(id, d)).await,
            OP_LoadSpellSet => heap(|| self.handle_load_spell_set(id, d)).await,
            OP_TestBuff => self.handle_test_buff(id),
            OP_RequestTitles => heap(|| self.handle_request_titles(id)).await,
            OP_SetTitle => heap(|| self.handle_set_title(id, d)).await,
            OP_Surname => heap(|| self.handle_surname(id, d)).await,
            OP_Split => heap(|| self.handle_split(id, d)).await,
            OP_TradeBusy => self.handle_trade_busy(d),
            OP_TradeRequestAck => self.handle_trade_request_ack(id, d),
            OP_OpenContainer => {}
            OP_ItemPreviewRequest => self.handle_item_preview_request(id, d),
            OP_KeyRing => heap(|| self.handle_key_ring(id)).await,
            OP_RequestDuel => self.handle_request_duel(id, d),
            OP_DuelAccept => self.handle_duel_accept(id, d),
            OP_DuelDecline => self.handle_duel_decline(id, d),
            OP_MoveMultipleItems => heap(|| self.handle_move_multiple_items(id, d)).await,
            OP_AltCurrencyMerchantRequest => {
                heap(|| self.handle_alt_currency_merchant_request(id, d)).await
            }
            OP_AltCurrencyPurchase => heap(|| self.handle_alt_currency_purchase(id, d)).await,
            OP_AltCurrencyReclaim => heap(|| self.handle_alt_currency_reclaim(id, d)).await,
            OP_AltCurrencySell => heap(|| self.handle_alt_currency_sell(id, d)).await,
            OP_AltCurrencySellSelection => self.handle_alt_currency_sell_selection(id, d),
            OP_AugmentInfo => self.handle_augment_info(id, d),
            OP_AugmentItem => heap(|| self.handle_augment_item(id, d)).await,
            OP_CrystalCreate => heap(|| self.handle_crystal_create(id, d)).await,
            OP_CrystalReclaim => heap(|| self.handle_crystal_reclaim(id)).await,
            OP_LDoNOpen => heap(|| self.handle_ldon_open(id)).await,
            OP_LDoNPickLock => heap(|| self.handle_ldon_pick_lock(id)).await,
            OP_AdventureInfoRequest => self.handle_adventure_info_request(id, d),
            OP_AdventureRequest => self.handle_adventure_request(id, d),
            OP_LDoNButton => self.handle_ldon_button(id, d),
            OP_LeaveAdventure => self.handle_leave_adventure(id),
            OP_AdventureLeaderboardRequest => self.handle_adventure_leaderboard_request(id, d),
            OP_AdventureStatsRequest => heap(|| self.handle_adventure_stats_request(id)).await,
            OP_AdventureMerchantRequest => {
                heap(|| self.handle_adventure_merchant_request(id, d)).await
            }
            OP_AdventureMerchantPurchase => {
                heap(|| self.handle_adventure_merchant_purchase(id, d)).await
            }
            OP_AdventureMerchantSell => heap(|| self.handle_adventure_merchant_sell(id, d)).await,
            OP_LDoNSenseTraps => self.handle_ldon_sense_traps(id),
            OP_LDoNDisarmTraps => heap(|| self.handle_ldon_disarm_traps(id)).await,
            OP_EnvDamage => heap(|| self.handle_env_damage(id, d)).await,
            OP_Emote => self.handle_emote(id, d),
            OP_LFGCommand => self.handle_lfg_command(id, d).await,
            OP_GroupMakeLeader => heap(|| self.handle_group_make_leader(id, d)).await,
            OP_ItemName => self.handle_item_name(id, d),
            OP_ConsiderCorpse => self.handle_consider_corpse(id, d),
            OP_LeadershipExpToggle => self.handle_leadership_exp_toggle(id, d).await,
            OP_PurchaseLeadershipAA => self.handle_purchase_leadership_aa(id, d).await,
            OP_GroupMentor => self.handle_group_mentor(id, d).await,
            OP_LFGGetMatchesRequest => self.handle_lfg_get_matches_request(id, d),
            OP_LFPCommand => self.handle_lfp_command(id, d).await,
            OP_LFPGetMatchesRequest => self.handle_lfp_get_matches_request(id, d),
            OP_LFGuild => self.handle_lfguild(id, d),
            OP_InspectRequest => self.handle_inspect_request(id, d).await,
            OP_InspectAnswer => self.handle_inspect_answer(id, d).await,
            OP_InspectMessageUpdate => self.handle_inspect_message_update(id, d).await,
            OP_ItemLinkClick => self.handle_item_link_click(id, d).await,
            OP_PopupResponse => self.handle_popup_response(id, d).await,
            OP_LDoNInspect => self.handle_ldon_inspect(id),
            OP_MemorizeSpell => heap(|| self.handle_memorize_spell(id, d)).await,
            OP_PetCommands => heap(|| self.handle_pet_commands(id, d)).await,
            OP_DzAddPlayer => {
                let name =
                    String::from_utf8_lossy(&crate::pod::cstr_u8(d.get(8..72).unwrap_or_default()))
                        .to_string();
                heap(|| self.handle_dz_add_player(id, &name, "")).await
            }
            OP_DzRemovePlayer => heap(|| self.handle_dz_remove_player(id, d)).await,
            OP_DzMakeLeader => heap(|| self.handle_dz_make_leader(id, d)).await,
            OP_DzSwapPlayer => heap(|| self.handle_dz_swap_player(id, d)).await,
            _ => return None,
        }
        Some(true)
    }

    /// One quarter of the connected opcodes: its own function keeps the frame of the dispatch small.
    async fn connected_group_b(&mut self, id: u16, op: EmuOp, d: &[u8]) -> Option<bool> {
        match op {
            OP_DzQuit => heap(|| self.handle_dz_quit(id)).await,
            OP_DzPlayerList => self.handle_dz_player_list(id),
            OP_DzListTimers => heap(|| self.handle_dz_list_timers(id)).await,
            OP_DzExpeditionInviteResponse => heap(|| self.handle_dz_invite_response(id, d)).await,
            OP_AutoAttack => self.handle_auto_attack(id, d),
            OP_ItemPreview => heap(|| self.handle_item_preview(id, d)).await,
            OP_VetClaimRequest => heap(|| self.handle_vet_claim_request(id, d)).await,
            OP_KickPlayers => heap(|| self.handle_kick_players(id, d)).await,
            OP_EvolveItem => heap(|| self.handle_evolve_item(id, d)).await,
            OP_PVPLeaderBoardRequest => self.handle_pvp_leaderboard_request(id, d),
            OP_PVPLeaderBoardDetailsRequest => self.handle_pvp_leaderboard_details_request(id, d),
            OP_DzChooseZoneReply => heap(|| self.handle_dz_choose_zone_reply(id, d)).await,
            OP_Report => heap(|| self.handle_report(id, d)).await,
            OP_Bug => heap(|| self.handle_bug(id, d)).await,
            OP_PDeletePetition => heap(|| self.handle_pdelete_petition(id, d)).await,
            OP_AutoFire => self.handle_auto_fire(id, d),
            OP_DisarmTraps => heap(|| self.handle_disarm_traps(id)).await,
            OP_ManaChange => self.handle_mana_change(id, d),
            OP_ControlBoat => self.handle_control_boat(id, d),
            OP_SetStartCity => heap(|| self.handle_set_start_city(id, d)).await,
            OP_CombatAbility => heap(|| self.handle_combat_ability(id, d)).await,
            OP_Taunt => heap(|| self.handle_taunt(id, d)).await,
            OP_FeignDeath => self.handle_feign_death(id),
            OP_Disarm => self.handle_disarm(id, d),
            OP_Mend => self.handle_mend(id),
            OP_Bind_Wound => heap(|| self.handle_bind_wound(id, d)).await,
            OP_Hide => heap(|| self.handle_hide_sneak(id, false, d)).await,
            OP_Assist => self.handle_assist(id, d),
            OP_AssistGroup => self.handle_assist_group(id, d),
            OP_SenseHeading => self.handle_sense_heading(id),
            OP_SenseTraps => self.handle_sense_traps(id),
            OP_SafeFallSuccess => self.handle_safe_fall_success(id),
            // nothing to do: the zone does not act on these (upstream returns / cheat manager only)
            OP_SafePoint | OP_UnderWorld | OP_TrackUnknown => {}
            OP_RandomReq => self.handle_random_req(id, d),
            OP_Track => heap(|| self.handle_track(id)).await,
            OP_TrackTarget => self.handle_track_target(id, d),
            OP_Begging => heap(|| self.handle_begging(id)).await,
            OP_PickPocket => heap(|| self.handle_pick_pocket(id, d)).await,
            OP_InstillDoubt => heap(|| self.handle_instill_doubt(id)).await,
            OP_Rewind => self.handle_rewind(id),
            OP_Shielding => self.handle_shielding(id, d),
            OP_Translocate => self.handle_translocate(id, d),
            OP_Sacrifice => heap(|| self.handle_sacrifice(id, d)).await,
            OP_Sneak => heap(|| self.handle_hide_sneak(id, true, d)).await,
            OP_Consider => self.handle_consider(id, d),
            OP_TargetMouse | OP_TargetCommand => self.handle_melee_target(id, op, d),
            OP_SpawnAppearance => self.handle_spawn_appearance(id, d),
            OP_ClientUpdate => {
                // client_packet.cpp:4984: a step ends buyer mode (here, as the toggle is async and the handler is not),
                // upstream while the position is still the old one: a step out of the stall says nothing about stalls
                let buyer = self.cl(id).filter(|c| c.buyer.active);
                let was = buyer.map(|c| (c.position[0], c.position[1]));
                let in_space = was.is_some() && self.is_in_buyer_space(id);
                self.handle_client_update(id, d);
                if let Some(was) = was
                    && self
                        .cl(id)
                        .is_some_and(|c| (c.position[0], c.position[1]) != was)
                {
                    heap(|| self.set_buyer_mode(id, false, in_space)).await;
                }
                self.drag_after_update(id).await;
            }
            OP_Camp => heap(|| self.handle_camp(id)).await,
            OP_DeleteSpawn => self.handle_delete_spawn(id),
            OP_Logout => {
                log!(Debug, "[{}] sent a logout packet", self.name_of(id));
                heap(|| self.save_then_reply(id, "logout")).await;
            }
            OP_Save | OP_SaveOnZoneReq => {
                heap(|| self.client_save(id, 0)).await;
            }
            OP_ZoneChange => heap(|| self.handle_zone_change(id, d)).await,
            OP_ChannelMessage => heap(|| self.handle_channel_message(id, d)).await,
            OP_WhoAllRequest => self.handle_who_all_request(id, d),
            OP_ClickDoor => heap(|| self.handle_click_door(id, d)).await,
            OP_GroundSpawn => heap(|| self.handle_create_object(id)).await,
            OP_ClickObject => heap(|| self.handle_click_object(id, d)).await,
            OP_ClickObjectAction => heap(|| self.handle_click_object_action(id, d)).await,
            OP_SetServerFilter => self.handle_set_server_filter(id, d),
            OP_TGB => self.handle_tgb(id, d),
            OP_Fishing => self.handle_fishing(id),
            _ => return None,
        }
        Some(true)
    }

    /// One quarter of the connected opcodes: its own function keeps the frame of the dispatch small.
    async fn connected_group_c(&mut self, id: u16, op: EmuOp, d: &[u8]) -> Option<bool> {
        match op {
            OP_Forage => heap(|| self.handle_forage(id)).await,
            OP_WearChange => self.handle_wear_change(id, d),
            OP_PlayerStateAdd => self.handle_player_state(id, d, true),
            OP_PlayerStateRemove => self.handle_player_state(id, d, false),
            OP_BoardBoat => self.handle_board_boat(id, d),
            OP_LeaveBoat => self.handle_leave_boat(id),
            // Handle_OP_AutoAttack2 returns at once; OP_FloatListThing goes to the cheat manager (not ported)
            OP_AutoAttack2 | OP_FloatListThing => {}
            OP_MercenaryTimerRequest => self.handle_mercenary_timer_request(id, d),
            OP_MercenaryCommand => self.handle_mercenary_command(id, d),
            OP_MercenaryDataRequest => heap(|| self.handle_mercenary_data_request(id, d)).await,
            OP_MercenaryDataUpdateRequest => self.handle_mercenary_data_update_request(id, d),
            OP_MercenaryDismiss => heap(|| self.handle_mercenary_dismiss(id, d)).await,
            OP_MercenaryHire => heap(|| self.handle_mercenary_hire(id, d)).await,
            OP_MercenarySuspendRequest => {
                heap(|| self.handle_mercenary_suspend_request(id, d)).await
            }
            OP_MercenarySwitch => heap(|| self.handle_mercenary_switch(id, d)).await,
            OP_QueryUCSServerStatus => self.handle_query_ucs_server_status(id),
            OP_ItemVerifyRequest => heap(|| self.handle_item_verify_request(id, d)).await,
            OP_ConfirmDelete => self.handle_confirm_delete(id, d),
            OP_OpenTributeMaster => heap(|| self.handle_open_tribute_master(id, d)).await,
            OP_TributeItem => heap(|| self.handle_tribute_item(id, d)).await,
            OP_TributeMoney => heap(|| self.handle_tribute_money(id, d)).await,
            OP_SelectTribute => heap(|| self.handle_select_tribute(id, d)).await,
            OP_TributeToggle => heap(|| self.handle_tribute_toggle(id, d)).await,
            OP_TributeUpdate => heap(|| self.handle_tribute_update(id, d)).await,
            OP_TributeNPC => {}
            OP_OpenGuildTributeMaster => self.handle_open_guild_tribute_master(id, d),
            OP_GuildSelectTribute => heap(|| self.handle_guild_tribute_select(id, d)).await,
            OP_GuildModifyBenefits => self.handle_guild_tribute_modify_benefits(id, d),
            OP_GuildOptInOut => heap(|| self.handle_guild_tribute_opt_in_out(id, d)).await,
            OP_GuildSaveActiveTributes => {
                heap(|| self.handle_guild_tribute_save_active(id, d)).await
            }
            OP_GuildTributeToggleReq => self.handle_guild_tribute_toggle(id, d),
            OP_GuildTributeDonateItem => {
                heap(|| self.handle_guild_tribute_donate_item(id, d)).await
            }
            OP_GuildTributeDonatePlat => {
                heap(|| self.handle_guild_tribute_donate_plat(id, d)).await
            }
            OP_GMTraining => heap(|| self.handle_gm_training(id, d)).await,
            OP_GMTrainSkill => heap(|| self.handle_gm_train_skill(id, d)).await,
            OP_GMEndTraining => heap(|| self.handle_gm_end_training(id, d)).await,
            OP_GMToggle => self.handle_gm_toggle(id, d),
            OP_Petition => heap(|| self.handle_petition(id, d)).await,
            OP_PetitionBug => self.handle_petition_bug(id),
            OP_PetitionCheckIn => heap(|| self.handle_petition_check_in(id, d)).await,
            OP_PetitionCheckout => heap(|| self.handle_petition_checkout(id, d)).await,
            OP_PetitionUnCheckout => heap(|| self.handle_petition_uncheckout(id, d)).await,
            OP_PetitionDelete => heap(|| self.handle_petition_delete(id, d, false)).await,
            OP_PetitionResolve => heap(|| self.handle_petition_delete(id, d, true)).await,
            OP_PetitionQue | OP_PetitionRefresh => {}
            OP_GMHideMe => heap(|| self.handle_gm_hide_me(id, d)).await,
            OP_GMLastName => self.handle_gm_last_name(id, d),
            OP_GMEmoteZone => self.handle_gm_emote_zone(id, d),
            OP_GMKick => self.handle_gm_kick(id, d),
            OP_GMKill => heap(|| self.handle_gm_kill(id, d)).await,
            OP_GMGoto => self.handle_gm_goto(id, d),
            OP_GMSummon => heap(|| self.handle_gm_summon(id, d)).await,
            OP_GMFind => self.handle_gm_find(id, d),
            OP_GMServers => self.handle_gm_servers(id),
            OP_GMBecomeNPC => self.handle_gm_become_npc(id, d),
            OP_GMDelCorpse => heap(|| self.handle_gm_del_corpse(id, d)).await,
            OP_GMSearchCorpse => heap(|| self.handle_gm_search_corpse(id, d)).await,
            OP_GMNameChange => heap(|| self.handle_gm_name_change(id, d)).await,
            OP_GMZoneRequest => self.handle_gm_zone_request(id, d),
            OP_GMZoneRequest2 => self.handle_gm_zone_request2(id, d),
            OP_Consume => heap(|| self.handle_consume(id, d)).await,
            OP_ReadBook => heap(|| self.handle_read_book(id, d)).await,
            OP_MoveItem => heap(|| self.handle_move_item(id, d)).await,
            OP_DeleteItem => heap(|| self.handle_delete_item(id, d)).await,
            OP_ItemLinkResponse => heap(|| self.handle_item_link_response(id, d)).await,
            OP_LootRequest => heap(|| self.handle_loot_request(id, d)).await,
            OP_LootItem => heap(|| self.handle_loot_item(id, d)).await,
            OP_CorpseDrag => heap(|| self.handle_corpse_drag(id, d)).await,
            OP_CorpseDrop => self.handle_corpse_drop(id, d),
            OP_Consent => self.handle_consent(id, d, false),
            OP_ConsentDeny => self.handle_consent(id, d, true),
            OP_RezzAnswer => heap(|| self.handle_rezz_answer(id, d)).await,
            OP_RespawnWindow => heap(|| self.handle_respawn_window(id, d)).await,
            OP_EndLootRequest => heap(|| self.handle_end_loot_request(id, d)).await,
            OP_ShopRequest => heap(|| self.handle_shop_request(id, d)).await,
            OP_ShopEnd => self.handle_shop_end(id, d).await,
            OP_Trader => heap(|| self.handle_trader(id, d)).await,
            OP_Barter => self.handle_barter(id, d).await,
            OP_TraderShop => heap(|| self.handle_trader_shop(id, d)).await,
            OP_TraderBuy => heap(|| self.handle_trader_buy(id, d)).await,
            OP_BazaarSearch => heap(|| self.handle_bazaar_search(id, d)).await,
            OP_ShopSendParcel => heap(|| self.handle_shop_send_parcel(id, d)).await,
            OP_ShopRetrieveParcel => heap(|| self.handle_shop_retrieve_parcel(id, d)).await,
            OP_BazaarInspect => heap(|| self.handle_bazaar_inspect(id, d)).await,
            OP_ShopPlayerBuy => heap(|| self.handle_shop_player_buy(id, d)).await,
            OP_ShopPlayerSell => heap(|| self.handle_shop_player_sell(id, d)).await,
            _ => return None,
        }
        Some(true)
    }

    /// One quarter of the connected opcodes: its own function keeps the frame of the dispatch small.
    async fn connected_group_d(&mut self, id: u16, op: EmuOp, d: &[u8]) -> Option<bool> {
        match op {
            OP_RaidInvite => heap(|| self.handle_raid_command(id, d)).await,
            OP_GroupInvite | OP_GroupInvite2 => heap(|| self.handle_group_invite(id, op, d)).await,
            OP_GroupFollow | OP_GroupFollow2 => heap(|| self.handle_group_follow(id, d)).await,
            OP_GroupCancelInvite => heap(|| self.handle_group_cancel_invite(id, d)).await,
            OP_GroupDisband => heap(|| self.handle_group_disband(id, d)).await,
            OP_GroupUpdate => heap(|| self.handle_group_update(id, d)).await,
            OP_GroupAcknowledge | OP_GroupDelete => {}
            OP_GroupRoles => heap(|| self.handle_group_roles(id, d)).await,
            OP_DelegateAbility => heap(|| self.handle_delegate_ability(id, d)).await,
            OP_ClearNPCMarks => self.handle_clear_npc_marks(id, d),
            OP_DoGroupLeadershipAbility => {
                heap(|| self.handle_do_group_leadership_ability(id, d)).await
            }
            OP_RaidDelegateAbility => heap(|| self.handle_raid_delegate_ability(id, d)).await,
            OP_RaidClearNPCMarks => heap(|| self.handle_raid_clear_npc_marks(id, d)).await,
            OP_XTargetRequest => self.handle_xtarget_request(id, d),
            OP_XTargetAutoAddHaters => self.handle_xtarget_auto_add(id, d),
            OP_XTargetOpen => self.handle_xtarget_open(id, d),
            OP_TradeRequest => heap(|| self.handle_trade_request(id, d)).await,
            OP_TradeAcceptClick => heap(|| self.handle_trade_accept_click(id, d)).await,
            OP_CancelTrade => heap(|| self.handle_cancel_trade(id, d)).await,
            OP_MoveCoin => self.handle_move_coin(id, d).await,
            OP_TradeSkillCombine => heap(|| self.handle_trade_skill_combine(id, d)).await,
            OP_RecipeAutoCombine => heap(|| self.handle_recipe_auto_combine(id, d)).await,
            OP_RecipesFavorite => heap(|| self.handle_recipes_favorite(id, d)).await,
            OP_RecipesSearch => heap(|| self.handle_recipes_search(id, d)).await,
            OP_RecipeDetails => heap(|| self.handle_recipe_details(id, d)).await,
            OP_SharedTaskRemovePlayer => self.handle_shared_task_member_command(
                id,
                crate::shared_tasks::OP_SHARED_TASK_REMOVE_PLAYER,
                d,
            ),
            OP_SharedTaskAddPlayer => self.handle_shared_task_member_command(
                id,
                crate::shared_tasks::OP_SHARED_TASK_ADD_PLAYER,
                d,
            ),
            OP_SharedTaskMakeLeader => self.handle_shared_task_member_command(
                id,
                crate::shared_tasks::OP_SHARED_TASK_MAKE_LEADER,
                d,
            ),
            OP_SharedTaskInviteResponse => self.handle_shared_task_invite_response(id, d),
            OP_SharedTaskAcceptNew => heap(|| self.handle_shared_task_accept(id, d)).await,
            OP_SharedTaskQuit => self.handle_shared_task_quit(id),
            OP_SharedTaskPlayerList => self.handle_shared_task_player_list(id),
            OP_AcceptNewTask => heap(|| self.handle_accept_new_task(id, d)).await,
            OP_CancelTask => heap(|| self.handle_cancel_task(id, d)).await,
            OP_Jump => {}
            OP_GetGuildsList => self.handle_get_guilds_list(id),
            OP_GetGuildMOTD => self.handle_get_guild_motd(id),
            OP_SetGuildMOTD => heap(|| self.handle_set_guild_motd(id, d)).await,
            OP_GuildCreate => heap(|| self.handle_guild_create(id, d)).await,
            OP_GuildInvite => heap(|| self.handle_guild_invite(id, d)).await,
            OP_GuildInviteAccept => heap(|| self.handle_guild_invite_accept(id, d)).await,
            OP_GuildPromote => heap(|| self.handle_guild_promote(id, d)).await,
            OP_GuildDemote => heap(|| self.handle_guild_demote(id, d)).await,
            OP_GuildRemove => heap(|| self.handle_guild_remove(id, d)).await,
            OP_GuildPublicNote => heap(|| self.handle_guild_public_note(id, d)).await,
            OP_GuildDelete => heap(|| self.handle_guild_delete(id, d)).await,
            OP_GuildUpdate => heap(|| self.handle_guild_update(id, d)).await,
            _ => return None,
        }
        Some(true)
    }

    pub fn name_of(&self, id: u16) -> String {
        self.entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
            .unwrap_or_default()
    }

    /// Handle_Connect_OP_ZoneEntry
    pub(crate) async fn connect_zone_entry(&mut self, id: u16, d: &[u8]) {
        let mut tm = crate::zone_entry::StepTimer::new("OP_ZoneEntry (loop part)");
        heap(|| self.connect_zone_entry_timed(id, d, &mut tm)).await;
        tm.finish();
    }

    async fn connect_zone_entry_timed(
        &mut self,
        id: u16,
        d: &[u8],
        tm: &mut crate::zone_entry::StepTimer,
    ) {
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
        tm.step("auth");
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
            // what the old client has in a trade or parcel window is in no save, and ~Client closes its
            // container: all of it goes back here, before the new session reads
            self.trade_cancel_for(g, false).await;
            self.do_parcel_cancel(g).await;
            self.close_object_of(g).await;
            self.client_save(g, 0).await;
            self.saves_unflushed.insert(auth.charid);
            if let Some(c) = self.cl(g) {
                // the ghost's disconnect must not write 0 over world's 1 before this session reads it
                c.ingame_cleared = true;
                c.disconnect();
            }
        }
        tm.step("ghost");
        let cid = auth.charid;
        {
            let Some(c) = self.cl(id) else { return };
            c.name = char_name.clone();
            c.wid = auth.wid;
            c.account_id = auth.accid;
            c.character_id = cid;
            c.admin = auth.admin;
            // (no `c.lskey`: upstream's GetAuth takes an oLSKey it never fills in, so a client's lskey stays empty and
            // ~Client's RemoveAuth(name, lskey) never matches an auth entry (zone.cpp:1484-1507): the new entry of a
            // client that zones into this same zone survives the drop of the old one)
            c.tellsoff = auth.tellsoff;
        }
        // the saves of this character's last session must be in the tables before they are read;
        // the reads run on a task, `finish_zone_entry` goes on when they are done (zone_entry.rs)
        let unflushed = self.saves_unflushed.remove(&cid);
        tm.step("client fields");
        let job = crate::zone_entry::ZoneEntryJob {
            db: self.db.clone(),
            rules: self.rules.clone(),
            spells: self.spells.clone(),
            cid,
            accid: auth.accid,
            name: eq_db_repos::latin1_decode(&char_name),
        };
        tm.step("job clones");
        heap(|| self.start_zone_entry_reads(id, job, unflushed)).await;
        tm.step("start reads");
    }

    /// The rest of Handle_Connect_OP_ZoneEntry, from the reads on.
    pub(crate) async fn finish_zone_entry(
        &mut self,
        id: u16,
        r: crate::zone_entry::ZoneEntryReads,
    ) {
        let mut tm = crate::zone_entry::StepTimer::new("finish_zone_entry");
        heap(|| self.finish_zone_entry_timed(id, r, &mut tm)).await;
        tm.finish();
    }

    async fn finish_zone_entry_timed(
        &mut self,
        id: u16,
        r: crate::zone_entry::ZoneEntryReads,
        tm: &mut crate::zone_entry::StepTimer,
    ) {
        let crate::zone_entry::ZoneEntryReads {
            account: a,
            entry_rows,
            mut pp,
            epp,
            loaded,
            shared_plat,
            buffs,
            ptimers,
            factions,
            mail_key: (mk, mk_full),
            entitled,
            tables,
            aa_rows,
            pet,
            suspended_pet,
            inventory,
            item_rows,
            no_rent_expired,
            guild,
            tasks: task_raw,
            client_max_level,
            heroic_buckets,
            alt_currency,
            connect,
            refused,
        } = r;
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        // Fixed vs C++ (which plays on with what a failed query left empty and saves that over the
        // tables): the client is sent away before anything of it is taken in. Nothing of it is saved:
        // `client_data_loaded` stays false.
        if let Some(why) = refused {
            if let Some(c) = self.cl(id) {
                log!(
                    Error,
                    "Character [{cid}] ({}) is refused entry: {why}",
                    String::from_utf8_lossy(&c.name)
                );
                c.kick("zone entry reads failed");
            }
            return;
        }
        // DevTools Load Settings: a GM (EQ::DevTools::GM_ACCOUNT_STATUS_LEVEL) whose account turned the menu off
        // (Client::SetDevToolsEnabled) keeps it off. Only GMs read it, so the query stays off the common path.
        if let Some((admin, accid)) = self.cl(id).map(|c| (c.admin, c.account_id))
            && admin >= 150
            && self.dev_tools_disabled(accid).await
            && let Some(c) = self.cl(id)
        {
            c.dev_tools_enabled = false;
        }
        // database.RemoveTempFactions / LoadCharacterFactionValues: `combat_data::character_factions`
        if let Some(c) = self.cl(id)
            && a.found
        {
            c.account_name = a.name.clone();
            c.account_name.truncate(29);
            c.loginserver = a.ls_id.clone();
            c.loginserver.truncate(63);
            c.admin = a.status;
            c.lsaccountid = a.lsaccount_id;
            c.account_creation = a.time_creation;
            c.gmspeed = a.gmspeed;
            c.revoked = a.revoked;
            c.gm_hide_me = a.hideme;
            c.gminvul = a.invulnerable;
            c.flymode = a.flymode;
            c.tellsoff = a.hideme;
            // TotalKarma = database.GetKarma(AccountID()) (CompleteConnect)
            c.total_karma = a.karma;
        }
        for row in entry_rows {
            let (g_info, exp, illusion, lfp_val, lfg_val, first_login) = (
                row.guild,
                row.exp_enabled,
                row.illusion_block,
                row.lfp,
                row.lfg,
                row.first_login,
            );
            let guild_show = if let Some((g, rank, _)) = g_info {
                let grank = rank.map_or(0, |r| r as u8);
                self.guilds.check_permission(
                    g,
                    grank,
                    crate::guilds::GUILD_ACTION_DISPLAY_GUILD_NAME,
                )
            } else {
                false
            };
            let Some(c) = self.cl(id) else { return };
            if let Some((g, rank, opt)) = g_info {
                c.guild_id = g;
                c.guildrank = rank.map_or(0, |r| r as u8);
                c.guild_tribute_opt_in = opt.unwrap_or(false);
                c.guild_show = guild_show;
            }
            c.exp_enabled = exp;
            c.illusion_block = illusion;
            c.extra_haste = row.extra_haste;
            // kept C++ quirk: LFP/LFG only change when already set (they start false)
            if c.lfp {
                c.lfp = lfp_val != 0;
            }
            if c.lfg {
                c.lfg = lfg_val != 0;
            }
            if let Some(f) = first_login {
                c.first_login = f;
            }
            if let Some(i) = row.ingame {
                c.ingame = i;
            }
        }
        // ClearOldRecastTimestamps, SetGMInventory(true), GetInventory: built from the rows read
        tm.step("account and entry rows");
        let loaditems = self.apply_zone_in_inventory(id, inventory, item_rows).await;
        tm.step("inventory build");
        if let Some(sp) = shared_plat {
            pp.platinum_shared = sp;
        }
        let hooks = self.hooks.clone();
        hooks.character_loaded(self, id, cid, &mut pp).await;
        let (currency_loaded, binds_loaded) = tables;
        tm.step("character_loaded hook");
        self.zone_in_no_rent.insert(id, no_rent_expired);
        // a guild this zone has not heard of yet comes with the reads (CompleteConnect would read it)
        if let Some((g, Some(guild))) = guild
            && !self.guilds.guild_exists(g)
        {
            self.guilds.insert_guild(g, guild);
        }
        let client_max_level = if self.rules.b("Character:PerCharacterQglobalMaxLevel") {
            let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
            crate::zone_entry::char_max_level_from_qglobal(&self.db, cid, zone_id).await
        } else {
            client_max_level
        };
        if let Some(c) = self.cl(id) {
            c.client_max_level = client_max_level;
            c.heroic_buckets = heroic_buckets
                .into_iter()
                .filter_map(|(k, v)| Some((k, v.trim().parse::<f32>().ok()?)))
                .collect();
        }
        // LoadClientTaskState (Handle_Connect_OP_ZoneEntry): before the zone-in events can assign tasks
        // what complete_connect reads (zone flags, disciplines, group, guild tribute), read on the same task
        if let Some(c) = connect {
            self.zone_in_connect.insert(id, c);
        }
        if let Some(Ok(raw)) = task_raw {
            // Fixed vs C++: when the task definitions could not be loaded at boot, every task of the
            // character would be one that "no longer exists" and its rows deleted. The load is tried
            // again; while it fails the character has no tasks in this zone and its rows stay
            // (`build_client_state`).
            if self.tasks.unread {
                let _ = self.load_tasks().await;
            }
            let mut cts = crate::tasks::ClientTaskState::new();
            let remove = self.tasks.build_client_state(raw, &mut cts);
            if let Some(c) = self.cl(id) {
                c.tasks = cts;
                self.zone_in_tasks.insert(id);
            }
            if !remove.is_empty() {
                self.writer
                    .submit(cid, move |db| {
                        let remove = remove.clone();
                        async move {
                            crate::task_manager::TaskManager::queued_delete_client_tasks(
                                &db, cid, &remove,
                            )
                            .await;
                        }
                    })
                    .await;
            }
        }
        let safe = self.safe_point();
        let (zone_id, instance_id, pvpzone) = self
            .zone
            .as_ref()
            .map_or((0, 0, false), |z| (z.zone_id, z.instance_id, z.pvpzone));
        let rules = self.rules.clone();
        let spell_records = self.spells.records;
        let Some(c) = self.cl(id) else { return };
        // (`character_data.ingame` as it was read, true at a login only: the restored pet's taunt button)
        let ingame = c.ingame;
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
        log!(
            Zoning,
            "Zone-in of [{}]: row x [{x}] y [{y}] z [{z}], profile x [{}] y [{}] z [{}] heading [{}], zone [{zone_id}] instance [{instance_id}]",
            String::from_utf8_lossy(&pod::cstr(&pp.name)),
            { pp.x },
            { pp.y },
            { pp.z },
            { pp.heading }
        );
        c.mob.from_pp(&pp);
        c.position = [pp.x, pp.y, pp.z, pp.heading];
        // (no rewind point yet: upstream's m_RewindLocation is the zero vector until the first OP_ClientUpdate, which moves
        // it to that update's position, so a zone cancel before the first step sends the client there, not to the spawn)
        // Client::InitInnates (after the class and race are known)
        let mut innates = [0u32; 25];
        crate::innates::init_innates(&mut innates, c.race, c.class_);
        pp.InnateSkills = innates;
        if !c.is_in_a_guild() {
            pp.guild_id = crate::client::GUILD_NONE;
            pp.guildrank = 0;
        } else {
            pp.guild_id = c.guild_id;
            pp.guildrank = c.guildrank;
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
            // EQ::expansions::ConvertClientVersionToExpansionsMask(RoF2)
            0x7_FFFF
        } else {
            rules.i("World:ExpansionSettings") as u32
        };
        // LoadAlternateAdvancement
        let admin = self.cl(id).map_or(0, |c| c.admin);
        let (aa_state, _) = self
            .load_alternate_advancement(id, &mut pp, admin, Some(aa_rows))
            .await;
        // bot settings are out of scope; the key ring is read when asked (items_small.rs), the group
        // in `client_connect_group`.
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
        let hooks = self.hooks.clone();
        let mut extra_aa: Vec<eq_rof2::structs::emu::AA_Array> = if hooks.send_extra_aa() {
            aa_state
                .overflow
                .iter()
                .map(|&(aa, value, charges)| {
                    let mut a: eq_rof2::structs::emu::AA_Array = eq_rof2::pod::zeroed();
                    (a.AA, a.value, a.charges) = (aa, value, charges);
                    a
                })
                .collect()
        } else {
            Vec::new()
        };
        hooks
            .before_profile_send(self, id, &mut pp, &mut extra_aa)
            .await;
        let mut buffs = buffs;
        self.find_buff_casters(&mut buffs);
        let Some(c) = self.cl(id) else { return };
        c.buffs = buffs;
        c.ptimers = ptimers;
        c.aa = aa_state;
        c.class_mask =
            crate::aa::stored_class_mask(hooks.class_mask(id, pp.class_ as u8), pp.class_ as u8);
        c.pp = pp;
        // Deviation: the character's GM flag counts only with GM status on the account (upstream trusts the
        // flag); the cleared flag is saved with the character
        if c.admin < crate::chat::STATUS_QUEST_TROUPE {
            c.pp.gm = 0;
        }
        c.current_hp = i64::from(c.pp.cur_hp);
        c.restore_spell_recasts(unix_now() as u32);
        c.epp = epp;
        c.combat.factions = factions;
        c.extra_aa = extra_aa;

        self.prime_zone_in_vitals(id);
        // CalcSpellBonuses reads the buffs LoadBuffs filled: the buff bonuses come first
        self.recalculate_buffs(id);
        // CalcBonuses' CalcAABonuses: an owned SpellEffect::ForageSkill rank gives a client without Forage one
        // point (Mob::ApplyAABonuses), before the profile is sent
        self.grant_forage_skill(id).await;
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
            c.pp.cur_hp = c.max_hp as u32;
            c.pp.mana = c.max_mana as u32;
            c.pp.endurance = c.max_end as u32;
        }
        if c.pp.cur_hp == 0 {
            c.pp.cur_hp = c.max_hp as u32;
        }
        // OP_PlayerProfile
        let ppb = pod::to_vec(&*c.pp);
        let (saved_hp, saved_mana, saved_end) = (
            i64::from(c.pp.cur_hp),
            i64::from(c.pp.mana),
            i64::from(c.pp.endurance),
        );
        c.set_hp(saved_hp);
        c.mana = saved_mana; // Mob::SetMana: not clamped until the next tic
        c.set_endurance(saved_end);
        c.queue(OP_PlayerProfile, ppb);
        self.recalculate_buffs(id);
        // Load Pet (NPC:PetZoneWithOwner) and the suspended minion: `restore_pet`
        tm.step("profile, buffs, bonuses");
        self.restore_pet(id, pet, Some(suspended_pet), ingame).await;
        tm.step("restore pet");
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
        // SendZonePVPUpdates (no corpses here)
        self.send_zone_pvp_updates();
        tm.step("zone spawns");
        let tod = self
            .zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(unix_now()))
            .unwrap_or(pod::zeroed());
        let weather = self.zone.as_ref().map_or(0, |z| z.zone_weather);
        let Some(c) = self.cl(id) else { return };
        c.queue(OP_TimeOfDay, pod::to_vec(&tod));
        heap(|| self.tribute_zone_in(id)).await;
        heap(|| self.alt_currency_zone_in(id, alt_currency)).await;
        let Some(c) = self.cl(id) else { return };
        // SetGMInventory(pp.gm) (CalcBonuses ran above), then the inventory
        // packets; none when GetInventory found no rows ("Don't load if a length error occurs")
        let gm = c.get_gm();
        c.items.inv.set_gm_inventory(gm);
        if loaditems {
            self.send_zone_in_inventory(id).await;
            self.refresh_worn_fx(id);
            heap(|| self.apply_weapons_stance(id)).await;
            tm.step("tribute, alt currency and inventory packets");
        }
        // the safe return of this zone's dynamic zone is kept for the character; any other zone clears it
        let safe = self.dz_safe_return_here();
        let here = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id));
        self.writer
            .submit(cid, move |db| async move {
                db.set_instance_safe_return(cid, here, safe).await
            })
            .await;
        let max = self.wanted_max_xtargets(id);
        let Some(c) = self.cl(id) else { return };
        c.xt.max = max;
        // OP_XTargetResponse (UF and later): max xtargets, then 0
        let mut x = u32::from(max).to_le_bytes().to_vec();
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
    pub(crate) async fn connect_client_ready(&mut self, id: u16) {
        let spawned = {
            let Some(c) = self.cl(id) else { return };
            c.conn_state = ConnState::ClientReadyReceived;
            c.spawned
        };
        if !spawned {
            self.send_zone_in_packets(id);
        }
        self.complete_connect(id).await;
        // SendHPUpdate: the client's HP, mana and endurance cells and the targeters' bars
        let health = self.cl(id).and_then(|c| c.send_hp_update(false));
        self.send_health_to_targeters(id, health);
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
        // AA stats, OP_ExpUpdate and the AA timers
        if self.cl(id).is_some_and(|c| c.level >= 51) {
            self.send_aa_stats(id);
        }
        self.send_exp_update(id);

        // SendAlternateAdvancementTimers (after the experience bar)
        self.send_aa_timers(id);
        let Some(c) = self.cl(id) else { return };
        let mut zsn: ZoneInSendName_Struct = pod::zeroed();
        strcpy(&mut zsn.name, &pod::cstr(&c.pp.name));
        strcpy(&mut zsn.name2, &pod::cstr(&c.pp.name));
        zsn.unknown0 = 0x0A;
        c.queue(OP_RaidUpdate, pod::to_vec(&zsn));
        // guild members/URL/channel/LFGuild and SendGuildMOTD: `send_guild_zone_in_packets`, from `complete_connect`
    }

    /// `EntityList::SendUntargetable(client)`: every untargetable NPC tells the client so (Mob::SendTargetable)
    pub(crate) fn send_untargetable(&mut self, id: u16) {
        let off: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(nid, n)| **nid != id && !n.targetable)
            .map(|(nid, _)| *nid)
            .collect();
        let Some(c) = self.cl(id) else { return };
        for nid in off {
            let mut b = u32::from(nid).to_le_bytes().to_vec();
            b.extend(0u32.to_le_bytes());
            c.queue_connected(OP_Untargetable, b);
        }
    }

    /// `EntityList::SendZoneAppearance` (entity.cpp:4763-4768): of every other NPC or client, the animation if it
    /// does not stand, and the size if it is not its base size (an NPC's `npc_types.size`, a client's 0), as
    /// OP_SpawnAppearance (RoF2: OP_ChangeSize).
    pub(crate) fn send_zone_appearance(&mut self, id: u16) {
        let npcs = self.entity.npcs.iter().map(|(&i, n)| {
            let size = (n.size != n.npc_type.size).then_some(n.size);
            (i, n.appearance, size)
        });
        let clients = self.entity.clients.iter().map(|(&i, c)| {
            let size = (c.size != 0.0).then_some(c.size);
            (i, c.combat.appearance, size)
        });
        let mobs: Vec<(u16, u8, Option<f32>)> = npcs.chain(clients).filter(|m| m.0 != id).collect();
        let Some(c) = self.cl(id) else { return };
        for (mob, appearance, size) in mobs {
            let anim = (appearance != crate::npc::EA_STANDING)
                .then(|| (14, crate::npc::appearance_value(appearance)));
            // AppearanceType::Animation 14, AppearanceType::Size 29
            for (typ, parameter) in anim.into_iter().chain(size.map(|s| (29, s as u32))) {
                let mut sa: SpawnAppearance_Struct = pod::zeroed();
                (sa.spawn_id, sa.r#type, sa.parameter) = (mob, typ, parameter);
                c.queue_connected(OP_SpawnAppearance, pod::to_vec(&sa));
            }
        }
    }

    /// EntityList::SendZoneSpawnsBulk: every spawned mob (clients and NPCs, in entity id order),
    /// up to 100 per OP_ZoneSpawns; far ones (and illusion-race clients) as OP_NewSpawn later.
    pub(crate) fn send_zone_spawns_bulk(&mut self, id: u16) {
        let Some(me) = self.entity.clients.get(&id) else {
            return;
        };
        let (pos, admin, my_class) = (me.position, me.admin, me.class_);
        let max =
            100.min(self.entity.clients.len() + self.entity.npcs.len() + self.entity.corpses.len());
        let cross = self.rules.b("Character:AllowCrossClassTrainers");
        let mut bulk: Vec<u8> = vec![];
        let mut n = 0;
        let mut delayed: Vec<Vec<u8>> = vec![];
        let mut full: Vec<Vec<u8>> = vec![];
        let mut armor: Vec<u16> = vec![];
        // mob_list is a std::unordered_map in the C++ (implementation-defined order); this walks
        // the ids in order (see PORTING_STATUS.md)
        let mut ids: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.entity.npcs.keys())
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
            } else if let Some(npc) = self.entity.npcs.get(&sid) {
                // an Aura spawns for the clients it is meant for (aura.rs process_spawns)
                if npc.id == 0 || !npc.spawned || npc.aura.is_some() {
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
            armor.push(sid);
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
        // spawn->SendArmorAppearance(client), after the spawns it belongs to
        for sid in armor {
            self.send_armor_appearance(sid, Some(id));
        }
    }

    /// Client::CompleteConnect (the parts this port has, in order).
    /// Client::SendZoneInPackets: the experience bar (OP_ExpUpdate, 330 steps)
    fn send_exp_update(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let (f, r) = (self.rules.f(), self.rules.formula_rules());
        let (next, this) = (
            f.exp_for_level(&m, r, u16::from(c.level) + 1),
            f.exp_for_level(&m, r, u16::from(c.level)),
        );
        // the C++ guards the divide by zero and the error value of GetEXPForLevel
        if next != this && next != u32::MAX && this != u32::MAX {
            // client.cpp:849: float arithmetic, so a character below the base experience of its level (a level set
            // by hand) has a negative bar; the unsigned subtraction made it a huge positive one
            let bar = (c.pp.exp as f32 - this as f32) / (next as f32 - this as f32);
            let mut b = ((330.0f32 * bar) as u32).to_le_bytes().to_vec();
            b.extend(0u32.to_le_bytes());
            if let Some(c) = self.cl(id) {
                c.queue(OP_ExpUpdate, b);
            }
        }
    }

    /// `Mob::SendWearChangeAndLighting(LastTexture)`: a wear change for each texture slot, then the active light
    /// (`Mob::UpdateActiveLight`: a player's brightest worn light, an NPC's own) as AppearanceType::Light
    pub(crate) fn send_wear_change_and_lighting(&mut self, id: u16) {
        for slot in 0..=8 {
            self.send_wear_change(id, slot);
        }
        let light = if let Some(c) = self.entity.clients.get(&id) {
            c.items.inv.find_brightest_light_type()
        } else if let Some(n) = self.entity.npcs.get(&id) {
            n.active_light()
        } else {
            return;
        };
        // AppearanceType::Light
        self.send_appearance(id, 5, u32::from(light), true);
    }

    /// Mob::MakeBuffsPacket(for_target = false) for a client: OP_BuffCreate with every buff
    pub(crate) fn send_buffs_packet(&mut self, id: u16) {
        if let Some(b) = self.make_buffs_packet(id, false)
            && let Some(c) = self.cl(id)
        {
            c.queue(OP_BuffCreate, b);
        }
    }

    /// Mob::SendBuffsToClient: the buff list of `mob` (any mob) to the client `to`, as the target window takes it
    /// (`MakeBuffsPacket()` is `for_target`: an OP_TargetBuffs)
    pub(crate) fn send_mob_buffs_to(&mut self, mob: u16, to: u16) {
        if let Some(b) = self.make_buffs_packet(mob, true)
            && let Some(c) = self.cl(to)
        {
            c.queue(eq_rof2::ops::OP_TargetBuffs, b);
        }
    }

    /// `Client::SendBuffNumHitPacket`: a one-entry OP_BuffCreate with the hits left of the client's buff in `slot`
    pub(crate) fn send_buff_num_hit_packet(&mut self, id: u16, slot: usize) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some(Some(b)) = c.buffs.slots.get(slot) else {
            return;
        };
        let mut e: eq_rof2::structs::emu::BuffIconEntry_Struct = eq_rof2::pod::zeroed();
        e.buff_slot = slot as u32;
        e.spell_id = u32::from(b.row.spell_id);
        e.tics_remaining = b.row.ticsremaining;
        e.num_hits = b.row.numhits;
        strn0cpy(&mut e.caster, b.row.caster_name.as_bytes());
        let mut h: eq_rof2::structs::emu::BuffIcon_Struct = eq_rof2::pod::zeroed();
        h.entity_id = u32::from(id);
        h.count = 1;
        h.all_buffs = 0;
        h.tic_timer = c.tic_timer.remaining() as i32;
        h.name_lengths = b.row.caster_name.len().min(63) as i32;
        let mut p = eq_rof2::pod::bytes(&h).to_vec();
        p.extend_from_slice(eq_rof2::pod::bytes(&e));
        c.queue(OP_BuffCreate, p);
    }

    /// Mob::MakeBuffsPacket: the body of OP_BuffCreate (`for_target` false: every slot, type 0) or of OP_TargetBuffs
    /// (`for_target`: the buff slots only, no song window, type 5 for a client and 7 for the rest) for a client or an NPC
    pub(crate) fn make_buffs_packet(&self, id: u16, for_target: bool) -> Option<Vec<u8>> {
        let m = self.entity.mob_ref(id)?;
        // GetMaxBuffSlots: a client's long buffs, an NPC's MaxBuffSlotsNPC
        let is_npc = self.entity.npcs.contains_key(&id);
        let max_slots = if for_target {
            if is_npc {
                crate::buffs::NpcSlots::of(&self.rules).buff
            } else {
                crate::buffs::LONG_SLOTS
            }
        } else {
            usize::MAX
        };
        let names: Vec<Vec<u8>> = self
            .entity
            .clients
            .values()
            .map(|c| c.name.clone())
            .collect();
        let mut entries = vec![];
        let mut name_lengths = 0i32;
        for (slot, b) in m.buffs.slots.iter().enumerate().take(max_slots) {
            let Some(b) = b else { continue };
            if !self.spells.is_valid(u32::from(b.row.spell_id)) {
                continue;
            }
            let mut e: eq_rof2::structs::emu::BuffIconEntry_Struct = eq_rof2::pod::zeroed();
            e.buff_slot = slot as u32;
            e.spell_id = u32::from(b.row.spell_id);
            e.tics_remaining = b.row.ticsremaining;
            e.num_hits = b.row.numhits;
            // the caster's name when the caster is in the zone
            if names
                .iter()
                .any(|n| n.as_slice() == b.row.caster_name.as_bytes())
            {
                strn0cpy(&mut e.caster, b.row.caster_name.as_bytes());
                name_lengths += b.row.caster_name.len() as i32;
            }
            entries.push(e);
        }
        let mut h: eq_rof2::structs::emu::BuffIcon_Struct = eq_rof2::pod::zeroed();
        h.entity_id = u32::from(id);
        h.count = entries.len() as u16;
        h.all_buffs = 1;
        h.tic_timer = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.tic_timer.remaining() as i32);
        h.r#type = match (for_target, is_npc) {
            (false, _) => 0,
            (true, false) => 5,
            (true, true) => 7,
        };
        h.name_lengths = name_lengths;
        let mut b = eq_rof2::pod::bytes(&h).to_vec();
        for e in &entries {
            b.extend_from_slice(eq_rof2::pod::bytes(e));
        }
        Some(b)
    }

    /// ZoneDatabase::LoadCharacterDisciplines: the learned disciplines, then OP_DisciplineUpdate
    async fn load_character_disciplines(&mut self, id: u16) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let rows = match self.zone_in_connect.get_mut(&id) {
            Some(c) => std::mem::replace(&mut c.disciplines, Ok(vec![])),
            None => {
                async {
                    let mut conn = self.db.conn().await.map_err(|e| e.to_string())?;
                    self.db
                        .repo::<eq_db_repos::tables::character_disciplines::CharacterDisciplines>()
                        .get_where(&mut conn, &format!("`id` = {cid}"))
                        .await
                        .map_err(|e| e.to_string())
                }
                .await
            }
        };
        let Ok(rows) = rows else { return };
        // zonedb.cpp:703: a character with no discipline row is left as it is, and nothing is sent
        if rows.is_empty() {
            return;
        }
        let valid: Vec<(usize, u32)> = rows
            .iter()
            .filter(|e| self.spells.is_valid(u32::from(e.disc_id)) && usize::from(e.slot_id) < 100)
            .map(|e| (usize::from(e.slot_id), u32::from(e.disc_id)))
            .collect();
        let Some(c) = self.cl(id) else { return };
        let mut d = c.pp.disciplines;
        d.values = [0; 100];
        for (slot, disc) in valid {
            d.values[slot] = disc;
        }
        c.pp.disciplines = d;
        c.queue(OP_DisciplineUpdate, pod::to_vec(&d));
    }

    pub(crate) async fn complete_connect(&mut self, id: u16) {
        let hooks = self.hooks.clone();
        hooks.complete_connect(self, id).await;
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // account kill counters: not ported (only written back when they change)
        self.client_update_who(id, 0);
        // after the client list update: world routes its answer by the zone it has for the character
        self.adventure_zone_in(id);
        let t = self.loop_stats.is_some().then(std::time::Instant::now);
        let flags = match self.zone_in_connect.get_mut(&id) {
            Some(c) => std::mem::take(&mut c.zone_flags),
            None => self.db.zone_flags(cid).await,
        };
        self.phase("cc: zone flags", t);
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
        let t = self.loop_stats.is_some().then(std::time::Instant::now);
        self.entering_messages(id).await;
        self.phase("cc: entering messages", t);
        self.send_discipline_timers(id);
        // CompleteConnect: LoadClientTaskState (and the task windows it sends) comes before the EVENT_ENTER_ZONE scripts, so a task
        // they assign (a new character's first one) is sent once, by AssignTask, and not again with the list
        if self.rules.b("TaskSystem:EnableTaskSystem") {
            let t = self.loop_stats.is_some().then(std::time::Instant::now);
            let mut cts = crate::tasks::ClientTaskState::new();
            // the state was built at zone entry (zone_entry.rs); a client that got here another way loads it now
            if !self.zone_in_tasks.remove(&id)
                && self
                    .tasks
                    .load_client_state(
                        &self.db,
                        cid,
                        &mut cts,
                        self.rules.b("TaskSystem:RecordCompletedTasks"),
                    )
                    .await
                    .is_ok()
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.tasks = cts;
            }
            self.phase("cc: tasks", t);
            self.load_exp_modifier(id).await;
            self.load_client_shared_completed_tasks(id).await;
            self.load_shared_task_state(id).await;
            self.phase("cc: shared task", t);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                self.tasks.send_active_tasks_to_client(c);
                self.tasks.send_completed_tasks_to_client(c);
            }
        }
        // the C++ has the group and raid before EVENT_ENTER_ZONE (client_packet.cpp:590 and :1622, event at :781),
        // so a script there (create_expedition) sees the party
        let t = self.loop_stats.is_some().then(std::time::Instant::now);
        self.client_connect_group(id).await;
        self.phase("cc: group", t);
        // client_packet.cpp:1643: the owner's grouped bots zone in with it
        if self.rules.b("Bots:Enabled") {
            self.client_load_bot_settings(id).await;
            self.bot_load_and_spawn_zoned(id).await;
        }
        let t = self.loop_stats.is_some().then(std::time::Instant::now);
        self.client_connect_raid(id).await;
        self.phase("cc: raid", t);
        // EVENT_ENTER_ZONE of the player scripts
        self.quest_event_player(crate::quest::Event::EnterZone, id, "");
        // EVENT_ENTER_ZONE of the zone script
        self.quest_event_zone(
            crate::quest::Event::EnterZone,
            "",
            0,
            eq_quest_lua::ZoneArgs {
                other: Some(eq_quest_lua::EntRef::client(u32::from(id))),
                ..Default::default()
            },
        );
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
        // SendMobPositions (after EVENT_ENTER_ZONE)
        self.send_mob_positions(id);
        self.send_instance_expiry_notice(id).await;
        self.dz_client_connect(id).await;
        self.send_pet_buff_window_to(id);
        let t = self.loop_stats.is_some().then(std::time::Instant::now);
        let ingame = self.cl(id).is_some_and(|c| c.ingame);
        self.send_guild_zone_in_packets(id, ingame).await;
        self.phase("cc: guild", t);
        // EntityList::SendZoneAppearance: animations and sizes
        self.send_zone_appearance(id);
        // EntityList::SendNimbusEffects: the particle effects (up to 3) of every other mob that has some
        let nimbus: Vec<(u16, [u32; 3])> = self
            .entity
            .npcs
            .iter()
            .map(|(&i, n)| (i, n.combat.nimbus))
            .chain(
                self.entity
                    .clients
                    .iter()
                    .map(|(&i, c)| (i, c.combat.nimbus)),
            )
            .filter(|&(i, n)| i != id && n != [0; 3])
            .collect();
        if let Some(c) = self.cl(id) {
            for (mob, effects) in nimbus {
                for (slot, effect) in effects.into_iter().enumerate() {
                    if effect == 0 {
                        continue;
                    }
                    // SendSpellEffect(effect, 1000 / 2000 / 3000, 0, 1, 3000, false, c)
                    let mut b = Vec::with_capacity(28);
                    for v in [
                        effect,
                        u32::from(mob),
                        u32::from(mob),
                        1000 * (slot as u32 + 1),
                        0,
                        3000,
                    ] {
                        b.extend(v.to_le_bytes());
                    }
                    b.extend([1, 1, 0, 0]);
                    c.queue_connected(OP_SpellEffect, b);
                }
            }
        }
        self.send_untargetable(id);
        // EntityList::SendAppearanceEffects: the saved appearance effects of every other mob, five to a
        // packet (Mob::SendSavedAppearanceEffects). Fixed vs C++: the effects are not saved a second time
        // (upstream's SendAppearanceEffect adds them to the mob's list again for every client that zones in)
        let saved: Vec<(u16, [(i32, i32); 20])> = self
            .entity
            .npcs
            .iter()
            .map(|(&i, n)| (i, n.mob.appearance_effects))
            .chain(
                self.entity
                    .clients
                    .iter()
                    .map(|(&i, c)| (i, c.mob.appearance_effects)),
            )
            .filter(|&(i, e)| i != id && e[0].0 != 0)
            .collect();
        if let Some(c) = self.cl(id) {
            for (mob, effects) in saved {
                for group in effects.chunks(5).filter(|g| g[0].0 != 0) {
                    // LevelAppearance_Struct: spawn_id, then (parm, slot, ground) five times
                    let mut p = [0u32; 16];
                    p[0] = u32::from(mob);
                    for (k, &(effect, slot)) in group.iter().enumerate() {
                        p[1 + 3 * k] = effect as u32;
                        p[2 + 3 * k] = slot as u32;
                    }
                    c.queue(
                        OP_LevelAppearance,
                        p.iter().flat_map(|v| v.to_le_bytes()).collect(),
                    );
                }
            }
        }
        self.send_illusion_wear_changes(id);
        // Mob::SendWearChangeAndLighting(LastTexture) of the client and of its pet
        for who in std::iter::once(id).chain(self.pet_of(id)) {
            self.send_wear_change_and_lighting(who);
        }
        if let Some(c) = self.cl(id) {
            c.conn_state = ConnState::ClientConnectFinished;
        }
        // EntityList::RefreshClientXTargets: players who had this one in a slot by name
        self.xtarget_refresh_client(id);
        if let Some(w) = self.zone.as_ref().map(|z| z.weather_packet())
            && let Some(c) = self.cl(id)
        {
            c.queue(OP_Weather, w);
        }
        // every entry, not only a login: a late save of the zone left behind is dropped by it
        // (`entered_a_zone_since`)
        let at = eq_db_repos::now() as u32;
        self.writer
            .submit(
                cid,
                move |db| async move { db.set_last_login(cid, at).await },
            )
            .await;
        let ingame = self.cl(id).is_some_and(|c| c.ingame);
        if ingame {
            // EVENT_CONNECT: "last login, seconds since it, first login"
            if let Some(c) = self.entity.clients.get(&id) {
                let (last, first) = (c.pp.lastlogin, c.first_login == 0);
                let data = format!(
                    "{last} {} {}",
                    crate::unix_now().saturating_sub(i64::from(last)),
                    u8::from(first)
                );
                self.pe_empty(id, crate::player_events::kind::WENT_ONLINE);
                self.quest_event_player(crate::quest::Event::Connect, id, &data);
            }
            let t = self.loop_stats.is_some().then(std::time::Instant::now);
            // UpdateLoginTimes, and the trader and buyer rows of a first login: queued with the character's saves
            self.writer
                .submit(cid, move |db| async move {
                    db.update_login_times(cid, at).await
                })
                .await;
            self.phase("cc: login times", t);
            // InvokeChangePetName(false): a character with a pet rename to spend is reminded
            if !self.rules.b("Pets:AlwaysAllowPetRename") {
                self.invoke_change_pet_name(id, false).await;
            }
            // InvokeChangeNameWindow(false): the same for a character name change
            if !self.rules.b("Character:AlwaysAllowNameChange") {
                self.invoke_change_name_window(id, false).await;
            }
        }
        if let Some(c) = self.cl(id) {
            // client_data_loaded: Save() writes from now on
            c.client_data_loaded = true;
        }
        // CalcItemScale, DoItemEnterZone
        self.calc_item_scale(id);
        self.do_item_enter_zone(id);
        if self
            .zone
            .as_ref()
            .is_some_and(|z| z.zone_id == crate::guild_bank::GUILDHALL)
        {
            self.send_guild_bank(id).await;
        }
        // RoF2 is newer than SoD: EntityList::SendFindableNPCList
        self.send_findable_npc_list(id);
        // the buffs are reapplied: a persistent illusion is applied again (Client::CompleteConnect). The buff's caster is the
        // client of its `caster_name` (LoadBuffs, zonedb.cpp:2984-2995), which an illusion of its own wearer needs to stay persistent.
        // shortcut: the illusion comes before every nimbus; the C++ does each buff's nimbus then its effects, in slot order.
        // Only a client whose own buff is also a nimbus one would show the order, so port it with the nimbus loop if it matters.
        if !self.cl(id).is_some_and(|c| c.illusion_block) {
            let again: Vec<(u16, u16, usize)> =
                self.entity.mob_ref(id).map_or_else(Vec::new, |m| {
                    m.buffs
                        .slots
                        .iter()
                        .enumerate()
                        .filter_map(|(i, b)| {
                            b.as_ref().filter(|b| b.row.persistent != 0).map(|b| {
                                let caster = if b.caster != 0 {
                                    b.caster
                                } else {
                                    self.client_by_name_ci(&b.row.caster_name).unwrap_or(0)
                                };
                                (b.row.spell_id, caster, i)
                            })
                        })
                        .collect()
                });
            for (spell, caster, slot) in again {
                let Some(sp) = self.spells.get(spell) else {
                    continue;
                };
                let effects: Vec<(i32, i32, i32)> = (0..12)
                    .filter(|&i| sp.formula.effect_id[i] == crate::spell_illusion::SE_ILLUSION)
                    .map(|i| {
                        (
                            sp.formula.base_value[i],
                            sp.limit_value[i],
                            sp.formula.max_value[i],
                        )
                    })
                    .collect();
                for e in effects {
                    self.apply_spell_effect_illusion(spell, caster, id, slot as i32, e);
                }
            }
        }
        // the buffs are reapplied: each one's nimbus is shown again
        let buffs: Vec<u16> = self.entity.mob_ref(id).map_or_else(Vec::new, |m| {
            m.buffs
                .slots
                .iter()
                .flatten()
                .map(|b| b.row.spell_id)
                .collect()
        });
        for spell in buffs {
            self.send_spell_nimbus(id, spell);
        }
        // the buffs are reapplied: a mount buff summons its horse again
        self.restore_mount_buffs(id).await;
        self.restore_levitate_buffs(id);
        // Handle_Connect_OP_ClientReady: RoF2 sees what is in the mailbox
        if self.rules.b("Parcel:EnableParcelMerchants") {
            let t = self.loop_stats.is_some().then(std::time::Instant::now);
            self.send_parcel_status(id).await;
            self.phase("cc: parcels", t);
        }
        // MakeBuffsPacket(false): the whole buff list
        self.send_buffs_packet(id);
        self.load_auras(id).await;
        // LoadCharacterDisciplines
        let t = self.loop_stats.is_some().then(std::time::Instant::now);
        self.load_character_disciplines(id).await;
        self.phase("cc: disciplines", t);
        // the last reader of the prefetched reads
        self.zone_in_connect.remove(&id);
        // alternate currency and adventures went out in `finish_zone_entry`, guilds and dynamic zones above
        // worldserver.RequestTellQueue(GetName())
        let mut rq = [0i8; 64];
        if let Some(c) = self.cl(id) {
            strn0cpy(&mut rq, &c.name);
        }
        self.world.send(OP_REQUEST_TELL_QUEUE, pod::bytes(&rq));
        self.record_stats(id).await;
        self.auto_grant_aa_points(id);
        // a sharded zone offers its shards (the menu stays quiet in any other zone)
        if !self.rules.b("Zone:ZoneShardQuestMenuOnly") {
            self.show_zone_shard_menu(id).await;
        }
        // set initial position for mob tracking
        self.init_last_seen(id);
        if !self.can_enter_zone(id, "", -1) {
            log!(
                Info,
                "Kicking character [{}] from zone, not allowed here (missing requirements)",
                self.name_of(id)
            );
            self.go_to_bind(id);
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

impl Server {
    /// `member_list`: at a zone-in only for a login (client_packet.cpp:885), always for a new or joining member
    pub async fn send_guild_zone_in_packets(&mut self, id: u16, member_list: bool) {
        let Some((char_id, guild_id, c_name, in_guild)) = self.cl(id).map(|c| {
            (
                c.character_id,
                c.guild_id,
                c.name.clone(),
                c.is_in_a_guild(),
            )
        }) else {
            return;
        };

        // a guild this zone has not heard of yet (made in another zone) is read from the database
        if in_guild && !self.guilds.guild_exists(guild_id) {
            self.guilds.refresh_guild(&self.db, guild_id).await;
        }
        // 1. Send OP_GuildMOTD (always, even if not in a guild)
        let motd = self.guilds.make_guild_motd(guild_id, &c_name);
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildMOTD, motd);
        }

        if in_guild {
            // Update DB member online
            self.queue_member_online(char_id, true).await;

            // Notify world server that this guild member is in this zone
            let zid = self.zone.as_ref().map_or(0, |z| z.zone_id as u16);
            crate::guilds::GuildManager::send_member_update_to_world(
                &self.world,
                &c_name,
                guild_id,
                zid,
                crate::unix_now() as u32,
            );

            // Send OP_GuildsList
            let list = self.guilds.make_guild_list();
            if let Some(c) = self.cl(id) {
                c.queue(OP_GuildsList, list);
            }

            // Send OP_GuildMemberList
            let name_str = String::from_utf8_lossy(&c_name).to_string();
            // no flush: a member list a few ms behind the other characters' saves is what the C++ can show too
            if !member_list {
                // a zone change: no list
            } else if self.writer.is_sync() || self.db.pool.is_none() {
                if let Some(buf) =
                    crate::guilds::GuildManager::make_guild_members(&self.db, guild_id, &name_str)
                        .await
                    && let Some(c) = self.cl(id)
                {
                    c.queue(OP_GuildMemberList, buf);
                }
            } else {
                // the list is read for the whole guild: on a task, the client gets it when it is built
                let (db, events) = (self.db.clone(), self.events.clone());
                tokio::spawn(async move {
                    // This character's own online flag goes into the table here, not by waiting for the write
                    // queued above: that one sits behind the saves of the other characters of its shard (the soak
                    // waited 0.3 s on average, more than a second at worst, for it). It writes the same value later.
                    let _ = db
                        .raw(&format!(
                            "UPDATE {} SET `online` = 1 WHERE `char_id` = {char_id}",
                            db.t("guild_members")
                        ))
                        .await;
                    if let Some(buf) =
                        crate::guilds::GuildManager::make_guild_members(&db, guild_id, &name_str)
                            .await
                    {
                        crate::late_packet(&events, id, char_id, OP_GuildMemberList, buf);
                    }
                });
            }

            // Request online guild members from world
            crate::guilds::GuildManager::request_online_guild_members(
                &self.world,
                char_id,
                guild_id,
            );

            // Send rank permissions & rank names
            let rank_pkts = self.guilds.make_guild_ranks_packets(guild_id, &c_name);
            let name_pkts = self.guilds.make_guild_rank_names_packets(guild_id);
            if let Some(c) = self.cl(id) {
                for (op, pkt) in rank_pkts {
                    c.queue(op, pkt);
                }
                for (op, pkt) in name_pkts {
                    c.queue(op, pkt);
                }
            }

            // Send URL and Channel if set
            if let Some(g) = self.guilds.get_guild(guild_id) {
                let url = g.url.clone();
                let channel = g.channel.clone();
                if let Some(c) = self.cl(id) {
                    if !url.is_empty() {
                        let mut pkt: crate::guilds::GuildUpdateURLAndChannel_Struct =
                            crate::pod::zeroed();
                        pkt.action = crate::guilds::GUILD_UPDATE_URL;
                        crate::pod::strcpy(&mut pkt.text, url.as_bytes());
                        c.queue(OP_GuildUpdate, crate::pod::to_vec(&pkt));
                    }
                    if !channel.is_empty() {
                        let mut pkt: crate::guilds::GuildUpdateURLAndChannel_Struct =
                            crate::pod::zeroed();
                        pkt.action = crate::guilds::GUILD_UPDATE_CHANNEL;
                        crate::pod::strcpy(&mut pkt.text, channel.as_bytes());
                        c.queue(OP_GuildUpdate, crate::pod::to_vec(&pkt));
                    }
                }
            }
            self.guild_tribute_zone_in(id).await;
        }
        self.send_lfguild_status(id);
    }

    pub fn handle_get_guilds_list(&mut self, id: u16) {
        let list = self.guilds.make_guild_list();
        if let Some(c) = self.cl(id) {
            c.queue(OP_GuildsList, list);
        }
    }

    pub fn handle_get_guild_motd(&mut self, id: u16) {
        let Some((guild_id, name, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.name.clone(), c.is_in_a_guild()))
        else {
            return;
        };
        let motd = self.guilds.make_guild_motd(guild_id, &name);
        if let Some(c) = self.cl(id) {
            c.queue(OP_GetGuildMOTDReply, motd);
        }
        if in_guild && let Some(g) = self.guilds.get_guild(guild_id) {
            let url = g.url.clone();
            let channel = g.channel.clone();
            if let Some(c) = self.cl(id) {
                if !url.is_empty() {
                    let mut pkt: crate::guilds::GuildUpdateURLAndChannel_Struct =
                        crate::pod::zeroed();
                    pkt.action = crate::guilds::GUILD_UPDATE_URL;
                    crate::pod::strcpy(&mut pkt.text, url.as_bytes());
                    c.queue(OP_GuildUpdate, crate::pod::to_vec(&pkt));
                }
                if !channel.is_empty() {
                    let mut pkt: crate::guilds::GuildUpdateURLAndChannel_Struct =
                        crate::pod::zeroed();
                    pkt.action = crate::guilds::GUILD_UPDATE_CHANNEL;
                    crate::pod::strcpy(&mut pkt.text, channel.as_bytes());
                    c.queue(OP_GuildUpdate, crate::pod::to_vec(&pkt));
                }
            }
        }
    }

    pub async fn handle_set_guild_motd(&mut self, id: u16, d: &[u8]) {
        let Some((guild_id, guildrank, name, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.name.clone(), c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Error: You aren't in a guild!");
            }
            return;
        }
        if !self.guilds.check_permission(
            guild_id,
            guildrank,
            crate::guilds::GUILD_ACTION_CHANGE_THE_MOTD,
        ) {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "You do not have permissions to edit your guild's MOTD.",
                );
            }
            return;
        }
        let Some(gmotd) = crate::pod::read::<crate::guilds::GuildMOTD_Struct>(d) else {
            return;
        };
        let motd_str = String::from_utf8_lossy(&crate::pod::cstr(&gmotd.motd)).to_string();
        let setter_str = String::from_utf8_lossy(&name).to_string();
        if self
            .guilds
            .set_motd(&self.db, guild_id, &motd_str, &setter_str)
            .await
        {
            crate::guilds::GuildManager::send_guild_refresh(
                &self.world,
                guild_id,
                false,
                true,
                false,
                false,
            );
            self.send_guild_motd_to_guild(guild_id);
        } else if let Some(c) = self.cl(id) {
            c.message(chat::RED, "MOTD update failed.");
        }
    }

    pub async fn handle_guild_create(&mut self, id: u16, d: &[u8]) {
        let Some((char_id, in_guild, admin, level, account)) = self.cl(id).map(|c| {
            (
                c.character_id,
                c.is_in_a_guild(),
                c.admin,
                c.level,
                c.account_id,
            )
        }) else {
            return;
        };
        if in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You are already in a guild!");
            }
            return;
        }
        // Client::Handle_OP_GuildCreate: the rule, status, level and time played, the name
        // (letters and spaces, at most 60), and how many guilds the account leads
        if !self.rules.b("Guild:PlayerCreationAllowed") {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "This feature is disabled on this server. Contact a GM or post on your server message boards to create a guild.",
                );
            }
            return;
        }
        let required_time = self.rules.i("Guild:PlayerCreationRequiredTime");
        let played = if required_time > 0 {
            let rows = self
                .db
                .raw(&format!(
                    "SELECT COALESCE(SUM(`time_played`), 0) FROM {} WHERE `account_id` = {account}",
                    self.db.t("character_data")
                ))
                .await;
            rows.first()
                .and_then(|r| r.first())
                .and_then(|c| c.as_deref())
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0)
        } else {
            0
        };
        if i32::from(admin) < self.rules.i("Guild:PlayerCreationRequiredStatus")
            || i32::from(level) < self.rules.i("Guild:PlayerCreationRequiredLevel")
            || played < i64::from(required_time)
        {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "Your status, level or time playing on this account are insufficient to use this feature.",
                );
            }
            return;
        }
        let raw_name = crate::pod::cstr_u8(d);
        if raw_name.len() > 60 {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Guild name too long.");
            }
            return;
        }
        if !raw_name
            .iter()
            .all(|&b| b.is_ascii_alphabetic() || b == b' ')
        {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Invalid character in Guild name.");
            }
            return;
        }
        let guild_name = String::from_utf8_lossy(&raw_name).trim().to_string();
        if guild_name.is_empty() {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Guild name invalid or too long.");
            }
            return;
        }
        let limit = self.rules.i("Guild:PlayerCreationLimit");
        let led = self
            .db
            .raw(&format!(
                // BaseGuildManager::DoesAccountContainAGuildLeader
                "SELECT COUNT(*) FROM {} g JOIN {} c ON c.`id` = g.`leader` WHERE c.`account_id` = {account}",
                self.db.t("guilds"),
                self.db.t("character_data")
            ))
            .await
            .first()
            .and_then(|r| r.first())
            .and_then(|c| c.as_deref())
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        if led >= limit {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!(
                        "You cannot create this guild because this account may only be leader of {limit} guilds."
                    ),
                );
            }
            return;
        }
        match self
            .guilds
            .create_guild(&self.db, &guild_name, char_id)
            .await
        {
            Ok(new_id) => {
                self.guilds
                    .set_guild(&self.db, char_id, new_id, crate::guilds::GUILD_LEADER)
                    .await;
                if let Some(c) = self.cl(id) {
                    c.guild_id = new_id;
                    c.guildrank = crate::guilds::GUILD_LEADER;
                    c.guild_show = true;
                    c.message(
                        chat::YELLOW,
                        &format!("You are now the leader of {guild_name}"),
                    );
                }
                self.send_appearance(id, crate::guilds::APPEARANCE_GUILD_ID, new_id, true);
                self.send_appearance(
                    id,
                    crate::guilds::APPEARANCE_GUILD_RANK,
                    crate::guilds::GUILD_LEADER as u32,
                    true,
                );
                self.send_appearance(id, crate::guilds::APPEARANCE_GUILD_SHOW, 1, true);
                self.client_update_who(id, 0);
                crate::guilds::GuildManager::send_guild_refresh(
                    &self.world,
                    new_id,
                    true,
                    true,
                    true,
                    true,
                );
                crate::guilds::GuildManager::send_to_world_send_guild_list(&self.world);
                self.send_guild_zone_in_packets(id, true).await;
            }
            Err(e) => {
                if let Some(c) = self.cl(id) {
                    c.message(chat::RED, &e);
                }
            }
        }
    }

    pub async fn handle_guild_invite(&mut self, id: u16, d: &[u8]) {
        let Some((gid, myrank, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Error: You are not in a guild!");
            }
            return;
        }
        if !self
            .guilds
            .check_permission(gid, myrank, crate::guilds::GUILD_ACTION_MEMBERS_INVITE)
        {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Invalid rank.");
            }
            return;
        }
        let Some(gc) = crate::pod::read::<crate::guilds::GuildCommand_Struct>(d) else {
            return;
        };
        let othername = crate::pod::cstr(&gc.othername);
        let Some(target_id) = self.entity.by_name(&othername) else {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!(
                        "Prospective guild member {} must be in zone.",
                        String::from_utf8_lossy(&othername)
                    ),
                );
            }
            return;
        };
        let Some((target_in_guild, target_gid, target_cid)) = self
            .cl(target_id)
            .map(|tc| (tc.is_in_a_guild(), tc.guild_id, tc.character_id))
        else {
            return;
        };
        if target_in_guild {
            if let Some(c) = self.cl(id) {
                if target_gid == gid {
                    c.message(chat::RED, "That member is already in your guild.");
                } else {
                    c.message(chat::RED, "Player is in a guild.");
                }
            }
            return;
        }
        let rank = if gc.officer == 0 {
            crate::guilds::GUILD_RECRUIT
        } else {
            gc.officer as u8
        };
        if !crate::guilds::may_set_rank(myrank, u8::MAX, rank) {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Invalid rank.");
            }
            return;
        }
        self.guilds.record_invite(target_cid, gid, rank);

        // Forward invite packet to target
        let mut fwd = gc;
        fwd.guildeqid = gid as u16;
        if let Some(target) = self.cl(target_id) {
            target.queue(OP_GuildInvite, crate::pod::to_vec(&fwd));
        }
    }

    pub async fn handle_guild_invite_accept(&mut self, id: u16, d: &[u8]) {
        let Some(char_id) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let Some(gj) = crate::pod::read::<crate::guilds::GuildInviteAccept_Struct>(d) else {
            return;
        };
        let gid = gj.guild_id;
        let response = gj.response;
        let inviter_name = crate::pod::cstr(&gj.inviter);

        if response >= crate::guilds::GUILD_INVITE_DECLINE {
            self.guilds.verify_and_clear_invite(char_id, gid);
            if let Some(c) = self.cl(id) {
                c.message(chat::YELLOW, "You declined the guild invite.");
            }
            if let Some(inv_id) = self.entity.by_name(&inviter_name)
                && let Some(inv) = self.cl(inv_id)
            {
                inv.message(chat::YELLOW, "The player declined the guild invite.");
            }
            return;
        }

        // a member leaves its guild first: the invitation is older than the membership. Not ported: upstream
        // uses an invitation for a member of the same guild as a promotion it has to accept; the invite above
        // refuses those ("already in your guild"), so here they can only be stale
        if self.cl(id).is_some_and(|c| c.is_in_a_guild()) {
            self.guilds.verify_and_clear_invite(char_id, gid);
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::YELLOW,
                    "You are already in a guild.  Please leave that guild first.",
                );
            }
            if let Some(inv_id) = self.entity.by_name(&inviter_name)
                && let Some(inv) = self.cl(inv_id)
            {
                inv.message(chat::YELLOW, "Player is already in a guild.");
            }
            return;
        }

        let Some(rank) = self.guilds.verify_and_clear_invite(char_id, gid) else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "No valid guild invitation found.");
            }
            return;
        };

        self.guilds.set_guild(&self.db, char_id, gid, rank).await;
        let gname = self.guilds.get_guild_name(gid).map(|s| s.to_string());
        if let Some(c) = self.cl(id) {
            c.guild_id = gid;
            c.guildrank = rank;
            c.guild_show = true;
            let display_name = gname.as_deref().unwrap_or("the guild");
            c.message(
                chat::YELLOW,
                &format!("You are now a member of {display_name}!"),
            );
        }
        self.send_appearance(id, crate::guilds::APPEARANCE_GUILD_ID, gid, true);
        self.send_appearance(id, crate::guilds::APPEARANCE_GUILD_RANK, rank as u32, true);
        self.send_appearance(id, crate::guilds::APPEARANCE_GUILD_SHOW, 1, true);
        self.client_update_who(id, 0);

        // Notify world server of new member
        crate::guilds::GuildManager::send_char_refresh(&self.world, 0, gid, char_id);

        if let Some(inv_id) = self.entity.by_name(&inviter_name) {
            let name = self.name_of(id);
            if let Some(inv) = self.cl(inv_id) {
                inv.message(chat::YELLOW, &format!("{name} has joined the guild!"));
            }
        }
        self.send_guild_zone_in_packets(id, true).await;
    }

    pub async fn handle_guild_promote(&mut self, id: u16, d: &[u8]) {
        let Some((gid, guildrank, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Error: You aren't in a guild!");
            }
            return;
        }
        if !self.guilds.check_permission(
            gid,
            guildrank,
            crate::guilds::GUILD_ACTION_MEMBERS_PROMOTE,
        ) {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You don't have permission to promote.");
            }
            return;
        }
        let Some(promote) = crate::pod::read::<crate::guilds::GuildPromoteStruct>(d) else {
            return;
        };
        let target_name = crate::pod::cstr(&promote.target);
        let target_str = String::from_utf8_lossy(&target_name).to_string();
        let target_info = self.char_info_by_name(&target_str).await;
        let Some(gci) = target_info else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, &format!("Unable to find '{target_str}'"));
            }
            return;
        };
        if gci.guild_id != gid {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You aren't in the same guild!");
            }
            return;
        }
        let new_rank = promote.myrank as u8;
        if new_rank != crate::guilds::GUILD_LEADER
            && !crate::guilds::may_set_rank(guildrank, gci.rank, new_rank)
        {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You don't have permission to promote.");
            }
            return;
        }
        if new_rank == crate::guilds::GUILD_LEADER {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "You cannot promote someone to be guild leader. You must use #guild setleader.",
                );
            }
            return;
        }
        // a guard the C++ lacks: the promote right does not demote
        if new_rank >= gci.rank {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "That would not be a promotion.");
            }
            return;
        }
        self.guilds
            .set_guild_rank(&self.db, gci.char_id, new_rank)
            .await;
        if let Some(tid) = self.entity.by_name(&target_name) {
            if let Some(tc) = self.cl(tid) {
                tc.guildrank = new_rank;
            }
            self.send_appearance(
                tid,
                crate::guilds::APPEARANCE_GUILD_RANK,
                new_rank as u32,
                false,
            );
        }
        crate::guilds::GuildManager::send_rank_update(
            &self.world,
            gid,
            &target_name,
            new_rank,
            gci.banker,
            gci.alt,
        );
        self.send_guild_members_list_to_guild(gid).await;
    }

    pub async fn handle_guild_demote(&mut self, id: u16, d: &[u8]) {
        let Some((gid, guildrank, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Error: You aren't in a guild!");
            }
            return;
        }
        let Some(demote) = crate::pod::read::<crate::guilds::GuildDemoteStruct>(d) else {
            return;
        };
        let target_name = crate::pod::cstr(&demote.target);
        let target_str = String::from_utf8_lossy(&target_name).to_string();
        let target_info = self.char_info_by_name(&target_str).await;
        let Some(gci) = target_info else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, &format!("Unable to find '{target_str}'"));
            }
            return;
        };
        if gci.guild_id != gid {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You aren't in the same guild!");
            }
            return;
        }
        if gci.rank == crate::guilds::GUILD_LEADER {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You cannot demote the guild leader.");
            }
            return;
        }
        let my_name = self.name_of(id);
        let is_self = target_str.eq_ignore_ascii_case(&my_name);
        let permitted = if is_self {
            self.guilds.check_permission(
                gid,
                guildrank,
                crate::guilds::GUILD_ACTION_MEMBERS_DEMOTE_SELF,
            )
        } else {
            self.guilds
                .check_permission(gid, guildrank, crate::guilds::GUILD_ACTION_MEMBERS_DEMOTE)
                && gci.rank > guildrank
        };
        if !permitted {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!("You do not have sufficient privileges to demote '{target_str}'."),
                );
            }
            return;
        }
        let Some(new_rank) = crate::guilds::demoted_rank(gci.rank, demote.rank) else {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!("{target_str} cannot be demoted any further!"),
                );
            }
            return;
        };
        self.guilds
            .set_guild_rank(&self.db, gci.char_id, new_rank)
            .await;
        // the banker flag goes with the rank
        let banker = self.guilds.get_guild_banker_status(gid, new_rank);
        self.db
            .raw(&format!(
                "UPDATE {} SET `banker` = {} WHERE `char_id` = {}",
                self.db.t("guild_members"),
                u8::from(banker),
                gci.char_id
            ))
            .await;
        if let Some(tid) = self.entity.by_name(&target_name) {
            if let Some(tc) = self.cl(tid) {
                tc.guildrank = new_rank;
            }
            self.send_appearance(
                tid,
                crate::guilds::APPEARANCE_GUILD_RANK,
                new_rank as u32,
                false,
            );
        }
        crate::guilds::GuildManager::send_rank_update(
            &self.world,
            gid,
            &target_name,
            new_rank,
            banker,
            gci.alt,
        );
        self.send_guild_members_list_to_guild(gid).await;
    }

    pub async fn handle_guild_remove(&mut self, id: u16, d: &[u8]) {
        let Some((gid, guildrank, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Error: You aren't in a guild!");
            }
            return;
        }
        let Some(gc) = crate::pod::read::<crate::guilds::GuildCommand_Struct>(d) else {
            return;
        };
        let othername = crate::pod::cstr(&gc.othername);
        let other_str = String::from_utf8_lossy(&othername).to_string();
        let my_name = self.name_of(id);
        let is_self = other_str.eq_ignore_ascii_case(&my_name);
        if !is_self
            && !self.guilds.check_permission(
                gid,
                guildrank,
                crate::guilds::GUILD_ACTION_MEMBERS_REMOVE,
            )
        {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "You don't have permission to remove guild members.",
                );
            }
            return;
        }
        let target_info = self.char_info_by_name(&other_str).await;
        let Some(gci) = target_info else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, &format!("Unable to find '{other_str}'"));
            }
            return;
        };
        if gci.guild_id != gid {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "You aren't in the same guild!");
            }
            return;
        }
        if !is_self && gci.rank <= guildrank {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "You don't have permission to remove guild members.",
                );
            }
            return;
        }
        // world's echo clears the member, here too, and tells the guild (SendGuildMemberRemove)
        self.guilds.remove_member(&self.db, gci.char_id).await;
        self.send_guild_member_remove(gid, gci.char_name.as_bytes());
        if let Some(tid) = self.entity.by_name(&othername) {
            let empty_motd = self
                .guilds
                .make_guild_motd(crate::guilds::GUILD_NONE, &othername);
            if let Some(tc) = self.cl(tid) {
                tc.message(chat::YELLOW, "You have been removed from the guild.");
                tc.queue(OP_GuildMOTD, empty_motd);
            }
        }
    }

    pub async fn handle_guild_delete(&mut self, id: u16, _d: &[u8]) {
        let Some((gid, admin, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.admin, c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Error: You aren't in a guild!");
            }
            return;
        }
        // IsGuildLeader (client_packet.cpp:8052): the guild's leader id, not the rank
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        let leads = self.guilds.get_guild(gid).is_some_and(|g| g.leader == cid);
        if !leads && admin < crate::chat::STATUS_GM_ADMIN {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "Only the guild leader or a GM can delete the guild.",
                );
            }
            return;
        }
        if !self.guilds.delete_guild(&self.db, gid).await {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "Guild delete failed. Do you have items in the Guild Bank?",
                );
            }
            return;
        }
        crate::guilds::GuildManager::send_guild_delete(&self.world, gid);
        // the members, here too, are told by world's ServerOP_DeleteGuild
        if let Some(c) = self.cl(id) {
            c.message(chat::WHITE, "Guild successfully deleted.");
        }
    }

    /// Handle_OP_GuildPublicNote: `GuildUpdate_PublicNote` {unknown0, name[64], target[64],
    /// note[256]}; the note is saved and world told (ZoneGuildManager::SendToWorldMemberPublicNote).
    pub async fn handle_guild_public_note(&mut self, id: u16, d: &[u8]) {
        let Some((gid, guildrank)) = self.cl(id).map(|c| (c.guild_id, c.guildrank)) else {
            return;
        };
        if d.len() != 388 {
            return;
        }
        let target = String::from_utf8_lossy(&crate::pod::cstr_u8(&d[68..132])).to_string();
        let note = String::from_utf8_lossy(&crate::pod::cstr_u8(&d[132..388])).to_string();
        let Some(gci) = self.char_info_by_name(&target).await else {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, &format!("Unable to find '{target}'"));
            }
            return;
        };
        if gci.guild_id != gid {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "You aren't in the same guild, what do you think you are doing?",
                );
            }
            return;
        }
        if !self.guilds.check_permission(
            gid,
            guildrank,
            crate::guilds::GUILD_ACTION_EDIT_PUBLIC_NOTES,
        ) {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "You do not have access to update public guild notes.",
                );
            }
            return;
        }
        self.guilds
            .set_public_note(&self.db, gci.char_id, &note)
            .await;
        if let Some(c) = self.cl(id) {
            c.message(
                chat::WHITE,
                &format!("Successfully changed public note on {target}"),
            );
        }
        let mut m: crate::guilds::ServerOP_GuildMessage_Struct = crate::pod::zeroed();
        m.guild_id = gid;
        crate::pod::strcpy(&mut m.player_name, target.as_bytes());
        crate::pod::strcpy(&mut m.note, note.as_bytes());
        self.world.send(
            crate::servertalk::OP_GUILD_MEMBER_PUBLIC_NOTE,
            crate::pod::bytes(&m),
        );
    }

    pub async fn handle_guild_update(&mut self, id: u16, d: &[u8]) {
        let Some((gid, guildrank, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            return;
        }
        if d.len() < 4 {
            return;
        }
        let action = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        if action == crate::guilds::GUILD_UPDATE_URL
            || action == crate::guilds::GUILD_UPDATE_CHANNEL
        {
            let Some(p) = crate::pod::read::<crate::guilds::GuildUpdateURLAndChannel_Struct>(d)
            else {
                return;
            };
            if d.len() != std::mem::size_of_val(&p) {
                return;
            }
            let text = String::from_utf8_lossy(&crate::pod::cstr(&p.text)).to_string();
            self.set_guild_url_or_channel(gid, action == crate::guilds::GUILD_UPDATE_URL, &text)
                .await;
            return;
        }
        if action == crate::guilds::GUILD_UPDATE_PERMISSIONS {
            if !self.guilds.check_permission(
                gid,
                guildrank,
                crate::guilds::GUILD_ACTION_RANKS_CHANGE_PERMISSIONS,
            ) {
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat::RED,
                        "You don't have permission to change rank permissions.",
                    );
                }
                return;
            }
            let Some(gu) = crate::pod::read::<crate::guilds::GuildPermission_Struct>(d) else {
                return;
            };
            let rank = gu.rank;
            let func_id = gu.function_id;
            let val = gu.value as u8;
            // the thirty actions of the eight ranks (upstream only updates rows that exist)
            if !(1..=crate::guilds::GUILD_ACTION_MEMBERS_DEMOTE_SELF).contains(&{ func_id })
                || !(1..=u32::from(crate::guilds::GUILD_MAX_RANK)).contains(&{ rank })
            {
                return;
            }
            let mut perm_val = 0u8;
            if let Some(g) = self.guilds.guilds.get_mut(&gid)
                && (func_id as usize) < g.permissions.len()
            {
                let bit = crate::guilds::rank_permission_bit(rank);
                if val != 0 {
                    g.permissions[func_id as usize] |= bit;
                } else {
                    g.permissions[func_id as usize] &= !bit;
                }
                perm_val = g.permissions[func_id as usize];
            }
            self.db.raw(&format!(
                "REPLACE INTO {} (`guild_id`, `perm_id`, `permission`) VALUES ({gid}, {func_id}, {perm_val})",
                self.db.t("guild_permissions")
            )).await;
            // Send update to world
            let mut sgpus: crate::guilds::ServerGuildPermissionUpdate_Struct = crate::pod::zeroed();
            sgpus.guild_id = gid;
            sgpus.rank = rank;
            sgpus.function_id = func_id;
            sgpus.function_value = val as u32;
            self.world.send(
                crate::servertalk::OP_GUILD_PERMISSION_UPDATE,
                crate::pod::bytes(&sgpus),
            );
        } else if action == crate::guilds::GUILD_UPDATE_RANKS {
            if !self.guilds.check_permission(
                gid,
                guildrank,
                crate::guilds::GUILD_ACTION_RANKS_CHANGE_RANK_NAMES,
            ) {
                if let Some(c) = self.cl(id) {
                    c.message(chat::RED, "You don't have permission to change rank names.");
                }
                return;
            }
            // GuildUpdateUCPStruct: action, 76 unused bytes, then the payload {rank, rank_name[76]}
            if d.len() >= 84 {
                let rank = u32::from_le_bytes([d[80], d[81], d[82], d[83]]);
                let mut rank_name_bytes = crate::pod::cstr_u8(&d[84..d.len().min(160)]);
                if rank > u32::from(crate::guilds::GUILD_MAX_RANK) || rank_name_bytes.is_empty() {
                    return;
                }
                // char rank_name[76] of GuildUpdateRankNamesStruct
                rank_name_bytes.truncate(75);
                let mut name_str = String::from_utf8_lossy(&rank_name_bytes).to_string();
                // bytes that are no UTF-8 grew
                while name_str.len() > 75 {
                    name_str.pop();
                }
                if let Some(g) = self.guilds.guilds.get_mut(&gid)
                    && (rank as usize) < g.rank_names.len()
                {
                    g.rank_names[rank as usize] = name_str.clone();
                }
                let esc = eq_db_repos::escape(&name_str);
                self.db.raw(&format!(
                    "REPLACE INTO {} (`guild_id`, `rank`, `title`) VALUES ({gid}, {rank}, '{esc}')",
                    self.db.t("guild_ranks")
                )).await;
                let mut s: crate::guilds::ServerGuildRankNameChange = crate::pod::zeroed();
                s.guild_id = gid;
                s.rank = rank;
                crate::pod::strcpy(&mut s.rank_name, &rank_name_bytes);
                self.world.send(
                    crate::servertalk::OP_GUILD_RANK_NAME_CHANGE,
                    crate::pod::bytes(&s),
                );
            }
        }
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

#[cfg(test)]
mod guild_create_tests {
    use crate::client::{Client, ClientState, ConnState};
    use crate::{Server, itest};

    fn setup() -> (Server, u16) {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 30;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn name(n: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..n.len()].copy_from_slice(n);
        b
    }

    fn texts(s: &mut Server, id: u16) -> String {
        s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
            .collect()
    }

    /// F-GLD-1: guild creation by a player follows Guild:PlayerCreationAllowed and the name
    /// and status rules of Client::Handle_OP_GuildCreate.
    #[tokio::test]
    async fn players_create_guilds_only_when_the_rules_allow_it() {
        // the default: off
        let (mut s, id) = setup();
        s.handle_guild_create(id, &name(b"Fine Name")).await;
        assert!(texts(&mut s, id).contains("This feature is disabled"));
        assert!(!s.entity.clients[&id].is_in_a_guild());

        // on, but the status is too low
        let (mut s, id) = setup();
        s.rules.set("Guild:PlayerCreationAllowed", "true");
        s.rules.set("Guild:PlayerCreationRequiredStatus", "80");
        s.handle_guild_create(id, &name(b"Fine Name")).await;
        assert!(texts(&mut s, id).contains("insufficient"));

        // on: digits and punctuation are not allowed in the name, 60 letters is the limit
        let (mut s, id) = setup();
        s.rules.set("Guild:PlayerCreationAllowed", "true");
        s.handle_guild_create(id, &name(b"Bad Name 2")).await;
        assert!(texts(&mut s, id).contains("Invalid character in Guild name."));
        let long = vec![b'a'; 61];
        s.handle_guild_create(id, &name(&long)).await;
        assert!(texts(&mut s, id).contains("Guild name too long."));
        assert!(!s.entity.clients[&id].is_in_a_guild());
    }

    /// F-GLD-2: an invite cannot hand out a rank at or above the inviter's own.
    #[tokio::test]
    async fn a_guild_invite_cannot_grant_a_higher_rank_than_the_inviters() {
        let (mut s, officer) = setup();
        let g = crate::guilds::Guild {
            id: 1,
            ..Default::default()
        };
        s.guilds.guilds.insert(1, g);
        {
            let c = s.entity.clients.get_mut(&officer).unwrap();
            c.name = b"Officer".to_vec();
            c.guild_id = 1;
            c.guildrank = crate::guilds::GUILD_OFFICER;
        }
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Friend".to_vec();
        c.character_id = 77;
        let friend = s.entity.add_client(c);
        let invite = |rank: u32| {
            let mut gc: crate::guilds::GuildCommand_Struct = crate::pod::zeroed();
            crate::pod::strn0cpy(&mut gc.othername, b"Friend");
            gc.officer = rank;
            crate::pod::to_vec(&gc)
        };
        // as a leader: refused, nothing recorded, the friend sees nothing
        s.handle_guild_invite(officer, &invite(1)).await;
        assert!(s.guilds.verify_and_clear_invite(77, 1).is_none());
        assert!(
            !s.entity.clients[&friend]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_GuildInvite)
        );
        // as a member: fine
        s.handle_guild_invite(officer, &invite(5)).await;
        assert_eq!(s.guilds.verify_and_clear_invite(77, 1), Some(5));
    }

    /// Live test 3: the leader's /guildpromote was refused because the struct had target and
    /// name, rank and myrank swapped; the permission checks now pass and the lookup is reached.
    #[tokio::test]
    async fn the_leader_may_promote_and_the_promote_struct_has_the_upstream_layout() {
        let (mut s, leader) = setup();
        let g = crate::guilds::Guild {
            id: 1,
            ..Default::default()
        };
        s.guilds.guilds.insert(1, g);
        {
            let c = s.entity.clients.get_mut(&leader).unwrap();
            c.guild_id = 1;
            c.guildrank = crate::guilds::GUILD_LEADER;
        }
        // as the client sends it: target at 0, the sender at 64, the new rank in myrank at 132
        let mut p = vec![0u8; 136];
        p[..6].copy_from_slice(b"Friend");
        p[64..69].copy_from_slice(b"Admin");
        p[132..136].copy_from_slice(&5u32.to_le_bytes());
        s.handle_guild_promote(leader, &p).await;
        let t = texts(&mut s, leader);
        assert!(!t.contains("permission"), "refused: {t}");
        // (the dead test database finds nobody, which is after the permission checks)
        assert!(t.contains("Unable to find 'Friend'"), "{t}");
        let promote: crate::guilds::GuildPromoteStruct = crate::pod::read(&p).unwrap();
        assert_eq!({ promote.myrank }, 5);
        // a member without the permission is still refused
        s.entity.clients.get_mut(&leader).unwrap().guildrank = crate::guilds::GUILD_MEMBER;
        s.handle_guild_promote(leader, &p).await;
        assert!(texts(&mut s, leader).contains("You don't have permission to promote."));
    }

    /// A guild without a MOTD sends an empty one, not the error text.
    #[test]
    fn a_guild_without_a_motd_sends_an_empty_one() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let g = crate::guilds::Guild {
            id: 7,
            ..Default::default()
        };
        s.guilds.guilds.insert(7, g);
        let m = s.guilds.make_guild_motd(7, b"Testt");
        assert!(!String::from_utf8_lossy(&m).contains("ERROR"));
        // only a guild this zone has never heard of reports the error
        let m = s.guilds.make_guild_motd(8, b"Testt");
        assert!(String::from_utf8_lossy(&m).contains("ERROR GETTING MOTD!"));
    }
}

#[cfg(test)]
mod exp_bar_tests {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;
    use eq_rof2::ops::OP_ExpUpdate;

    /// The zone-in OP_ExpUpdate is 330 * (exp - floor) / (next - floor): 0 for a character that
    /// stands on its level's base experience (what `#level` leaves, as upstream SetLevel does),
    /// and a real step count for one with experience in the level.
    #[tokio::test(flavor = "current_thread")]
    async fn the_zone_in_exp_bar_follows_the_experience_inside_the_level() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 70;
        c.class_ = 8; // bard
        let id = s.entity.add_client(c);
        let (floor, next) = {
            let c = &s.entity.clients[&id];
            let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
            let f = s.rules.f();
            (
                f.exp_for_level(&m, s.rules.formula_rules(), 70),
                f.exp_for_level(&m, s.rules.formula_rules(), 71),
            )
        };
        let bar = |s: &mut crate::Server, exp: u32| -> u32 {
            s.entity.clients.get_mut(&id).unwrap().pp.exp = exp;
            s.entity.clients.get_mut(&id).unwrap().outbox.clear();
            s.send_exp_update(id);
            let (_, b) = s.entity.clients[&id]
                .outbox
                .iter()
                .find(|(op, _)| *op == OP_ExpUpdate)
                .expect("an OP_ExpUpdate")
                .clone();
            u32::from_le_bytes(b[..4].try_into().unwrap())
        };
        assert_eq!(bar(&mut s, floor), 0, "at the level's base: an empty bar");
        // below the base (a level set by hand): the float bar is negative and converts to 0 on arm64 (undefined in C++, x86 wraps it; client.cpp:849); the
        // unsigned subtraction before gave a huge positive bar
        assert_eq!(bar(&mut s, 0), 0, "below the level's base: an empty bar");
        let half = floor + (next - floor) / 2;
        let steps = bar(&mut s, half);
        assert!(
            (164..=166).contains(&steps),
            "half way is about 165 of 330: {steps}"
        );
    }

    /// `Client::CompleteConnect` applies a persistent illusion buff again (client_packet.cpp:650-669), unless the client blocks
    /// illusions. Before, a client that zoned in with one kept the buff and lost the look.
    #[tokio::test]
    async fn a_persistent_illusion_buff_is_applied_again_at_zone_in() {
        for (persistent, block, shown) in [(1u8, false, true), (0, false, false), (1, true, false)]
        {
            let wearer = b"Illusionist".to_vec();
            let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ReceivedZoneEntry;
            c.level = 10;
            c.class_ = 1;
            c.illusion_block = block;
            c.name = wearer;
            let id = s.entity.add_client(c);
            s.rules.set("Spells:IllusionsAlwaysPersist", "true");
            let mut sp = crate::spell_effects::tests::spell(4400, 58, 75, 100, false);
            sp.formula.good_effect = 1;
            s.spells.insert_for_test(sp);
            let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 4400,
                caster_level: 10,
                ticsremaining: 50,
                persistent,
                // LoadBuffs finds the caster by this name; the buff is the wearer's own
                caster_name: "illusionist".into(),
                ..Default::default()
            };
            let b = s.buffs_mut(id).unwrap();
            b.slots.resize_with(4, || None);
            b.slots[0] = Some(crate::buffs::Buff { row, caster: 0 });
            s.complete_connect(id).await;
            let sent = s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_Illusion);
            assert_eq!(sent, shown, "persistent {persistent} block {block}");
            // the caster is the wearer, so ApplySpellEffectIllusion keeps the buff persistent (a caster of 0 cleared it)
            let kept = s.buffs_mut(id).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .row
                .persistent;
            assert_eq!(kept, persistent, "persistent {persistent} block {block}");
        }
    }

    /// client_packet.cpp loads the group (:1584) and the raid (:574) before EVENT_ENTER_ZONE (:781): a script
    /// of that event sees them, and a request it makes counts them.
    #[tokio::test(flavor = "current_thread")]
    async fn event_enter_zone_sees_the_group() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let dir = std::env::temp_dir().join(format!("zz_enterzone_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("quests/qeynos2")).unwrap();
        std::fs::write(
            dir.join("quests/qeynos2/player.lua"),
            "function event_enter_zone(e) e.self:Message(1, 'grouped ' .. tostring(e.self:IsGrouped())) end",
        )
        .unwrap();
        crate::quest::tests::start_with_mods(&mut s, &dir);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ReceivedZoneEntry;
        c.name = b"Aa".to_vec();
        c.character_id = 7;
        let id = s.entity.add_client(c);
        let row = |name: &str, character_id| eq_db_repos::tables::group_id::GroupId {
            group_id: 3,
            name: name.into(),
            character_id,
            ..Default::default()
        };
        s.zone_in_connect.insert(
            id,
            crate::zone_entry::ConnectReads {
                group: Some(Some(crate::zone_entry::GroupReads {
                    gid: 3,
                    rows: vec![row("Aa", 7), row("Bb", 8)],
                    leader: None,
                })),
                raid_id: Some(None),
                ..crate::zone_entry::ConnectReads::shared_task_for_test(0, vec![], vec![])
            },
        );
        s.complete_connect(id).await;
        let _ = std::fs::remove_dir_all(&dir);
        let out = &s.entity.clients[&id].outbox;
        let said = |text: &[u8]| {
            out.iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text))
        };
        assert!(
            said(b"grouped true"),
            "grouped false: {}",
            said(b"grouped false")
        );
    }

    /// Mob::IsNimbusEffectActive: a client that zones in with a buff whose spell has a nimbus shows it and
    /// keeps it once (a second showing does not take another slot); the buff's fade takes it off again.
    /// Before, a spell's nimbus was never shown or kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_buffs_nimbus_is_shown_at_zone_in_and_goes_with_the_buff() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ReceivedZoneEntry;
        c.level = 10;
        c.class_ = 1;
        let id = s.entity.add_client(c);
        let mut sp = crate::spell_effects::tests::spell(581, 0, 1, 100, false);
        sp.extra.ints.nimbus_effect = 77;
        s.spells.insert_for_test(sp);
        let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 581,
            caster_level: 10,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(crate::buffs::Buff { row, caster: 0 });
        s.complete_connect(id).await;
        assert_eq!(s.entity.clients[&id].combat.nimbus, [77, 0, 0]);
        let shown = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, b)| *op == eq_rof2::ops::OP_SpellEffect && b[..4] == 77u32.to_le_bytes())
            .count();
        assert_eq!(shown, 1);
        s.send_spell_nimbus(id, 581);
        assert_eq!(s.entity.clients[&id].combat.nimbus, [77, 0, 0]);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.fade_spell_buff(id, 0);
        assert_eq!(s.entity.clients[&id].combat.nimbus, [0; 3]);
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_RemoveNimbusEffect)
        );
    }

    /// Upstream CompleteConnect does not send the bulk list of the bazaar's traders: only the search window's first open
    /// does (Handle_OP_BazaarSearch BazaarSearchFirstOpen)
    #[tokio::test(flavor = "current_thread")]
    async fn zone_in_does_not_send_the_bulk_bazaar_traders() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ReceivedZoneEntry;
        c.level = 10;
        c.class_ = 1;
        let id = s.entity.add_client(c);
        s.complete_connect(id).await;
        let sent = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_TraderBulkSend)
            .count();
        assert_eq!(sent, 0);
    }

    /// CompleteConnect: a client that zones in is sent the particle effects of the mobs that have some
    /// (EntityList::SendNimbusEffects), and a sitting or feigning player is spawned so (StandState).
    #[tokio::test(flavor = "current_thread")]
    async fn a_client_that_zones_in_sees_the_nimbus_effects_and_who_sits() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = vec![];
        for _ in 0..2 {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ReceivedZoneEntry;
            c.level = 10;
            c.class_ = 1;
            // a player has a race: the cache of the looks a client was sent keys on it
            c.race = 1;
            ids.push(s.entity.add_client(c));
        }
        let other = s.entity.clients.get_mut(&ids[1]).unwrap();
        other.combat.nimbus = [0, 77, 0];
        other.mob.appearance_effects[0] = (12, 4);
        other.combat.client_action(crate::npc::EA_SITTING);
        assert_eq!({ other.fill_spawn_struct(false).spawn.StandState }, 110);
        other.combat.client_action(crate::npc::EA_STANDING);
        other.combat.feigned = true;
        assert_eq!({ other.fill_spawn_struct(false).spawn.StandState }, 115);
        other.combat.feigned = false;
        assert_eq!({ other.fill_spawn_struct(false).spawn.StandState }, 100);
        // the other client is under an illusion (SE_Illusion in a buff)
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(580, 58, 1, 100, false));
        let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 580,
            caster_level: 10,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(ids[1]).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(crate::buffs::Buff { row, caster: 0 });
        // a real client has a race: a look is only sent when its key (which holds the race) differs from the last one sent
        for &id in &ids {
            s.entity.clients.get_mut(&id).unwrap().race = 1;
        }
        s.complete_connect(ids[0]).await;
        // its look, one wear change for each of the 7 tintable slots
        let wear: Vec<u16> = s.entity.clients[&ids[0]]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_WearChange)
            .map(|(_, b)| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(wear.iter().filter(|&&w| w == ids[1]).count(), 7);
        // and its own wear changes, one per texture slot (Mob::SendWearChangeAndLighting)
        assert_eq!(wear.iter().filter(|&&w| w == ids[0]).count(), 9);
        let effects: Vec<Vec<u8>> = s.entity.clients[&ids[0]]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpellEffect)
            .map(|(_, b)| b.clone())
            .collect();
        assert_eq!(effects.len(), 1);
        let word = |i: usize| u32::from_le_bytes(effects[0][i * 4..i * 4 + 4].try_into().unwrap());
        // effect 77 on the other client, the second slot: 2000 ms
        assert_eq!(
            (word(0), word(1), word(2), word(3), word(5)),
            (77, u32::from(ids[1]), u32::from(ids[1]), 2000, 3000)
        );
        // the saved appearance effect of the other client: effect 12 in slot 4
        let looks: Vec<&Vec<u8>> = s.entity.clients[&ids[0]]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_LevelAppearance)
            .map(|(_, b)| b)
            .collect();
        assert_eq!(looks.len(), 1);
        let word = |i: usize| u32::from_le_bytes(looks[0][i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((word(0), word(1), word(2)), (u32::from(ids[1]), 12, 4));
    }

    /// CompleteConnect: a character that may not be in the zone (here: under its minimum level) is sent
    /// to its bind point; one that may be stays.
    #[tokio::test(flavor = "current_thread")]
    async fn a_character_not_allowed_in_the_zone_goes_to_its_bind_point() {
        let mut row = itest::test_zone_row();
        row.min_level = 50;
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![row]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = vec![];
        for level in [10u8, 50] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ReceivedZoneEntry;
            c.level = level;
            c.class_ = 1;
            c.pp.binds[0].zone_id = 1;
            ids.push(s.entity.add_client(c));
        }
        for &id in &ids {
            s.complete_connect(id).await;
        }
        assert_eq!(
            s.entity.clients[&ids[0]].zone_mode,
            crate::client::ZoneMode::GateToBindPoint,
            "level 10 in a zone for level 50 and up"
        );
        assert_ne!(
            s.entity.clients[&ids[1]].zone_mode,
            crate::client::ZoneMode::GateToBindPoint
        );
    }

    /// Handle_Connect_OP_ClientReady ends with SendHPUpdate (the client's HP cells).
    #[tokio::test(flavor = "current_thread")]
    async fn client_ready_sends_the_hp_update() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ReceivedZoneEntry;
        c.level = 10;
        c.class_ = 8;
        let id = s.entity.add_client(c);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.max_hp = 100;
        c.set_hp(50); // loaded from the database: different from the last HP sent (0)
        c.outbox.clear();
        s.connect_client_ready(id).await;
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_HPUpdate),
            "OP_HPUpdate after the client is ready"
        );
    }
}

#[cfg(test)]
mod disciplines_tests {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;
    use crate::zone_entry::ConnectReads;
    use eq_rof2::ops::OP_DisciplineUpdate;

    fn reads(
        rows: Vec<eq_db_repos::tables::character_disciplines::CharacterDisciplines>,
    ) -> ConnectReads {
        ConnectReads {
            zone_flags: vec![],
            disciplines: Ok(rows),
            group: None,
            group_seq: 0,
            seq: 0,
            total_tribute: None,
            raid_id: None,
            shared_task: None,
            dz_lockouts: vec![],
            parcels: None,
        }
    }

    /// `ZoneDatabase::LoadCharacterDisciplines` returns before `SendDisciplineUpdate` when the character has no
    /// discipline row (zonedb.cpp:703), so a new character's zone-in carries no `OP_DisciplineUpdate`.
    #[tokio::test(flavor = "current_thread")]
    async fn a_character_without_disciplines_gets_no_discipline_update() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        s.zone_in_connect.insert(id, reads(vec![]));
        s.load_character_disciplines(id).await;
        assert!(
            !s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(o, _)| *o == OP_DisciplineUpdate),
            "an empty list sent an update"
        );
    }

    /// `ConnectingOpcodes` has `OP_GetGuildsList` (the "temporary hack" of a client that asks for the guilds before it is ready), and
    /// a connecting client's other opcodes still go unhandled: `OP_PetCommands` is a connected one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_connecting_client_is_answered_the_guild_list_and_not_a_pet_command() {
        use eq_rof2::ops::{OP_GetGuildsList, OP_GuildsList, OP_PetCommands};
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connecting;
        let id = s.entity.add_client(c);
        s.handle_packet(id, OP_PetCommands, &[0; 12]).await;
        assert!(
            s.entity.clients[&id].outbox.is_empty(),
            "a pet command was answered"
        );
        s.handle_packet(id, OP_GetGuildsList, &[]).await;
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(o, _)| *o == OP_GuildsList)
        );
    }
}
