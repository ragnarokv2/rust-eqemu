//! zone/client_process.cpp (Client::Process, OnDisconnect), Client::Save and ~Client, and the
//! movement and camp handlers of client_packet.cpp.

use eq_rof2::ops::*;

use crate::client::*;
use crate::live_opcodes::{RACE_BOAT, RACE_ROWBOAT};
use crate::pod;
use crate::structs::emu::*;
use crate::{Server, log, unix_now};

/// Far past every zone's edge; a position beyond it (or NaN) is not one.
const MAX_COORDINATE: f32 = 1.0e6;

impl Server {
    /// The buff check of `Client::CalcRestState`: a detrimental buff (`IsDetrimentalSpell`) with tics left
    /// whose spell does not allow rest (`IsRestAllowedSpell`) keeps the client out of the rest state.
    pub(crate) fn rest_blocked(&self, id: u16) -> bool {
        self.entity.clients.get(&id).is_some_and(|c| {
            c.buffs.slots.iter().flatten().any(|b| {
                b.row.ticsremaining > 0
                    && self
                        .spells
                        .get(b.row.spell_id)
                        .is_some_and(|s| !s.is_beneficial() && s.extra.ints.allow_rest == 0)
            })
        })
    }

    /// `KarmaUpdateTimer` of `Client::Process`: every `Chat:KarmaUpdateIntervalMS` the account's karma
    /// grows by one and is saved.
    pub(crate) async fn karma_tick(&mut self, id: u16) {
        let interval = self.rules.i("Chat:KarmaUpdateIntervalMS").max(1) as u32;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if !c.karma_timer.check() {
            return;
        }
        c.karma_timer.start(interval);
        c.total_karma = c.total_karma.wrapping_add(1);
        let (account, karma) = (c.account_id, c.total_karma);
        let sql = format!(
            "UPDATE `{}` SET `karma` = {karma} WHERE `id` = {account}",
            self.db.t("account")
        );
        self.db.raw(&sql).await;
    }

    /// The frenzy of `Client::Process`: a living Warrior or Berserker goes berserk below
    /// `Combat:BerserkerFrenzyStart` percent hit points and stops above `Combat:BerserkerFrenzyEnd`;
    /// both say so (BERSERK_START / BERSERK_END) to everyone within 200.
    pub(crate) fn berserk_check(&mut self, id: u16) {
        const BERSERK_START: u32 = 1027;
        const BERSERK_END: u32 = 1030;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !matches!(c.class_, 1 | 16) {
            return;
        }
        let (dead, berserk, name) = (c.combat.dead, c.combat.berserk, c.name.clone());
        let ratio = self.fighter_hp_ratio(id);
        let change =
            if !dead && !berserk && ratio < self.rules.i("Combat:BerserkerFrenzyStart") as f32 {
                Some((true, BERSERK_START))
            } else if berserk && ratio > self.rules.i("Combat:BerserkerFrenzyEnd") as f32 {
                Some((false, BERSERK_END))
            } else {
                None
            };
        if let Some((on, string_id)) = change {
            if let Some(body) = self.combat_body(id) {
                self.message_close_string(body, 200.0, 0, string_id, &[&name]);
            }
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.combat.berserk = on;
            }
        }
    }

    /// Client::Save(iCommitNow): position, time played and the character rows.
    /// Writes character_currency, character_bind and character_data only: the C++ also writes
    /// buffs, pets, tribute, timers, tasks and an inventory snapshot, which this port neither
    /// loads nor writes (those rows are left as they are).
    pub async fn client_save(&mut self, id: u16, _commit_now: u8) -> bool {
        if !self.cl(id).is_some_and(|c| c.client_data_loaded) {
            return false;
        }
        // the inventory snapshot comes before SaveCharacterData (it updates m_epp)
        self.inv_snapshot_if_due(id).await;
        let full_mana = self.rules.b("Character:FullManaOnDeath");
        let full_end = self.rules.b("Character:FullEndurOnDeath");
        let merc_upkeep_ms = self.rules.i("Mercs:UpkeepIntervalMS").max(0) as u32;
        let Some(c) = self.cl(id) else { return false };
        if !c.lock_save_position {
            c.pp.x = c.position[0];
            c.pp.y = c.position[1];
            c.pp.z = c.position[2];
            c.pp.heading = c.position[3];
        }
        c.pp.guildrank = c.guildrank;
        // cur_hp/mana/endurance (Client::Save): a dead client with no HP is saved at full health
        let (hp, max_hp) = (c.combat_hp(), c.max_hp);
        if c.combat.dead && hp <= 0 {
            c.pp.cur_hp = max_hp.max(0) as u32;
            c.pp.mana = if full_mana { c.max_mana } else { c.mana } as u32;
            c.pp.endurance = if full_end { c.max_end } else { c.endurance } as u32;
        } else {
            c.pp.cur_hp = hp.clamp(0, i64::from(u32::MAX)) as u32;
            c.pp.mana = c.mana as u32;
            c.pp.endurance = c.endurance as u32;
        }
        let now = unix_now();
        c.total_seconds_played = c
            .total_seconds_played
            .wrapping_add((now - c.pp.lastlogin as i64) as u32);
        c.pp.timePlayedMin = c.total_seconds_played / 60;
        // RestTimer: GetRestTimer() (the saved value while a mob hates us, else the time left)
        c.pp.RestTimer = c.get_rest_timer();
        // Save Mercs: the timer the merc's row keeps, and no mercenary info for a dead owner or one without
        // a merc
        let slot = c.merc_slot as usize;
        if c.merc_info[slot].merc_timer_remaining > merc_upkeep_ms {
            c.merc_info[slot].merc_timer_remaining = merc_upkeep_ms;
        }
        if c.merc_timer.enabled() {
            c.merc_info[slot].merc_timer_remaining = c.merc_timer.remaining();
        }
        if c.combat.dead || (c.merc_id == 0 && !c.merc_info[slot].is_suspended) {
            c.merc_info = Default::default();
        }
        c.pp.lastlogin = now as u32;
        c.tribute_save_state();
        if c.pp.hunger_level < 0 {
            c.pp.hunger_level = 0;
        }
        if c.pp.thirst_level < 0 {
            c.pp.thirst_level = 0;
        }
        // the profile mirrors the mob (MobState) at save time
        c.mob.fill_pp(&mut c.pp);
        let (cid, aid) = (c.character_id, c.account_id);
        let loaded = (c.data_loaded, c.currency_loaded, c.binds_loaded);
        let pp = std::mem::replace(&mut c.pp, Box::new(pod::zeroed()));
        let epp = c.epp.clone();
        let (exp_enabled, mail, ib) = (c.exp_enabled, c.mail_key_full.clone(), c.illusion_block);
        self.queue_buff_save(id).await;
        self.queue_ptimer_save(id).await;
        // the pet rows (character_pet_info, _buffs, _inventory)
        self.save_pet_info(id).await;
        self.queue_task_state(id).await;
        // Fixed vs C++: a table whose load failed is not saved (the C++ writes zeros over it).
        // The currency, binds and character row are queued together, in the C++ order.
        let ok = loaded.0;
        // the coin of a sale not answered yet is not in `pp`, and this row would take it back; the price
        // of a purchase that is then not stored has left `pp`, and this row would keep it
        let owed: std::sync::Arc<Vec<_>> =
            std::sync::Arc::new(self.cl(id).map_or_else(Vec::new, |c| {
                c.pending_sales
                    .iter()
                    .map(|s| (s.mark.clone(), u64::from(s.price), s.bought))
                    .collect()
            }));
        // changed in place: a second copy of the profile on the stack overflows it
        let mut job_pp = std::sync::Arc::new(*pp);
        if let Some(c) = self.entity.clients.get(&id)
            && let Some(job_pp) = std::sync::Arc::get_mut(&mut job_pp)
        {
            crate::trade::park_coin(job_pp, c.trade.coin);
        }
        let (epp, mail) = (std::sync::Arc::new(epp), std::sync::Arc::new(mail));
        self.writer
            .submit(cid, move |db| {
                let (mut pp, epp, mail) = (Box::new(*job_pp), epp.clone(), mail.clone());
                let owed = owed.clone();
                async move {
                    if loaded.1 {
                        // the sale's job is ahead in this character's queue: its answer is in
                        for (trade, copper, bought) in owed.iter() {
                            // a sale that was stored pays; a purchase that was not gives back
                            if trade.next_written().await == Some(!bought) {
                                crate::merchant::add_copper(&mut pp, *copper);
                            }
                        }
                        db.save_character_currency(cid, &mut pp).await;
                    }
                    if loaded.2 {
                        db.save_character_binds(cid, &pp).await;
                    }
                    db.save_character_tribute(cid, &pp).await;
                    if loaded.0 {
                        db.save_character_data(cid, aid, &pp, &epp, exp_enabled, &mail, ib)
                            .await;
                    }
                }
            })
            .await;
        if let Some(c) = self.cl(id) {
            c.pp = pp;
        }
        // Client::Save: SaveBotSettings
        if self.rules.b("Bots:Enabled") {
            self.client_save_bot_settings(id).await;
        }
        ok
    }

    /// ClientTaskState::SaveClientState through the write-behind queue (when the task system is on).
    pub(crate) async fn queue_task_state(&mut self, id: u16) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let cid = c.character_id;
        let record = self.rules.b("TaskSystem:RecordCompletedTasks");
        let record_optional = self.rules.b("TaskSystem:RecordCompletedOptionalActivities");
        let sqls =
            self.tasks
                .client_state_sql(&self.db, cid, &mut c.tasks, record, record_optional);
        if sqls.is_empty() {
            return;
        }
        let sqls = std::sync::Arc::new(sqls);
        self.writer
            .submit(cid, move |db| {
                let sqls = sqls.clone();
                async move {
                    for q in sqls.iter() {
                        db.raw(q).await;
                    }
                }
            })
            .await;
    }

    /// Buffs::save through the write-behind queue.
    /// PTimerList::Store, queued behind the character's earlier saves (the persistent timers: AA
    /// re-use and the like).
    pub(crate) async fn queue_ptimer_save(&mut self, id: u16) {
        let now = unix_now() as u32;
        let Some(c) = self.cl(id) else { return };
        let cid = c.character_id;
        let (stale, rows) = c.ptimers.take_store(cid, now);
        if stale.is_empty() && rows.is_empty() {
            return;
        }
        let data = std::sync::Arc::new((stale, rows));
        self.writer
            .submit(cid, move |db| {
                let data = data.clone();
                async move {
                    crate::ptimer::PTimers::write_store(&db, cid, data.0.clone(), data.1.clone())
                        .await;
                }
            })
            .await;
    }

    pub(crate) async fn queue_buff_save(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let cid = c.character_id;
        let Some(rows) = c.buffs.take_save_rows(cid) else {
            return;
        };
        let rows = std::sync::Arc::new(rows);
        self.writer
            .submit(cid, move |db| {
                let rows = rows.clone();
                async move {
                    let r = db
                        .save_buff_rows(
                            cid,
                            &rows,
                            Some(mysql_async::IsolationLevel::ReadCommitted),
                        )
                        .await;
                    crate::db::ok(r, "SaveBuffs");
                }
            })
            .await;
    }

    /// Client::SaveCharacterData (DoZoneSuccess): only the character_data row.
    pub async fn client_save_character_data(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        if !c.data_loaded {
            return;
        }
        c.mob.fill_pp(&mut c.pp);
        let (cid, aid, pp, epp) = (c.character_id, c.account_id, c.pp.clone(), c.epp.clone());
        let (exp_enabled, mail, ib) = (c.exp_enabled, c.mail_key_full.clone(), c.illusion_block);
        self.queue_buff_save(id).await;
        let (pp, epp, mail) = (
            std::sync::Arc::new(pp),
            std::sync::Arc::new(epp),
            std::sync::Arc::new(mail),
        );
        self.writer
            .submit(cid, move |db| {
                let (pp, epp, mail) = (pp.clone(), epp.clone(), mail.clone());
                async move {
                    db.save_character_data(cid, aid, &pp, &epp, exp_enabled, &mail, ib)
                        .await;
                }
            })
            .await;
    }

    /// Handle_OP_ClientUpdate (no boats, no maps/water in this port; a client controlled mob is the Eye of Zomm).
    pub fn handle_client_update(&mut self, id: u16, d: &[u8]) {
        // IsAIControlled: a feared client does not move itself
        if self.client_ai_controlled(id) {
            return;
        }
        // client_packet.cpp:4836: nor does a dead one
        if self.cl(id).is_some_and(|c| c.combat.dead) {
            return;
        }
        let sz = size_of::<PlayerPositionUpdateClient_Struct>();
        if d.len() != sz && d.len() != sz + 1 {
            log!(
                Error,
                "OP size error: OP_ClientUpdate expected:[{sz}] got:[{}]",
                d.len()
            );
            return;
        }
        let Some(ppu) = pod::read::<PlayerPositionUpdateClient_Struct>(d) else {
            return;
        };
        // NaN and infinity do not go into the character's row (the save fails) or to the other clients
        let finite = [
            ppu.x_pos,
            ppu.y_pos,
            ppu.z_pos,
            ppu.delta_x,
            ppu.delta_y,
            ppu.delta_z,
        ]
        .into_iter()
        .all(|v| v.abs() <= MAX_COORDINATE);
        if !finite {
            return;
        }
        let range = self.rules.i("Range:ClientPositionUpdates") as f32;
        let Some(c) = self.cl(id) else { return };
        if ppu.spawn_id != 0 && ppu.spawn_id != id {
            let controlled = c.combat.controlled_mob;
            let to = [
                ppu.x_pos,
                ppu.y_pos,
                ppu.z_pos,
                eq12_to_float(ppu.heading() as i32),
            ];
            let Some(npc) = self.entity.npcs.get_mut(&{ ppu.spawn_id }) else {
                return;
            };
            if npc.race == RACE_BOAT || npc.race == RACE_ROWBOAT {
                // a controllable boat: the delta of the steerer, the old position with it to the clients
                // near the boat (not the steerer; upstream builds the update before the move), then the move
                // Mob::SetDelta: the steered boat's delta
                npc.delta = [
                    ppu.delta_x,
                    ppu.delta_y,
                    ppu.delta_z,
                    eq10_to_float(ppu.delta_heading()),
                ];
                let (u, at) = (crate::zone_npcs::npc_position_update(npc), npc.position);
                let bytes = pod::to_vec(&u);
                for o in self.entity.clients.values_mut() {
                    let d: f32 = (0..3).map(|i| (o.position[i] - at[i]).powi(2)).sum();
                    if o.id != id && d < 300.0 * 300.0 && o.connected() {
                        o.queue(OP_ClientUpdate, bytes.clone());
                    }
                }
                self.gm_move_npc(ppu.spawn_id, to);
            } else if controlled != 0 && ppu.spawn_id == controlled {
                // an Eye of Zomm (any client controlled mob) follows the updates of the client
                self.gm_move_npc(controlled, to);
            }
            return;
        }
        // a client on a boat sends its position as an offset from the boat
        let (mut cx, mut cy, mut cz) = (ppu.x_pos, ppu.y_pos, ppu.z_pos);
        let mut new_heading = eq12_to_float(ppu.heading() as i32);
        if { ppu.vehicle_id } != 0 {
            match self.entity.npcs.get(&{ ppu.vehicle_id }) {
                None => log!(Error, "Can't find boat for client position offset."),
                Some(boat) if boat.turning => return,
                Some(boat) => {
                    let theta = (f64::from(boat.position[3]) * 360.0 / 512.0) % 360.0;
                    let thetar = theta * std::f64::consts::PI / 180.0;
                    let (sine, cosine) = (thetar.sin(), thetar.cos());
                    let (ox, oy) = (f64::from(cx), f64::from(cy));
                    // boat x is inverted (positive to the left), y is toward the heading
                    cx = boat.position[0] + (ox * cosine + oy * sine) as f32;
                    cy = boat.position[1] + (-ox * sine + oy * cosine) as f32;
                    cz += boat.position[2];
                    new_heading += boat.position[3];
                }
            }
        }
        let Some(c) = self.cl(id) else { return };
        if !std::mem::replace(&mut c.first_update_logged, true) {
            log!(
                Zoning,
                "First position update of [{}]: client x [{cx}] y [{cy}] z [{cz}], server x [{}] y [{}] z [{}]",
                String::from_utf8_lossy(&c.name),
                c.position[0],
                c.position[1],
                c.position[2]
            );
        }
        if c.buffs.rooted && [cx, cy, cz] != c.position[..3] {
            c.position[3] = new_heading;
            c.queue(OP_ClientUpdate, pod::to_vec(&c.make_spawn_update()));
            return;
        }
        // rewind point (for /rewind): stored on big moves
        let rx = (cx - c.rewind[0]) * (cx - c.rewind[0]);
        let ry = (cy - c.rewind[1]) * (cy - c.rewind[1]);
        if rx > 750.0 || ry > 750.0 {
            c.rewind = [c.position[0], c.position[1], c.position[2]];
        }
        if rx > 5000.0 || ry > 5000.0 {
            c.rewind = [cx, cy, cz];
        }
        let (prev_delta, prev_position) = (c.delta, c.position);
        self.cheat_movement_check(id, [cx, cy, cz]);
        // `if (IsDraggingCorpse()) DragCorpses();` (client_packet.cpp:4937) comes here, before the new position is taken: the
        // corpses are brought to where the client was; `drag_after_update` does it (this handler is not async)
        if let Some(c) = self.cl(id)
            && !c.dragged_corpses.is_empty()
        {
            c.drag_corpses_from = Some(prev_position);
        }
        self.quest_proximity_update(id, [cx, cy, cz]);
        // Skills:TrackingAutoRefreshSkillUps: a tracking client that moves may raise the skill
        let tracking_moved_xy = self
            .cl(id)
            .is_some_and(|c| c.position[0] != cx || c.position[1] != cy);
        let tracking_moved = tracking_moved_xy && self.cl(id).is_some_and(|c| c.tracking.id != 0);
        if tracking_moved
            && self.rules.b("Skills:TrackingAutoRefreshSkillUps")
            && self.roll_real(0.0, 100.0) < 70.0
        {
            const SKILL_TRACKING: usize = 53;
            self.check_increase_skill(id, SKILL_TRACKING, None, -20);
        }
        // Character:EnableAutoAFK: standing still makes the client idle, then AFK
        self.check_auto_idle_afk(id, [cx, cy, cz, new_heading]);
        // swimming trains Swimming; a rider that swims dismounts (Character:DismountWater)
        let swimming = tracking_moved_xy
            && self.zone.as_ref().is_some_and(|z| {
                z.spawns
                    .water
                    .as_ref()
                    .is_some_and(|w| w.in_liquid(&eq_map::Vec3::new(cx, cy, cz)))
            });
        if swimming {
            const SKILL_SWIMMING: usize = 50;
            self.check_increase_skill(id, SKILL_SWIMMING, None, -17);
            if self.rules.b("Character:DismountWater")
                && self.cl(id).is_some_and(|c| c.horse_id != 0)
            {
                self.set_horse_id(id, 0);
                self.buff_fade_by_effect(id, crate::horse::SE_SUMMON_HORSE, None);
            }
        }
        // client_packet.cpp:4978-5003, a step (x or y changed): a trader stops trading (4980; a buyer's end, 4984, is in
        // the OP_ClientUpdate arm of client_packet.rs, as the buyer toggle is async), hide is broken unless the client is
        // sneaking and the others are told it is visible again (AT_Invis 0) when it was not invisible besides, and the
        // /rewind lockout starts
        if self
            .cl(id)
            .is_some_and(|c| cy != c.position[1] || cx != c.position[0])
        {
            self.trader_end_trader_now(id);
            if let Some(c) = self.cl(id) {
                let broke = (c.combat.hidden || c.combat.improved_hidden) && !c.combat.sneaking;
                if broke {
                    c.combat.hidden = false;
                    c.combat.improved_hidden = false;
                }
                c.tracking.rewind_timer.start_change(30000, true);
                if broke && c.invisible == 0 {
                    let mut p = id.to_le_bytes().to_vec();
                    p.extend(3u16.to_le_bytes());
                    p.extend(0u32.to_le_bytes());
                    self.entity
                        .queue_clients(Some(id), true, OP_SpawnAppearance, &p);
                }
            }
        }
        let Some(c) = self.cl(id) else { return };
        // SetMoving clears m_Delta
        c.moving = !(cy == c.position[1] && cx == c.position[0]);
        c.delta = [0.0; 4];
        // CheckSendBulkNpcPositions() runs before the position is taken from the packet
        self.check_send_bulk_npc_positions(id, false);
        let Some(c) = self.cl(id) else { return };
        c.position = [cx, cy, cz, new_heading];
        c.delta = [
            ppu.delta_x,
            ppu.delta_y,
            ppu.delta_z,
            eq10_to_float(ppu.delta_heading()),
        ];
        // upstream reads prevAnimation from the packet, not the old value (#4975): an animation
        // change alone is never an update
        c.animation = ppu.animation() as i32;
        if c.position != prev_position || c.delta != prev_delta || c.delta != [0.0; 4] {
            let u = c.make_spawn_update();
            let hide = c.gm_hide_me;
            let b = pod::to_vec(&u);
            if hide {
                // QueueClientsStatus(this, .., Admin(), Max): clients at or above our status
                let admin = c.admin;
                for o in self.entity.clients.values_mut() {
                    if o.id != id && o.admin >= admin {
                        o.queue_connected(OP_ClientUpdate, b.clone());
                    }
                }
            } else {
                self.entity
                    .queue_close_clients(id, true, range, OP_ClientUpdate, &b);
            }
            // the group (or raid group) always gets it, also beyond the close range
            for o in self.far_group_members(id, range) {
                if let Some(c) = self.entity.clients.get_mut(&o) {
                    c.queue_connected(OP_ClientUpdate, b.clone());
                }
            }
        }
        self.check_region_type_changes(id);
        self.check_virtual_zone_lines(id);
    }

    /// Raid::QueueClients / Group::QueueClients with a negative distance (group only, not the
    /// sender): the members of the client's raid group, or else its group, in this zone that
    /// are at least `range` away.
    fn far_group_members(&self, id: u16, range: f32) -> Vec<u16> {
        let Some(me) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let name = String::from_utf8_lossy(&me.name).to_string();
        let members = if let Some(r) = self
            .raid_of_client(id)
            .and_then(|rid| self.raids.raids.get(&rid))
        {
            let g = r.group_of(&name);
            if g == crate::raids::RAID_GROUPLESS {
                return vec![];
            }
            r.members
                .iter()
                .filter(|m| m.group == g)
                .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                .collect()
        } else if let Some(gid) = self.group_id_of_client(id) {
            self.group_zone_clients(gid)
        } else {
            return vec![];
        };
        let at = me.position;
        members
            .into_iter()
            .filter(|o| *o != id)
            .filter(|o| {
                self.entity.clients.get(o).is_some_and(|c| {
                    let (dx, dy, dz) = (
                        c.position[0] - at[0],
                        c.position[1] - at[1],
                        c.position[2] - at[2],
                    );
                    dx * dx + dy * dy + dz * dz >= range * range
                })
            })
            .collect()
    }

    /// Client::CheckVirtualZoneLines: a zone point with `is_virtual` is a box (its width around x and y,
    /// from 10 below z up to its height) that sends whoever stands in it to its target.
    pub(crate) fn check_virtual_zone_lines(&mut self, id: u16) {
        let (Some(z), Some(c)) = (self.zone.as_ref(), self.entity.clients.get(&id)) else {
            return;
        };
        let [x, y, cz, _] = c.position;
        let hits: Vec<(u32, u32, [f32; 4])> = z
            .virtual_zone_point_list
            .iter()
            .filter(|p| {
                let half = p.width as f32 / 2.0;
                x > p.x - half
                    && x < p.x + half
                    && y > p.y - half
                    && y < p.y + half
                    && cz >= p.z - 10.0
                    && cz < p.z + p.height as f32
            })
            .map(|p| {
                (
                    p.target_zone_id,
                    p.target_instance,
                    [p.target_x, p.target_y, p.target_z, p.target_heading],
                )
            })
            .collect();
        for (zone_id, instance, to) in hits {
            self.move_pc(id, zone_id, instance, to);
        }
    }

    /// Handle_OP_Camp
    pub async fn handle_camp(&mut self, id: u16) {
        // a parcel window open: no camping (the C++ also stands the player up)
        if self.parcel_blocks_camp(id) {
            return;
        }
        self.stop_lfp(id);
        let fast_gm = self.rules.b("Character:EnableHackedFastCampForGM");
        let hook_delay = self.hooks.camp_delay_ms(self, id);
        let Some(c) = self.cl(id) else { return };
        if let Some(ms) = hook_delay {
            c.camp_timer.start(ms);
        } else if c.get_gm() {
            if fast_gm {
                c.camp_timer.start(100);
            } else {
                // Client::OnDisconnect(true), which ends in Disconnect(): the GM is saved, and as after OP_Logout the
                // reply waits for the save
                Box::pin(self.disconnect_cleanup(id, true)).await;
                crate::client_packet::heap(|| self.save_then_reply(id, "camp")).await;
            }
        } else {
            c.camp_timer.start(29000);
            // client_packet.cpp:4297
            let ms = (self.rules.i("Bots:CampTimer") as u32).wrapping_mul(1000);
            if self.rules.b("Bots:Enabled")
                && let Some(c) = self.cl(id)
            {
                c.bot_camp_timer.start(ms);
            }
        }
    }

    /// Client::OnDisconnect
    pub async fn on_disconnect(&mut self, id: u16, hard: bool) {
        Box::pin(self.disconnect_cleanup(id, hard)).await;
        // no flush: OP_Logout waited for the saves before its reply (the 58 waits of 50 bots
        // here held the loop 12 s in 3 minutes)
        if let Some(c) = self.cl(id) {
            c.queue(OP_LogoutReply, vec![]);
        }
    }

    /// `Client::OnDisconnect` without its OP_LogoutReply (a GM's /camp sends that once the saves are written)
    async fn disconnect_cleanup(&mut self, id: u16, hard: bool) {
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        // only a hard disconnect leaves the group: a client that zones keeps it
        if hard && self.hooks.leave_group_on_disconnect() {
            self.client_leave_group(id).await;
        }
        if hard {
            // client_process.cpp:697-700: GetMerc()->Save(), Depop()
            Box::pin(self.merc_save_and_depop(id)).await;
        }
        self.remove_all_auras(id).await;
        // a raid holds its members by name (nothing for MemberZoned to clear)
        self.trade_cancel_for(id, false).await;
        self.quest_clear_all_proximities(id);
        self.write_offline(id).await;
        // a client that zones stays a member online; one that logs out is offline
        if self.cl(id).is_some_and(|c| !c.zoning) {
            self.dz_set_member_status(cid, crate::dz_db::status::OFFLINE);
        }
        self.pe_empty(id, crate::player_events::kind::WENT_OFFLINE);
        // EVENT_DISCONNECT
        self.quest_event_player(crate::quest::Event::Disconnect, id, "");
        // what the script asked for (an item summoned, a flush of offers) happens as the C++ does it inside the event; left for
        // the next tick it found the client gone. The camp saved the character before this event (`instalog`), so what the
        // script changed is saved again (the C++ writes an item to the database as it is given)
        let script_asked = !self.quest_pending.is_empty();
        self.quest_flush().await;
        if script_asked {
            Box::pin(self.client_save(id, 0)).await;
        }
        self.record_stats(id).await;
    }

    /// The OP_MobHealth part of Mob::SendHPUpdate: whoever targets this client
    pub(crate) fn send_health_to_targeters(&mut self, id: u16, health: Option<Vec<u8>>) {
        let Some(h) = health else { return };
        self.queue_mob_health(id, &h);
        // the group and raid half of Mob::SendHPUpdate
        self.send_hp_packets_from(id);
    }

    /// Client::Process. False = remove the client (the caller then runs ~Client).
    pub async fn client_process(&mut self, id: u16) -> bool {
        let t_cp = self.timed().then(std::time::Instant::now);
        let established = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| self.net.as_ref().is_some_and(|n| n.established(&c.addr)));
        let Some(c) = self.cl(id) else { return false };
        c.cheat.client_process(crate::timer::current_time());
        if c.connected() || c.is_ld() {
            if c.combat
                .death_timer
                .as_mut()
                .is_some_and(crate::timer::Timer::check)
            {
                return false;
            }
            if !c.is_ld() && c.zoneinpacket_timer.check() {
                c.send_all_packets();
            }
            // RespawnFromHoverTimer: the window ran out, so the bind point
            if c.combat.dead
                && c.hover_timer
                    .as_mut()
                    .is_some_and(crate::timer::Timer::check)
            {
                Box::pin(self.respawn_from_hover(id, 0)).await;
            }
            // shield_timer: the /shield runs out
            if let Some(c) = self.cl(id)
                && c.combat.shield.timer.check()
            {
                self.shield_ability_finish(id);
            }
            // TrackingTimer: the way to what the player tracks
            if let Some(c) = self.cl(id)
                && c.tracking.id != 0
                && c.tracking.timer.check()
            {
                self.do_tracking(id);
            }
            // Warrior and Berserker frenzy: below Combat:BerserkerFrenzyStart percent of the hit points
            // until above Combat:BerserkerFrenzyEnd
            self.berserk_check(id);
            self.karma_tick(id).await;
            // auto attack counts as activity for the AFK timer
            if self.cl(id).is_some_and(|c| c.combat.auto_attack) {
                self.reset_afk_timer(id);
            }
            self.refresh_hott(id);
            let Some(c) = self.cl(id) else { return false };
            // hpupdate_timer: SendHPUpdate (it restarts the timer itself)
            if c.hpupdate_timer.check_reset(false) {
                let health = c.send_hp_update(false);
                self.send_health_to_targeters(id, health);
            }
            let Some(c) = self.cl(id) else { return false };
            if !c.combat.dead && !c.moving && c.position_update_timer.check() {
                // BroadcastPositionUpdate: the position to everyone else
                let b = pod::to_vec(&c.make_spawn_update());
                self.entity
                    .queue_clients(Some(id), true, OP_ClientUpdate, &b);
            }
            self.lazy_load_bank(id);
            let Some(c) = self.cl(id) else { return false };
            if c.mana_timer.check() {
                c.check_mana_end_update();
            }
            if let Some(c) = self.cl(id)
                && c.vitals.others_due != 0
            {
                let due = std::mem::take(&mut c.vitals.others_due);
                self.send_mana_end_to_others(id, due);
            }
            if let Some(c) = self.cl(id)
                && c.vitals.stats_sent != 0
            {
                let mask = std::mem::take(&mut c.vitals.stats_sent);
                let hooks = self.hooks.clone();
                hooks.self_stats_sent(self, id, mask);
            }
            let Some(c) = self.cl(id) else { return false };
            if c.linkdead_timer.check() {
                let cid = c.character_id;
                Box::pin(self.client_save(id, 0)).await;
                self.merc_save_and_depop(id).await;
                self.dz_set_member_status(cid, crate::dz_db::status::OFFLINE);
                return false;
            }
            self.feign_forget_tick(id);
            if self
                .cl(id)
                .is_some_and(|c| std::mem::take(&mut c.merc_level_update))
            {
                Box::pin(self.client_update_merc_level(id)).await;
            }
            // UpdateMercTimer and CheckMercSuspendTimer
            if self.entity.clients.get(&id).is_some_and(|c| c.merc_id != 0) {
                Box::pin(self.update_merc_timer(id)).await;
            }
            if self.entity.clients.get(&id).is_some_and(|c| {
                let i = &c.merc_info[c.merc_slot as usize];
                i.merc_template_id != 0 && i.is_suspended
            }) {
                self.check_merc_suspend_timer(id);
            }
            Box::pin(self.bind_wound_tick(id)).await;
            let bots_on = self.rules.b("Bots:Enabled");
            let Some(c) = self.cl(id) else { return false };
            // client_process.cpp:187: the bots camp when their timer runs out
            if bots_on && c.bot_camp_timer.check() {
                self.bot_order_camp_all(id, 0).await;
            }
            let Some(c) = self.cl(id) else { return false };
            if c.camp_timer.check() {
                // LeaveGroup, then Save
                Box::pin(self.client_leave_group(id)).await;
                Box::pin(self.client_save(id, 0)).await;
                self.merc_save_and_depop(id).await;
                let Some(c) = self.cl(id) else { return false };
                c.instalog = true;
                c.camp_timer.disable();
            }
            let Some(c) = self.cl(id) else { return false };
            if c.charm_update_timer.check() {
                self.calc_item_scale(id);
            }
            let Some(c) = self.cl(id) else { return false };
            // this is independent of the tick timer
            if c.consume_food_timer.check() {
                self.do_stamina_hunger_update(id);
            }
            let Some(c) = self.cl(id) else { return false };
            if c.tic_timer.check() {
                self.sync_consume_timer(id);
                self.meditate_skill_check(id);
                // CalcMaxHP/Mana/Endurance, CalcRestState and the three regens (not while dead)
                let blocked = self.rest_blocked(id);
                // the zone's fast regen divisors (zone.fast_regen_hp, _mana, _endurance) for the sitting regen floor
                let fast = self.zone.as_ref().map(|z| {
                    let n = &z.newzone_data;
                    [n.fast_regen_hp, n.fast_regen_mana, n.fast_regen_endurance]
                });
                let health = {
                    let (data, rules) = (&self.combat_data, &self.rules);
                    self.entity.clients.get_mut(&id).and_then(|c| {
                        if let Some(f) = fast {
                            c.vitals.fast_regen = f;
                        }
                        c.vitals_tic(data, rules, blocked)
                    })
                };
                self.send_health_to_targeters(id, health);
                let t = self.timed().then(std::time::Instant::now);
                Box::pin(self.tic_tribute_and_fishing(id)).await;
                let Some(c) = self.cl(id) else { return false };
                if c.autosave_timer.check() {
                    Box::pin(self.client_save(id, 0)).await;
                    self.phase("client autosave (client_save)", t);
                }
                let t = self.timed().then(std::time::Instant::now);
                Box::pin(self.inv_snapshot_if_due(id)).await;
                self.phase("client inventory snapshot check", t);
                let Some(c) = self.cl(id) else { return false };
                // the drink wears off: a point each tic (not while dead)
                if !c.combat.dead && c.pp.intoxication > 0 {
                    c.pp.intoxication -= 1;
                }
                let hooks = self.hooks.clone();
                Box::pin(hooks.client_tick(self, id)).await;
            }
            if self.cl(id).is_some_and(|c| c.item_quest_timer.check()) {
                self.item_timer_check(id);
            }
            if let Some(pos) = self.cl(id).and_then(|c| c.explore_at.take()) {
                Box::pin(self.handle_task_explore(id, pos)).await;
            }
            let task_periodic = self.cl(id).is_some_and(|c| c.task_periodic_timer.check());
            if task_periodic {
                Box::pin(self.task_periodic_checks(id)).await;
            }
        }
        let Some(c) = self.cl(id) else { return false };
        // Fixed vs C++: a client whose zone change was granted leaves as a zoning client however its end is
        // seen first: its OP_DeleteSpawn (below, in the packets), its stream closing, or world's drop. It goes
        // on to world as soon as world answers, which may be before this tick: the branches here are a hard
        // disconnect, which takes it out of its group and leaves its bots and mercenary behind.
        let departing = c.zoning && matches!(c.zone_request, ZoneRequest::Granted(_));
        match c.client_state {
            _ if departing => {}
            ClientState::Kicked => {
                Box::pin(self.client_save(id, 0)).await;
                Box::pin(self.on_disconnect(id, true)).await;
                log!(Info, "Client disconnected (cs=k): {}", self.name_of(id));
                return false;
            }
            // an OP_Logout or GM camp whose saves were written since: upstream disconnects inside the packet's own
            // Process, whose end (client_process.cpp:622-671) takes a camped, zoning or GM client out without the
            // instant camp check below
            ClientState::Disconnected
                if c.logout_saved && (c.instalog || c.zoning || c.get_gm()) =>
            {
                let zoning = c.zoning;
                self.group_hears_it_go(id, zoning).await;
                Box::pin(self.on_disconnect(id, false)).await;
                return false;
            }
            ClientState::Disconnected => {
                Box::pin(self.on_disconnect(id, true)).await;
                log!(Info, "Client disconnected (cs=d): {}", self.name_of(id));
                self.pe_possible_hack(id, "/MQInstantCamp: Possible instant camp disconnect");
                return false;
            }
            ClientState::Error => {
                Box::pin(self.on_disconnect(id, true)).await;
                log!(Info, "Client disconnected (cs=e): {}", self.name_of(id));
                return false;
            }
            _ => {}
        }
        let Some(c) = self.cl(id) else { return false };
        if !departing && c.client_state != ClientState::LinkDead && !established {
            let admin = c.admin;
            Box::pin(self.on_disconnect(id, true)).await;
            log!(Info, "Client linkdead: {}", self.name_of(id));
            let ld_ms = self.rules.i("Zone:ClientLinkdeadMS") as u32;
            if admin > crate::chat::STATUS_GM_ADMIN {
                return false;
            }
            let Some(c) = self.cl(id) else { return false };
            if !c.linkdead_timer.enabled() {
                c.linkdead_timer.start(ld_ms);
                c.client_state = ClientState::LinkDead;
                self.send_appearance(id, 18, 1, false); // AppearanceType::Linkdead
                let cid = self.cl(id).map_or(0, |c| c.character_id);
                self.dz_set_member_status(cid, crate::dz_db::status::LINKDEAD);
                self.client_linkdead_ai_start(id);
            }
        }
        self.phase("cp: timers and state", t_cp);
        let t_cp = self.timed().then(std::time::Instant::now);
        // the stream's packets
        let addr = match self.cl(id) {
            Some(c) => c.addr,
            None => return false,
        };
        if let Some(c) = self.cl(id) {
            c.early_taken = 0;
        }
        // (a dropped client's packets are not read)
        if self
            .cl(id)
            .is_some_and(|c| c.client_state != ClientState::Kicked)
        {
            self.client_packets(id, None, false).await;
        }
        self.phase("cp: packets", t_cp);
        Box::pin(self.client_after_packets(id, addr)).await
    }

    /// The end of Client::Process, after its packets: a client that one of them kicked, or whose stream
    /// closed, leaves. False = remove the client.
    pub(crate) async fn client_after_packets(
        &mut self,
        id: u16,
        addr: std::net::SocketAddr,
    ) -> bool {
        let established = self.net.as_ref().is_some_and(|n| n.established(&addr));
        let Some(c) = self.cl(id) else { return false };
        if c.client_state != ClientState::LinkDead
            && (matches!(
                c.client_state,
                ClientState::Error | ClientState::Disconnected | ClientState::Kicked
            ) || !established)
        {
            let (kicked, zoning, instalog, gm) = (
                c.client_state == ClientState::Kicked,
                c.zoning,
                c.instalog,
                c.get_gm(),
            );
            if !kicked && !zoning && !instalog {
                Box::pin(self.client_save(id, 0)).await;
            }
            let Some(c) = self.cl(id) else { return false };
            c.client_state = ClientState::LinkDead;
            if zoning || instalog || gm {
                self.group_hears_it_go(id, zoning).await;
                Box::pin(self.on_disconnect(id, false)).await;
                return false;
            }
            // Client::LinkDead: the group hears it (Chat::Yellow) before the member leaves it.
            let name = self.name_of(id);
            self.message_group_type(id, 15, &format!("{name} has gone linkdead."));
            let ld_ms = self.rules.i("Zone:ClientLinkdeadMS") as u32;
            if let Some(c) = self.cl(id) {
                c.linkdead_timer.start(ld_ms);
                c.client_state = ClientState::LinkDead;
            }
            self.send_appearance(id, 18, 1, false);
            // LinkDead() says LinkDead, then OnDisconnect(true) has the last word: Offline
            let cid = self.cl(id).map_or(0, |c| c.character_id);
            self.dz_set_member_status(cid, crate::dz_db::status::LINKDEAD);
            Box::pin(self.on_disconnect(id, true)).await;
            self.client_linkdead_ai_start(id);
        }
        true
    }

    /// Inside `Client::Process`'s tic (`tic_timer.Check() && !dead`): the tribute timer re-activates the tribute and
    /// the fishing timer brings the line in, so both wait for the tic and neither runs while dead.
    async fn tic_tribute_and_fishing(&mut self, id: u16) {
        if self.cl(id).is_none_or(|c| c.combat.dead) {
            return;
        }
        self.tribute_timer_tick(id).await;
        if self.cl(id).is_some_and(|c| c.fishing_timer.check()) {
            Box::pin(self.go_fish(id, false, true)).await;
        }
    }

    /// The group part of `Client::Process` for a client that zones, logs out or is a GM whose connection ended:
    /// the group hears it; a client that logs out leaves the group, one that zones keeps its place (`MemberZoned`).
    pub(crate) async fn group_hears_it_go(&mut self, id: u16, zoning: bool) {
        let name = self.name_of(id);
        if self.groups.get_group_by_client_name(&name).is_none() {
            return;
        }
        if zoning {
            self.message_group_type(id, 15, &format!("{name} left the zone."));
            // the merc comes back with its owner in the next zone
            if let Some(m) = self.get_merc(id) {
                self.merc_leave_group(m).await;
            }
        } else {
            self.message_group_type(id, 15, &format!("{name} logged out."));
            self.client_leave_group(id).await;
        }
    }

    /// ~Client (client.cpp:771): who leaves from the respawn window is saved at the bind point.
    pub(crate) fn hover_to_bind(&mut self, id: u16) {
        if let Some(c) = self.cl(id)
            && c.hover_timer.is_some()
        {
            let b = c.pp.binds[0];
            c.pp.zone_id = b.zone_id as _;
            c.pp.zoneInstance = b.instance_id as _;
            c.position = [b.x, b.y, b.z, c.position[3]];
            c.logout_saved = false;
        }
    }

    /// Client::~Client (and EntityList::RemoveMob / Mob::~Mob): who-list removal, the final save,
    /// the OP_DeleteSpawn to everyone else, the auth entry and the stream.
    pub async fn client_destroy(&mut self, id: u16) {
        // a stale id (the client was rekeyed by its death, the corpse owns the old id) names no
        // client: removing it would take the corpse out of the zone
        if !self.entity.clients.contains_key(&id) {
            return;
        }
        // removing the client drops what is queued for it: that is done first, and again after the hook. Either
        // can kill the client, which leaves this id to its corpse; a later pass of the client removes it
        self.run_script_actions().await;
        if !self.entity.clients.contains_key(&id) {
            return;
        }
        let hooks = self.hooks.clone();
        hooks.client_dropped(self, id).await;
        self.run_script_actions().await;
        if !self.entity.clients.contains_key(&id) {
            return;
        }
        if let Some(c) = self.cl(id)
            && c.conn_state != ConnState::ClientConnectFinished
        {
            log!(
                Debug,
                "Client [{}] was destroyed before reaching the connected state: {:?}",
                String::from_utf8_lossy(&c.name),
                c.conn_state
            );
        }
        // ~Client: a member that leaves the game, not one that zones, is offline
        if let Some((cid, name, gid)) = self
            .cl(id)
            .filter(|c| c.is_in_a_guild() && !c.zoning)
            .map(|c| (c.character_id, c.name.clone(), c.guild_id))
        {
            self.queue_member_online(cid, false).await;
            crate::guilds::GuildManager::send_member_update_to_world(
                &self.world,
                &name,
                gid,
                0,
                crate::unix_now() as u32,
            );
        }
        self.client_update_who(id, 2);
        // ~Client: m_tradeskill_object->Close(), before the last save
        self.close_object_of(id).await;
        // ~Client: the parcel window's coin goes back
        self.do_parcel_cancel(id).await;
        // ~Client: a trader stops trading
        if self.cl(id).is_some_and(|c| c.bazaar.trader) {
            self.trader_end_trader(id).await;
        }
        self.buyer_mode_off_if_active(id).await;
        // ~Client: SaveCharacterEXPModifier
        self.save_exp_modifier(id).await;
        self.hover_to_bind(id);
        // a logout already saved (and waited for the writer): saving again only queues work
        if !self.cl(id).is_some_and(|c| c.logout_saved) {
            self.client_save(id, 2).await;
            if let Some(cid) = self.cl(id).map(|c| c.character_id) {
                self.saves_unflushed.insert(cid);
            }
        }
        // the last save is queued: a zone of this process the character went to may read now (after
        // the shared queue wrote it)
        if let Some(cid) = self.cl(id).map(|c| c.character_id)
            && let Some(h) = &self.handoffs
        {
            h.left(cid);
        }
        if self.rules.b("Bots:Enabled") {
            self.bot_process_owner_ref_delete(id).await;
        }
        self.pet_owner_left(id).await;
        // ~Client: the horse goes with its rider
        self.set_horse_id(id, 0);
        // ~Client: and the mercenary with its owner (camp and linkdead have saved it already)
        if let Some(m) = self.get_merc(id) {
            self.merc_depop(m).await;
        }
        // Mob::~Mob: CreateDespawnPacket(Decay = !IsCorpse()) to everyone else, scrubbed once
        let Some(c) = self.remove_entity(id, Some(1)).client else {
            return;
        };
        self.numclients = self.numclients.saturating_sub(1);
        if let Some(z) = self.zone.as_mut() {
            // RemoveAuth(GetName(), lskey)
            z.client_auth_list.retain(|a| {
                !(a.charname.eq_ignore_ascii_case(&c.name)
                    && a.lskey.eq_ignore_ascii_case(&c.lskey))
            });
        }
        // No flush here: the camp/logout path and the zone change already waited for the saves
        // before they told the client or world (a flush here held the loop for the final save,
        // 5-10 ms per drop in the soak); the zone-in of the same character flushes its own jobs.
        self.release_stream(&c);
        log!(Info, "Dropping client: Process=false, port=[{}]", c.port);
    }

    /// eqs->Close(); ReleaseFromUse(): whatever is queued goes first.
    pub fn release_stream(&mut self, c: &Client) {
        if let Some(n) = self.net.as_mut() {
            for (op, d) in &c.outbox {
                n.send(&c.addr, *op, d, Some(&c.items.refs), &c.extra_aa);
            }
            n.close(&c.addr);
        }
    }

    /// Move a client's outbox onto its stream (and close it when asked).
    pub fn pump_client(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let out = std::mem::take(&mut c.outbox);
        let close = std::mem::take(&mut c.close_stream);
        let addr = c.addr;
        // the item packets just queued point into this; nothing references it once sent
        let refs = std::mem::take(&mut c.items.refs);
        let extra_aa = c.extra_aa.clone();
        if let Some(n) = self.net.as_mut() {
            for (op, d) in out {
                n.send(&addr, op, &d, Some(&refs), &extra_aa);
            }
            if close {
                n.close(&addr);
            }
        }
    }

    pub fn pump_all(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            self.pump_client(id);
        }
    }

    /// The packet loop of Client::Process: what the client's stream holds, in order, up to and including
    /// the first `until`; `early` (between ticks) only the clicks at its head.
    pub(crate) async fn client_packets(
        &mut self,
        id: u16,
        until: Option<eq_rof2::EmuOp>,
        early: bool,
    ) {
        let Some(addr) = self.cl(id).map(|c| c.addr) else {
            return;
        };
        loop {
            // Fixed vs C++: while world has not answered the zone request, the client's packets stay in the
            // stream. OP_DeleteSpawn's OP_LogoutReply would end the client before world's OP_ZoneChange; an
            // item move would save behind the flush the request waits for, and the next zone process would
            // read the item where it was; a later zone change (bind, summon) runs if world refuses.
            let request = self.cl(id).map(|c| c.zone_request);
            if request.is_some_and(|r| r.open()) {
                break;
            }
            if early && !self.click_next(id) {
                break;
            }
            let p = self.net.as_mut().and_then(|n| n.pop(&addr));
            let Some((op, d, wire)) = p else { break };
            // granted: the client only leaves. A repeated OP_ZoneChange would be a cheat report and a cancel.
            if request.is_some_and(|r| r.just_granted()) && op != OP_DeleteSpawn {
                continue;
            }
            if early && let Some(c) = self.cl(id) {
                c.early_taken += 1;
            }
            let t = self.timed().then(std::time::Instant::now);
            let cpu0 = self
                .loop_stats
                .is_some()
                .then(crate::loop_stats::thread_cpu);
            let ok = self.handle_packet_wire(id, op, &d, wire).await;
            if let Some(t) = t {
                let us = t.elapsed().as_micros() as u32;
                if let Some(st) = &self.loop_stats {
                    let mut st = st.lock().unwrap();
                    st.handlers.entry(op.0).or_default().push(us);
                    if let Some(cpu0) = cpu0 {
                        st.handlers_cpu.entry(op.0).or_default().push(
                            crate::loop_stats::thread_cpu()
                                .saturating_sub(cpu0)
                                .as_micros() as u32,
                        );
                    }
                }
                if let Some(m) = &self.metrics {
                    m.opcode_in(op.name(), us as u64);
                }
            }
            if !ok {
                break;
            }
            self.pump_client(id);
            if Some(op) == until {
                break;
            }
        }
    }

    /// EntityList::MobProcess for the clients.
    pub async fn process_clients(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            // gone or rekeyed since the snapshot (a death moves the client to a new id)
            if !self.entity.clients.contains_key(&id) {
                continue;
            }
            let t = self.timed().then(std::time::Instant::now);
            let alive = Box::pin(self.client_process(id)).await;
            self.phase("pc: client_process", t);
            let t = self.timed().then(std::time::Instant::now);
            if !alive {
                Box::pin(self.client_destroy(id)).await;
                self.phase("pc: client_destroy", t);
            } else {
                Box::pin(self.client_melee_tick(id)).await;
                Box::pin(self.auto_fire_tick(id)).await;
                self.phase("pc: client_melee_tick", t);
            }
        }
        let t = self.timed().then(std::time::Instant::now);
        self.pump_all();
        self.phase("pc: pump_all", t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::itest::{dead_db, server};

    /// Client::Process, the 6 s tic: intoxication goes down by one (not while dead). (Before: nothing
    /// lowered it, so a drunk character stayed drunk until the next zone.)
    #[tokio::test]
    async fn intoxication_wears_off_a_point_each_tic() {
        crate::timer::set_for_test(1000);
        let (mut s, _rx) = server(0, dead_db(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        {
            let c = s.cl(id).unwrap();
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.pp.intoxication = 2;
        }
        s.client_process(id).await;
        assert_eq!({ s.entity.clients[&id].pp.intoxication }, 2, "no tic yet");
        crate::timer::set_for_test(1000 + 6001);
        s.client_process(id).await;
        assert_eq!({ s.entity.clients[&id].pp.intoxication }, 1);
        // a dead character stays as drunk as it died
        s.cl(id).unwrap().combat.dead = true;
        crate::timer::set_for_test(1000 + 12_002);
        s.client_process(id).await;
        assert_eq!({ s.entity.clients[&id].pp.intoxication }, 1);
    }

    /// Handle_OP_ClientUpdate (upstream #4975): the broadcast follows the position and delta, a
    /// new animation alone is not an update, and a non-zero delta always is.
    #[tokio::test]
    async fn client_update_broadcasts_only_on_position_or_delta_change() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        let b = s.client_new("127.0.0.1:2".parse().unwrap());
        s.cl(b).unwrap().client_state = ClientState::Connected;
        let mut ppu: PlayerPositionUpdateClient_Struct = pod::zeroed();
        ppu.spawn_id = a;
        let send = |s: &mut Server, ppu: &PlayerPositionUpdateClient_Struct| {
            s.cl(b).unwrap().outbox.clear();
            s.handle_client_update(a, pod::bytes(ppu));
            s.cl(b).unwrap().outbox.len()
        };
        // same place, delta 0, animation 0: nothing
        assert_eq!(send(&mut s, &ppu), 0);
        // an animation change on its own: nothing
        ppu.set_animation(5);
        assert_eq!(send(&mut s, &ppu), 0);
        // a new position
        ppu.x_pos = 10.0;
        assert_eq!(send(&mut s, &ppu), 1);
        // the same position again: nothing
        assert_eq!(send(&mut s, &ppu), 0);
        // a delta, even without a move, is an update (and again while it stays non-zero)
        ppu.delta_x = 1.0;
        assert_eq!(send(&mut s, &ppu), 1);
        assert_eq!(send(&mut s, &ppu), 1);
        // the delta going back to zero is a change too
        ppu.delta_x = 0.0;
        assert_eq!(send(&mut s, &ppu), 1);
        assert_eq!(send(&mut s, &ppu), 0);
    }
    /// client_packet.cpp:4988-5002: a step breaks hide (and improved hide) unless the client is sneaking, and the others
    /// are told it is visible again (OP_SpawnAppearance, AT_Invis 0) unless it is invisible besides; standing still keeps it.
    #[tokio::test]
    async fn a_step_breaks_hide_unless_sneaking() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        let b = s.client_new("127.0.0.1:2".parse().unwrap());
        s.cl(b).unwrap().client_state = ClientState::Connected;
        let mut ppu: PlayerPositionUpdateClient_Struct = pod::zeroed();
        ppu.spawn_id = a;
        let appearances = |s: &mut Server| {
            s.cl(b)
                .unwrap()
                .outbox
                .drain(..)
                .filter(|(o, _)| *o == OP_SpawnAppearance)
                .count()
        };
        let hide = |s: &mut Server| {
            let c = s.cl(a).unwrap();
            (c.combat.hidden, c.combat.improved_hidden) = (true, true);
        };
        // no step: still hidden
        hide(&mut s);
        s.handle_client_update(a, pod::bytes(&ppu));
        assert!(s.entity.clients[&a].combat.hidden);
        // a step while sneaking keeps it
        s.cl(a).unwrap().combat.sneaking = true;
        ppu.x_pos = 5.0;
        s.handle_client_update(a, pod::bytes(&ppu));
        assert!(s.entity.clients[&a].combat.hidden && s.entity.clients[&a].combat.improved_hidden);
        // a step without sneaking breaks both and tells the others once
        s.cl(a).unwrap().combat.sneaking = false;
        ppu.y_pos = 5.0;
        appearances(&mut s);
        s.handle_client_update(a, pod::bytes(&ppu));
        let c = &s.entity.clients[&a];
        assert!(!c.combat.hidden && !c.combat.improved_hidden);
        assert_eq!(appearances(&mut s), 1);
        // an invisible client says nothing
        hide(&mut s);
        s.cl(a).unwrap().invisible = 1;
        ppu.x_pos = 9.0;
        s.handle_client_update(a, pod::bytes(&ppu));
        assert!(!s.entity.clients[&a].combat.hidden);
        assert_eq!(appearances(&mut s), 0);
    }

    /// client_packet.cpp:4980 and 5003: a step ends trader mode and starts the /rewind lockout; standing still does neither.
    #[tokio::test]
    async fn a_step_ends_trader_mode_and_starts_the_rewind_lockout() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        let mut ppu: PlayerPositionUpdateClient_Struct = pod::zeroed();
        ppu.spawn_id = a;
        s.cl(a).unwrap().bazaar.trader = true;
        s.handle_client_update(a, pod::bytes(&ppu));
        assert!(s.entity.clients[&a].bazaar.trader, "no step");
        assert!(!s.entity.clients[&a].tracking.rewind_timer.enabled());
        ppu.y_pos = 3.0;
        s.handle_client_update(a, pod::bytes(&ppu));
        assert!(!s.entity.clients[&a].bazaar.trader, "a step ends trading");
        assert!(s.entity.clients[&a].tracking.rewind_timer.enabled());
    }

    /// `Handle_OP_ClientUpdate` (client_packet.cpp:4836) does nothing for a dead client. Before, it moved it.
    #[tokio::test]
    async fn a_dead_clients_position_update_is_ignored() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        s.cl(a).unwrap().combat.dead = true;
        let mut ppu: PlayerPositionUpdateClient_Struct = pod::zeroed();
        ppu.spawn_id = a;
        ppu.y_pos = 3.0;
        s.handle_client_update(a, pod::bytes(&ppu));
        assert_eq!(s.entity.clients[&a].position[1], 0.0);
    }

    /// `Handle_OP_ClientUpdate` (client_packet.cpp:4984): a step ends buyer mode; turning does not. Before, a buyer who
    /// walked away stayed in buyer mode.
    #[tokio::test]
    async fn a_step_ends_buyer_mode() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        s.cl(a).unwrap().client_state = ClientState::Connected;
        s.cl(a).unwrap().buyer.active = true;
        let mut ppu: PlayerPositionUpdateClient_Struct = pod::zeroed();
        ppu.spawn_id = a;
        s.handle_connected(a, eq_rof2::ops::OP_ClientUpdate, pod::bytes(&ppu))
            .await;
        assert!(s.entity.clients[&a].buyer.active, "no step");
        ppu.y_pos = 3.0;
        s.handle_connected(a, eq_rof2::ops::OP_ClientUpdate, pod::bytes(&ppu))
            .await;
        assert!(!s.entity.clients[&a].buyer.active, "a step ends it");
    }

    /// Group::QueueClients (Handle_OP_ClientUpdate): a group member beyond
    /// Range:ClientPositionUpdates still gets the update, a stranger that far does not.
    /// Before, only the clients in range were sent it.
    #[tokio::test]
    async fn client_update_reaches_far_group_members() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let ids: Vec<u16> = [&b"Aaa"[..], b"Bbb", b"Ccc"]
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let id = s.client_new(format!("127.0.0.1:{}", i + 1).parse().unwrap());
                let c = s.cl(id).unwrap();
                c.client_state = ClientState::Connected;
                c.name = n.to_vec();
                if i > 0 {
                    c.position = [5000.0, 0.0, 0.0, 0.0];
                }
                id
            })
            .collect();
        let mut g = crate::groups::Group::new(9, "Aaa".into());
        g.add_member("Aaa".into(), 1, false);
        g.add_member("Bbb".into(), 2, false);
        s.groups.groups.insert(9, g);
        let mut ppu: PlayerPositionUpdateClient_Struct = pod::zeroed();
        ppu.spawn_id = ids[0];
        ppu.x_pos = 10.0;
        s.handle_client_update(ids[0], pod::bytes(&ppu));
        let got = |s: &Server, id: u16| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_ClientUpdate)
                .count()
        };
        assert_eq!(got(&s, ids[1]), 1, "the far group member");
        assert_eq!(got(&s, ids[2]), 0, "a far stranger");
    }
}

#[cfg(test)]
mod hover_tests {
    use super::*;

    /// ~Client (client.cpp:771): who drops while the respawn window is open is saved at the bind point, also
    /// after a logout that already saved. Before, at the place of death.
    #[tokio::test]
    async fn leaving_from_the_respawn_window_saves_the_bind_point() {
        let tables = [
            ("character_data", "1=0"),
            ("character_currency", "1=0"),
            ("character_bind", "1=0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            db.raw(&format!(
                "INSERT INTO {} (id, account_id, name) VALUES (4244, 1, 'Hoverer')",
                db.t("character_data")
            ))
            .await;
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = 4244;
            c.account_id = 1;
            c.client_data_loaded = true;
            c.data_loaded = true;
            c.logout_saved = true;
            c.hover_timer = Some(crate::timer::Timer::new(60_000));
            c.pp.zone_id = 2;
            c.pp.binds[0].zone_id = 202;
            c.pp.binds[0].x = 11.0;
            c.position = [1.0, 2.0, 3.0, 4.0];
            let id = s.entity.add_client(c);
            s.client_destroy(id).await;
            s.writer.flush(4244).await.unwrap();
            let rows = db
                .raw(&format!(
                    "SELECT zone_id, x FROM {} WHERE id = 4244",
                    db.t("character_data")
                ))
                .await;
            assert_eq!(rows[0][0].as_deref(), Some(b"202".as_slice()));
            assert_eq!(rows[0][1].as_deref(), Some(b"11".as_slice()));
        })
        .await;
    }

    #[tokio::test]
    async fn a_zone_shutdown_saves_the_respawn_window_at_the_bind_point() {
        let tables = [
            ("character_data", "1=0"),
            ("character_currency", "1=0"),
            ("character_bind", "1=0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            db.raw(&format!(
                "INSERT INTO {} (id, account_id, name) VALUES (4244, 1, 'Hoverer')",
                db.t("character_data")
            ))
            .await;
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = 4244;
            c.account_id = 1;
            c.client_data_loaded = true;
            c.data_loaded = true;
            c.logout_saved = true;
            c.hover_timer = Some(crate::timer::Timer::new(60_000));
            c.pp.zone_id = 2;
            c.pp.binds[0].zone_id = 202;
            c.pp.binds[0].x = 11.0;
            c.position = [1.0, 2.0, 3.0, 4.0];
            s.entity.add_client(c);
            s.save_and_world_kick_all().await;
            s.writer.flush(4244).await.unwrap();
            let rows = db
                .raw(&format!(
                    "SELECT zone_id, x FROM {} WHERE id = 4244",
                    db.t("character_data")
                ))
                .await;
            assert_eq!(rows[0][0].as_deref(), Some(b"202".as_slice()));
            assert_eq!(rows[0][1].as_deref(), Some(b"11".as_slice()));
        })
        .await;
    }
}

#[cfg(test)]
mod boat_tests {
    use super::*;
    use crate::spell_effects::tests::zone_fixture;

    fn ppu(spawn: u16, vehicle: u16, x: f32, y: f32) -> Vec<u8> {
        let mut p: PlayerPositionUpdateClient_Struct = pod::zeroed();
        p.spawn_id = spawn;
        p.vehicle_id = vehicle;
        p.x_pos = x;
        p.y_pos = y;
        p.delta_x = 2.0;
        pod::bytes(&p).to_vec()
    }

    /// Handle_OP_ClientUpdate for a controllable boat: the steerer's delta and position move the boat,
    /// the clients near it (not the steerer) get its update.
    #[tokio::test]
    async fn the_steerers_updates_move_a_controllable_boat() {
        let (mut s, steer, boat) = zone_fixture();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let watcher = s.entity.add_client(c);
        s.entity.npcs.get_mut(&boat).unwrap().race = RACE_BOAT;
        s.cl(steer).unwrap().outbox.clear();
        s.cl(watcher).unwrap().outbox.clear();
        s.handle_client_update(steer, &ppu(boat, 0, 50.0, 60.0));
        let n = &s.entity.npcs[&boat];
        assert_eq!(
            (n.position[0], n.position[1], n.delta[0]),
            (50.0, 60.0, 2.0)
        );
        let count = |s: &mut Server, id| {
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_ClientUpdate)
                .count()
        };
        // the near-update (old position) and the move; the steerer gets only the move
        assert_eq!(count(&mut s, watcher), 2);
        assert_eq!(count(&mut s, steer), 1);
        // a plain NPC that is not the client's controlled mob is not moved
        s.entity.npcs.get_mut(&boat).unwrap().race = 1;
        s.handle_client_update(steer, &ppu(boat, 0, 70.0, 70.0));
        assert_eq!(s.entity.npcs[&boat].position[0], 50.0);
    }

    /// A client on a boat sends its position as an offset turned by the boat's heading.
    #[tokio::test]
    async fn a_client_on_a_boat_is_placed_by_the_boats_offset() {
        let (mut s, rider, boat) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&boat).unwrap();
            n.position = [100.0, 200.0, 5.0, 128.0]; // a quarter turn
        }
        s.handle_client_update(rider, &ppu(rider, boat, 10.0, 0.0));
        let c = &s.entity.clients[&rider];
        assert!((c.position[0] - 100.0).abs() < 0.01, "{:?}", c.position);
        assert!((c.position[1] - 190.0).abs() < 0.01, "{:?}", c.position);
        assert_eq!(c.position[2], 5.0);
        assert_eq!(c.position[3], 128.0);
        // a missing boat: the raw position is used
        s.handle_client_update(rider, &ppu(rider, 999, 3.0, 4.0));
        assert_eq!(s.entity.clients[&rider].position[0], 3.0);
        // a turning boat: the update is dropped
        s.entity.npcs.get_mut(&boat).unwrap().turning = true;
        s.handle_client_update(rider, &ppu(rider, boat, 7.0, 7.0));
        assert_eq!(s.entity.clients[&rider].position[0], 3.0);
    }
}

#[cfg(test)]
mod flush_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use crate::itest::{dead_db, server};

    /// A GM's /camp too answers once the character is written: world reads the rows at character select, and another zone
    /// process could load old ones. Before, OP_LogoutReply went out before the save was queued.
    #[tokio::test(flavor = "current_thread")]
    async fn a_camping_gms_reply_waits_for_the_saves() {
        use eq_rof2::ops::OP_LogoutReply;
        let (mut s, mut rx) = server(0, dead_db(), vec![]);
        s.writer.set_sync(false);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        let c = s.cl(id).unwrap();
        (c.character_id, c.pp.gm) = (77, 1);
        c.client_state = crate::client::ClientState::Connected;
        let replied = |s: &mut crate::Server| {
            let c = s.cl(id).unwrap();
            c.outbox.iter().any(|(op, _)| *op == OP_LogoutReply)
        };
        s.writer
            .submit(77, |_| tokio::time::sleep(Duration::from_millis(60)))
            .await;
        s.handle_camp(id).await;
        assert!(!replied(&mut s), "the save is still queued");
        let (name, e) = rx.recv().await.unwrap();
        s.on_link_event(name, e);
        assert!(replied(&mut s));
    }

    /// A slow writer: OP_Logout answers (and disconnects) only once the character's queued saves
    /// are written, without holding the loop; a drop afterwards does not wait.
    #[tokio::test(flavor = "current_thread")]
    async fn logout_reply_waits_for_the_characters_saves() {
        use eq_rof2::ops::{OP_Logout, OP_LogoutReply};
        let (mut s, mut rx) = server(0, dead_db(), vec![]);
        s.writer.set_sync(false);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        s.cl(id).unwrap().character_id = 77;
        s.cl(id).unwrap().client_state = crate::client::ClientState::Connected;
        let done = Arc::new(AtomicU32::new(0));
        for _ in 0..3 {
            let d = done.clone();
            s.writer
                .submit(77, move |_| {
                    let d = d.clone();
                    async move {
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        d.fetch_add(1, Ordering::SeqCst);
                    }
                })
                .await;
        }
        assert!(s.handle_connected(id, OP_Logout, &[]).await);
        // the handler returned at once: no reply yet, the saves still running
        assert_eq!(done.load(Ordering::SeqCst), 0);
        assert!(
            !s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_LogoutReply)
        );
        // the writer reports back through the event, after the saves
        let (name, e) = rx.recv().await.unwrap();
        assert_eq!(
            done.load(Ordering::SeqCst),
            3,
            "the saves were written first"
        );
        s.on_link_event(name, e);
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_LogoutReply)
        );
        // a drop afterwards queues no second save and does not wait
        s.client_destroy(id).await;
        assert!(!s.writer.pending(77));
    }
}

#[cfg(test)]
mod logout_reuse_tests {
    use crate::itest::{dead_db, server};
    use eq_rof2::ops::OP_LogoutReply;

    /// The logout reply that waited for the saves names the character: when the entity id has
    /// been reused by another character meanwhile, nothing happens to the new client.
    #[tokio::test(flavor = "current_thread")]
    async fn logout_reply_ignores_a_reused_entity_id() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        s.cl(id).unwrap().character_id = 9; // the new owner of the id
        s.logout_reply(id, 5); // the reply of the character that left
        let c = s.cl(id).unwrap();
        assert!(!c.outbox.iter().any(|(op, _)| *op == OP_LogoutReply));
        assert!(c.connected() || !c.is_ld());
        s.logout_reply(id, 9);
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_LogoutReply)
        );
    }
}

#[cfg(test)]
mod stack_tests {
    /// The windows main thread has 1 MB (the binary runs the loop on a 32 MB thread). The
    /// fake-client flows must not overflow a small stack in a debug build.
    fn small(bytes: usize, f: fn()) {
        let t = std::thread::Builder::new()
            .name(
                std::thread::current()
                    .name()
                    .unwrap_or("stack-guard")
                    .to_string(),
            )
            .stack_size(bytes)
            .spawn(f)
            .unwrap();
        t.join()
            .expect("the flow overflowed or failed on a small stack");
    }

    #[test]
    fn merchant_flow_fits_a_1mb_stack() {
        small(
            1 << 20,
            crate::itest_merchants::merchant_open_buy_sell_temp_list_lifecycle,
        );
    }

    #[test]
    fn loot_flow_fits_a_1mb_stack() {
        small(
            1 << 20,
            crate::itest_loot::kill_npc_loot_coin_and_item_from_its_corpse,
        );
    }

    #[test]
    fn combat_flow_fits_a_1mb_stack() {
        small(
            1 << 20,
            crate::itest_combat2::kick_skill_up_and_a_flurrying_npc,
        );
    }

    /// The spell path of `itest_spells` without a database: a nuke, a heal and a HoT cast through the packet
    /// dispatch (`handle_packet`, as `serve` runs it), the damage and its side effects, then the HoT's ticks.
    /// The flow's own future is on the heap, as the spawned `serve` task is.
    pub(crate) fn spell_path_flow() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        use crate::spell_effects::tests::spell;
        use std::sync::Arc;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(Box::pin(async {
            crate::timer::set_for_test(10_000);
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.can_combat = true;
            s.zone = Some(z);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.class_ = 6;
            c.level = 5;
            c.pp.gm = 1;
            c.max_hp = 100;
            c.set_combat_hp(15);
            c.mana = 100;
            c.position = [1.0, 2.0, 3.0, 0.0];
            let client = s.entity.add_client(c);
            let npc = s.add_npc(Npc::new(
                Arc::new(NpcType {
                    max_hp: 200,
                    current_hp: 200,
                    level: 1,
                    ..Default::default()
                }),
                0,
                [1.1, 6.0, 3.0, 0.0],
                None,
            ));
            let mut dd = spell(901, 0, -5, 0, true);
            dd.formula.target_type = 5;
            let mut heal = spell(902, 0, 12, 0, false);
            heal.formula.good_effect = 1;
            heal.formula.target_type = 6;
            let mut hot = spell(903, 100, 4, 1, false);
            hot.formula.good_effect = 1;
            hot.formula.target_type = 6;
            for mut sp in [dd, heal, hot] {
                sp.formula.classes = [1; 16];
                sp.formula.mana = 1;
                sp.range = 50.0;
                s.spells.insert_for_test(sp);
            }
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.mem_spells[0] = 901;
            c.pp.mem_spells[1] = 902;
            c.pp.mem_spells[2] = 903;
            for (gem, spell, target) in [(0u32, 901u16, npc), (1, 902, client), (2, 903, client)] {
                s.entity.clients.get_mut(&client).unwrap().combat.target = Some(target);
                let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
                r.slot = gem;
                r.spell_id = u32::from(spell);
                r.inventoryslot = 0xFFFF;
                r.target_id = u32::from(target);
                s.handle_packet(
                    client,
                    eq_rof2::ops::OP_CastSpell,
                    &eq_rof2::pod::to_vec(&r),
                )
                .await;
                s.entity.clients.get_mut(&client).unwrap().casting.active = None;
            }
            assert!(s.entity.npcs[&npc].current_hp < 200, "the nuke landed");
            for t in [16_001, 22_002] {
                crate::timer::set_for_test(t);
                s.process_spell_ticks().await;
            }
        }));
    }

    /// The same path without a database (the DB flow below skips here), held well under the 1 MiB budget: the
    /// DB flow needs more than this path. It needs 496 KiB (it was 976 before the dispatch and cast futures were
    /// built off the poll frames and the caster's `Mob` boxed).
    #[test]
    fn spell_path_fits_800k_of_stack() {
        small(800_000, spell_path_flow);
    }

    /// `STACK_PROBE=<bytes> cargo test -p rust-zone --lib stack_probe`: the spell path on a stack of that size
    /// (to find the smallest that fits; an overflow aborts the run).
    #[test]
    fn stack_probe() {
        if let Ok(bytes) = std::env::var("STACK_PROBE") {
            small(bytes.parse().unwrap(), spell_path_flow);
        }
    }

    #[test]
    fn spell_flow_fits_a_1mb_stack() {
        small(
            1 << 20,
            crate::itest_spells::casts_damage_heal_and_persistent_hot,
        );
    }
}

#[cfg(test)]
mod zone_line_tests {
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest::{dead_db, server};
    use eq_rof2::ops::{OP_DeleteSpawn, OP_LogoutReply};

    fn connected(s: &mut crate::Server, name: &[u8]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.to_vec();
        s.entity.add_client(c)
    }

    /// UpdateDbMemberOnline(false) is ~Client's (client.cpp:718), not OnDisconnect's: a member that zones or goes
    /// linkdead stays online. Before, every disconnect marked it offline.
    #[tokio::test(flavor = "current_thread")]
    async fn a_guild_member_goes_offline_only_when_it_leaves_the_game() {
        for (zoning, gone) in [(true, true), (false, false), (false, true)] {
            let (mut s, _rx) = server(0, dead_db(), vec![]);
            let (world, mut sent) = crate::servertalk::test_link();
            s.world = world;
            let a = connected(&mut s, b"Member");
            let c = s.cl(a).unwrap();
            c.guild_id = 5;
            c.zoning = zoning;
            s.on_disconnect(a, false).await;
            if gone {
                s.client_destroy(a).await;
            }
            let mut updates = 0;
            while let Ok(m) = sent.try_recv() {
                updates += usize::from(m.windows(6).any(|w| w == b"Member"));
            }
            assert_eq!(
                updates,
                usize::from(!zoning && gone),
                "zoning {zoning} gone {gone}"
            );
        }
    }

    /// The RoF2 client sends OP_DeleteSpawn when it zones and waits for the OP_LogoutReply before it
    /// connects to world (live 2026-11-30: unhandled, the client waited out a 2 minute timeout).
    #[tokio::test(flavor = "current_thread")]
    async fn delete_spawn_answers_with_the_logout_reply_and_tells_the_others() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = connected(&mut s, b"Zoner");
        let b = connected(&mut s, b"Bystander");
        s.cl(a).unwrap().outbox.clear();
        s.cl(b).unwrap().outbox.clear();
        assert!(
            s.handle_connected(a, OP_DeleteSpawn, &(a as u32).to_le_bytes())
                .await
        );
        let ca = s.cl(a).unwrap();
        assert!(ca.outbox.iter().any(|(op, _)| *op == OP_LogoutReply));
        assert_eq!(ca.client_state, ClientState::Disconnected);
        // QueueClients(this, outapp, false): the sender gets it too, as in the C++
        assert!(ca.outbox.iter().any(|(op, _)| *op == OP_DeleteSpawn));
        assert!(
            s.cl(b)
                .unwrap()
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_DeleteSpawn)
        );
    }

    /// `Client::Process` of a client that zones: "X left the zone." to the group, and it keeps its place in the group
    /// (`Group::MemberZoned`); one that logs out says "X logged out." and leaves it. Before, a client zoning out left
    /// (and, in a group of two, disbanded) its group.
    #[tokio::test(flavor = "current_thread")]
    async fn a_zoning_client_keeps_its_group_and_a_logging_out_one_leaves() {
        for zoning in [true, false] {
            let (mut s, _rx) = server(0, dead_db(), vec![]);
            let a = connected(&mut s, b"Zoner");
            let b = connected(&mut s, b"Friend");
            let c = connected(&mut s, b"Third");
            let mut g = crate::groups::Group::new(1, "Friend".to_string());
            for (i, n) in ["Friend", "Zoner", "Third"].iter().enumerate() {
                g.members.push(crate::groups::GroupMember {
                    name: (*n).to_string(),
                    character_id: i as u32 + 1,
                    is_merc: false,
                    roles: 0,
                });
            }
            s.groups.groups.insert(1, g);
            s.cl(b).unwrap().outbox.clear();
            s.group_hears_it_go(a, zoning).await;
            // OnDisconnect(false) does not take it out of the group either
            s.on_disconnect(a, false).await;
            assert_eq!(
                s.groups.get_group_by_client_name("Zoner").is_some(),
                zoning,
                "zoning {zoning}"
            );
            assert!(!s.cl(b).unwrap().outbox.is_empty());
            let _ = c;
        }
    }

    /// EVENT_DISCONNECT: what the script asked for is done before the client is saved and removed (the C++ runs the script's
    /// calls inside the event). Before, the requests waited for the next tick, when the client was gone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_disconnect_script_gets_its_requests_done_before_the_save() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = connected(&mut s, b"Leaver");
        s.quest_pending
            .push(crate::quest::Action::AddExp(u32::from(a), 100));
        s.on_disconnect(a, false).await;
        assert!(s.quest_pending.is_empty());
    }

    /// `Handle_OP_Camp` of a GM: `OnDisconnect(true)` ends in `Disconnect()`, so the same `Process` saves the character
    /// (client_process.cpp:622-628). Before, the client stayed connected and was saved only once its stream had dropped.
    #[tokio::test(flavor = "current_thread")]
    async fn a_camping_gm_is_disconnected_and_saved() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = connected(&mut s, b"Camper");
        s.cl(a).unwrap().pp.gm = 1;
        s.handle_camp(a).await;
        assert_eq!(s.cl(a).unwrap().client_state, ClientState::Disconnected);
    }

    /// `Client::Process`: the fishing timer is checked inside the tic and never while dead. Before, a dead client's
    /// line came in (and its timer, checked on every pass, ran out of step with the tic).
    #[tokio::test(flavor = "current_thread")]
    async fn a_dead_client_does_not_fish() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let a = connected(&mut s, b"Angler");
        crate::timer::set_for_test(0);
        let c = s.cl(a).unwrap();
        c.fishing_timer.start(1000);
        c.combat.dead = true;
        crate::timer::set_for_test(2000);
        s.tic_tribute_and_fishing(a).await;
        // the timer was not even checked: it is still due
        assert!(s.cl(a).unwrap().fishing_timer.check());
    }

    /// main.cpp: every Zone:UpdateWhoTimer seconds (checked every 10 s) the client list keepalive
    /// goes to world; without it world drops the zone's players after about 210 s (live: Offline).
    #[tokio::test(flavor = "current_thread")]
    async fn the_client_list_keepalive_goes_out_every_update_who_interval() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        crate::timer::set_for_test(0);
        s.interserver_timer = crate::timer::Timer::new(10_000);
        s.update_who_timer = crate::timer::Timer::new(120_000);
        crate::timer::set_for_test(11_000);
        assert!(!s.update_who_tick(), "10 s: who timer not due");
        crate::timer::set_for_test(121_001);
        assert!(s.update_who_tick(), "120 s passed");
        crate::timer::set_for_test(131_002);
        assert!(!s.update_who_tick(), "restarted");
        crate::timer::set_for_test(250_000);
        assert!(s.update_who_tick());
    }
}

#[cfg(test)]
mod handoff_tests {
    use std::time::Duration;

    use crate::host::Handoffs;
    use crate::itest::{dead_db, server};
    use crate::pod;
    use crate::structs::emu::ZoneToZone_Struct;

    fn reply(name: &[u8], response: i8) -> ZoneToZone_Struct {
        let mut z: ZoneToZone_Struct = pod::zeroed();
        pod::strn0cpy(&mut z.name, name);
        z.current_zone_id = 1;
        z.requested_zone_id = 2;
        z.response = response;
        z
    }

    /// The zones of one process: the zone a character is sent on from holds it from world's yes until
    /// its last save is queued (the client's connection ended), and the zone it arrives in waits for
    /// that. A refused zone change holds nothing, and a zone that ends lets go of what it held.
    #[tokio::test(flavor = "current_thread")]
    async fn the_zone_a_character_leaves_holds_it_until_its_last_save_is_queued() {
        let short = Duration::from_millis(30);
        let all = Handoffs::new();
        let (mut a, _rx_a) = server(0, dead_db(), vec![]);
        let (mut b, _rx_b) = server(0, dead_db(), vec![]);
        a.handoffs = Some(all.zone());
        b.handoffs = Some(all.zone());
        let id = a.client_new("127.0.0.1:1".parse().unwrap());
        {
            let c = a.cl(id).unwrap();
            c.character_id = 77;
            c.name = b"Tester".to_vec();
            c.client_state = crate::client::ClientState::Connected;
        }
        let arrives = |z: &crate::Server| z.handoffs.as_ref().unwrap().arrival(77, short);

        // world says no: the character stays, nothing is held
        asked(&mut a, id);
        a.zone_to_zone_reply(&reply(b"Tester", 0)).await;
        assert_eq!(
            a.entity.clients[&id].zone_request,
            crate::client::ZoneRequest::Idle
        );
        assert!(all.is_empty());
        assert!(arrives(&b).await);

        // world says yes: the client is told to go, and zone B waits
        asked(&mut a, id);
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(matches!(
            a.entity.clients[&id].zone_request,
            crate::client::ZoneRequest::Granted(_)
        ));
        assert_eq!(all.len(), 1);
        assert!(!arrives(&b).await, "zone A has not saved the character yet");
        // the client's connection to zone A ends: the last save is queued, zone B may go on
        a.client_destroy(id).await;
        assert!(all.is_empty());
        assert!(arrives(&b).await);

        // a zone that ends while it holds a character (a crash too: the Server is dropped) lets it go
        let id = a.client_new("127.0.0.1:2".parse().unwrap());
        {
            let c = a.cl(id).unwrap();
            c.character_id = 77;
            c.name = b"Tester".to_vec();
            c.client_state = crate::client::ClientState::Connected;
        }
        asked(&mut a, id);
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(!arrives(&b).await);
        drop(a);
        assert!(arrives(&b).await);
    }

    fn asked(a: &mut crate::Server, id: u16) {
        a.cl(id).unwrap().zone_request =
            crate::client::ZoneRequest::Asked(std::time::Instant::now());
    }

    fn tester(a: &mut crate::Server) -> u16 {
        let id = a.client_new("127.0.0.1:1".parse().unwrap());
        let c = a.cl(id).unwrap();
        c.character_id = 77;
        c.name = b"Tester".to_vec();
        c.client_state = crate::client::ClientState::Connected;
        asked(a, id);
        id
    }

    fn sent_on(a: &crate::Server, id: u16) -> bool {
        let outbox = &a.entity.clients[&id].outbox;
        outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_ZoneChange)
    }

    /// The character logged in again while its old session was still being saved: neither the old request
    /// nor world's answer to it touches the new session, which would lose its zone-in packets.
    #[tokio::test]
    async fn an_answer_for_a_session_that_is_gone_is_dropped() {
        for response in [0, 1] {
            let (mut a, _rx) = server(0, dead_db(), vec![]);
            let id = tester(&mut a);
            a.cl(id).unwrap().zone_request = crate::client::ZoneRequest::Idle;
            let old = pod::bytes(&reply(b"Tester", response)).to_vec();
            a.on_link_event(
                "zone_request",
                crate::servertalk::LinkEvent::Message(9, old),
            );
            a.zone_to_zone_reply(&reply(b"Tester", response)).await;
            assert!(!sent_on(&a, id));
            assert_eq!(
                a.entity.clients[&id].zone_request,
                crate::client::ZoneRequest::Idle
            );
        }
    }

    /// A process for each zone: the save made at world's yes is written when the client is sent on.
    #[tokio::test]
    async fn the_save_at_the_yes_is_written_before_the_client_is_sent_on() {
        let (mut a, _rx) = server(0, dead_db(), vec![]);
        a.writer.set_sync(false);
        let id = tester(&mut a);
        a.cl(id).unwrap().data_loaded = true; // it is saved
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(sent_on(&a, id));
        assert!(!a.writer.pending(77));
    }

    /// The zones of one process, a database that takes no saves: world's yes does not wait for them once
    /// more, the next zone does.
    #[tokio::test]
    async fn the_yes_does_not_wait_for_a_database_that_was_given_up_on() {
        let (mut a, _rx) = server(0, dead_db(), vec![]);
        a.writer = crate::writer::DbWriter::shared(
            crate::db::Db::none(),
            tokio::runtime::Handle::current(),
        );
        let id = tester(&mut a);
        a.writer
            .submit(77, |_| async { crate::db::note_fail() })
            .await;
        a.writer.hold_at(77, "test").await.unwrap();
        assert_ne!(a.writer.lost(77), 0);
        a.writer.submit(77, |_| std::future::pending::<()>()).await;
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(sent_on(&a, id));
    }

    /// A save queued since the request (a death, a share of coin) is written before the client is sent on.
    #[tokio::test]
    async fn the_yes_waits_for_what_was_saved_since_the_request() {
        let (mut a, mut rx) = server(0, dead_db(), vec![]);
        a.writer.set_sync(false);
        let id = tester(&mut a);
        let (go, gate) = tokio::sync::watch::channel(false);
        a.writer
            .submit(77, move |_| {
                let mut gate = gate.clone();
                async move {
                    let _ = gate.wait_for(|g| *g).await;
                }
            })
            .await;
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(!sent_on(&a, id), "not while a save is queued");
        assert!(a.entity.clients[&id].zone_request.open());
        go.send(true).unwrap();
        let (name, e) = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        a.on_link_event(name, e);
        a.run_deferred().await;
        assert!(sent_on(&a, id));
        // nothing queued: no wait. A request that was still waiting leaves no zone mode behind.
        let c = a.cl(id).unwrap();
        c.outbox.clear();
        c.zone_mode = crate::client::ZoneMode::GMSummon;
        asked(&mut a, id);
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(sent_on(&a, id));
        assert_eq!(
            a.entity.clients[&id].zone_mode,
            crate::client::ZoneMode::ZoneUnsolicited
        );
    }

    /// A process for each zone, the database gone when world says yes: the client is not sent on to a
    /// zone that would read old rows.
    #[tokio::test]
    async fn the_yes_is_held_while_its_own_save_cannot_be_written() {
        let (mut a, _rx) = server(0, crate::pool_tests::nowhere(), vec![]);
        a.writer.set_sync(false);
        a.writer
            .submit(5, |_| async { crate::db::note_fail() })
            .await;
        while a.writer.outage().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let id = tester(&mut a);
        a.cl(id).unwrap().data_loaded = true;
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(!sent_on(&a, id));
        assert!(a.entity.clients[&id].zone_request.waiting());
    }

    #[tokio::test]
    async fn a_yes_that_comes_after_the_stream_was_lost() {
        let all = Handoffs::new();
        let (mut a, _rx) = server(0, dead_db(), vec![]);
        a.handoffs = Some(all.zone());
        let id = tester(&mut a);
        {
            let c = a.cl(id).unwrap();
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.zoning = true;
            c.zone_request = crate::client::ZoneRequest::Asked(std::time::Instant::now());
        }
        // no socket: the stream is gone while world has not answered
        assert!(a.client_process(id).await);
        assert_eq!(
            a.entity.clients[&id].client_state,
            crate::client::ClientState::LinkDead
        );
        a.zone_to_zone_reply(&reply(b"Tester", 1)).await;
        assert!(a.client_process(id).await, "still linkdead here");
        a.cl(id).unwrap().linkdead_timer.start(1);
        crate::timer::set_for_test(crate::timer::current_time() + 10);
        assert!(!a.client_process(id).await, "the linkdead time ends it");
        assert!(!all.is_empty(), "held until the last save");
        a.client_destroy(id).await;
        assert!(all.is_empty());
    }
}

#[cfg(test)]
mod virtual_zone_line_tests {
    use crate::client::{Client, ClientState, ConnState};
    use eq_db_repos::tables::zone_points::ZonePoints;
    use eq_rof2::ops::OP_RequestClientZoneChange;

    /// Client::CheckVirtualZoneLines: a client inside the box of a virtual zone point is sent to its
    /// target; outside the square, more than 10 below or at the height and above, nothing. Before, the
    /// virtual zone points were loaded and never looked at.
    #[tokio::test(flavor = "current_thread")]
    async fn a_virtual_zone_line_sends_who_stands_in_its_box() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().virtual_zone_point_list = vec![ZonePoints {
            x: 100.0,
            y: 100.0,
            z: 0.0,
            width: 20,
            height: 30,
            is_virtual: 1,
            target_zone_id: 4,
            target_instance: 0,
            target_x: 1.0,
            target_y: 2.0,
            target_z: 3.0,
            target_heading: 64.0,
            ..Default::default()
        }];
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        let mut sent_from = |at: [f32; 3]| -> Vec<Vec<u8>> {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.position = [at[0], at[1], at[2], 0.0];
            c.outbox.clear();
            s.check_virtual_zone_lines(id);
            s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_RequestClientZoneChange)
                .map(|(_, d)| d.clone())
                .collect()
        };
        for outside in [
            [111.0, 100.0, 0.0],
            [100.0, 89.0, 0.0],
            [100.0, 100.0, -11.0],
            [100.0, 100.0, 30.0],
        ] {
            assert!(sent_from(outside).is_empty(), "{outside:?}");
        }
        let sent = sent_from([109.0, 91.0, -10.0]);
        assert_eq!(sent.len(), 1);
        // RequestClientZoneChange_Struct {zone_id u16, instance_id u16, y, x, z, heading, type}
        let d = &sent[0];
        assert_eq!(u16::from_le_bytes([d[0], d[1]]), 4);
        let f = |at: usize| f32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
        assert_eq!((f(4), f(8), f(12), f(16)), (2.0, 1.0, 3.0, 64.0));
    }
}

#[cfg(test)]
mod departing_tests {
    use crate::client::{ClientState, ConnState, ZoneRequest};
    use crate::itest::{dead_db, server};

    /// What `Client::Process` does with a client in a group whose end it sees: whether the member is still
    /// in the group afterwards.
    async fn stays_grouped(request: ZoneRequest, state: ClientState) -> bool {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        let c = s.cl(id).unwrap();
        c.name = b"Traveller".to_vec();
        c.client_state = state;
        c.conn_state = ConnState::ClientConnectFinished;
        c.zoning = true;
        // set by Client::DoZoneSuccess before world is asked
        c.lock_save_position = true;
        c.zone_request = request;
        let mut g = crate::groups::Group::new(1, "Leader".to_string());
        for (i, n) in ["Leader", "Traveller", "Third"].iter().enumerate() {
            g.members.push(crate::groups::GroupMember {
                name: (*n).to_string(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        // no socket: the stream is gone
        s.client_process(id).await;
        s.groups.get_group_by_client_name("Traveller").is_some()
    }

    #[tokio::test]
    async fn a_granted_zoning_client_keeps_its_group_however_it_is_seen_to_end() {
        for state in [
            ClientState::Connected,
            ClientState::Disconnected,
            ClientState::Kicked,
        ] {
            assert!(
                stays_grouped(ZoneRequest::Granted(std::time::Instant::now()), state).await,
                "{state:?}"
            );
            // while world has not answered it may still refuse: an end then is what it was
            let open = ZoneRequest::Asked(std::time::Instant::now());
            assert!(!stays_grouped(open, state).await, "open, {state:?}");
        }
    }
}
