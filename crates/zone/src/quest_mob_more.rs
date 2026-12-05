//! More `Mob` / `Client` calls of scripts: `GetRunspeed` / `GetWalkspeed`, `IsTargeted`, `IsBerserk`,
//! `SendWearChange`, `SetSlotTint`, `SetExtraHaste`, `SetPetOrder`, `SetPetType`.
//!
//! Shortcuts: `GetWalkspeed` of a client is not computed (0); `IsTargeted` is true while a client has the mob
//! targeted (the C++ counts the `OP_TargetCommand` selections); `SetPetOrder` / `SetPetType` change the pet
//! state of an NPC pet only.

use crate::Server;
use crate::pets::PetOrder;

impl Server {
    /// `QuestHost::mob_get` keys of this file
    pub(crate) fn quest_mob_more_get(&self, id: u16, key: &str) -> Option<f64> {
        Some(match key {
            "GetRunspeed" => match self.entity.npcs.get(&id) {
                Some(n) => f64::from(n.runspeed_int()),
                None => f64::from(self.client_run_speed(id)?),
            },
            // Client::GetAAEXPPercentage
            "GetAAEXPPercentage" => {
                let c = self.entity.clients.get(&id)?;
                let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
                let required = self
                    .rules
                    .f()
                    .required_aa_experience(&m, &self.rules.formula);
                let scaled = (330.0 * c.pp.expAA as f32 / required as f32) as i32;
                (f64::from(scaled) * 100.0 / 330.0).round()
            }
            "GetWalkspeed" => f64::from(self.entity.npcs.get(&id)?.walkspeed_int()),
            // Client::IsMedding: sitting, or on a horse that may meditate
            "IsMedding" => f64::from(u8::from(self.entity.clients.get(&id)?.is_medding())),
            // Client::InZone: connected or link dead, which every client of the list is
            "InZone" => f64::from(u8::from(self.entity.clients.contains_key(&id))),
            // Client::TGB: the target group buff toggle
            "TGB" => f64::from(u8::from(self.entity.clients.get(&id)?.tgb)),
            // Client::GetTargetRingX/Y/Z: the ring of the last OP_CastSpell
            "GetTargetRingX" => f64::from(self.entity.clients.get(&id)?.casting.target_ring[0]),
            "GetTargetRingY" => f64::from(self.entity.clients.get(&id)?.casting.target_ring[1]),
            "GetTargetRingZ" => f64::from(self.entity.clients.get(&id)?.casting.target_ring[2]),
            // Client::GetRawItemAC: the AC of the worn common items, charm to power source (not the ammo)
            "GetRawItemAC" => {
                let c = self.entity.clients.get(&id)?;
                (0..=21i16)
                    .filter_map(|slot| c.items.inv.get(slot))
                    .filter(|i| i.is_class_common())
                    .map(|i| f64::from(i.item.AC))
                    .sum()
            }
            // Client::CalcATK: the item, spell and AA ATK and the group leadership offense bonus
            "CalcATK" => {
                let c = self.entity.clients.get(&id)?;
                let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
                f64::from(m.itembonuses.atk)
                    + f64::from(m.spellbonuses.atk)
                    + f64::from(m.aabonuses.atk)
                    + f64::from(c.lead_bonus.offense)
            }
            "GetAggroCount" => f64::from(self.entity.clients.get(&id)?.vitals.aggro_count),
            "CalcCurrentWeight" => {
                f64::from(crate::vitals::current_weight(self.entity.clients.get(&id)?))
            }
            "GetClientMaxLevel" => f64::from(self.entity.clients.get(&id)?.client_max_level),
            "IsBerserk" => f64::from(u8::from(self.entity.clients.get(&id)?.combat.berserk)),
            "IsTargeted" => f64::from(u8::from(
                self.entity
                    .clients
                    .values()
                    .any(|c| c.combat.target == Some(id)),
            )),
            _ => return None,
        })
    }

    /// Client::SetEXP(ExpSource::Quest, set_exp, set_aaxp, isrezzexp): the experience and the AA experience
    /// become the new totals; the gain or loss message, the AA points and the levels follow. As in the C++ the
    /// gained amounts of the message are unsigned differences: an AA gain with an experience loss shows a
    /// huge experience amount when `Character:ShowExpValues` is on.
    pub(crate) async fn client_quest_set_exp(
        &mut self,
        id: u16,
        set_exp: u64,
        set_aaxp: u64,
        rez: bool,
    ) {
        const REZ_REGAIN: u32 = 289;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let (old_level, old_exp) = (c.level, c.pp.exp);
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let (f, r) = (self.rules.f(), &self.rules.formula);
        let required = f.required_aa_experience(&m, r);
        if required == 0 || f.exp_for_level(&m, r, u16::from(c.level)) == u32::MAX {
            c.message(13, "Error in Client::SetEXP. EXP not set.");
            return;
        }
        let (cur_exp, cur_aa) = (u64::from(c.pp.exp), u64::from(c.pp.expAA));
        let span = u64::from(
            f.exp_for_level(&m, r, u16::from(c.level) + 1)
                .saturating_sub(f.exp_for_level(&m, r, u16::from(c.level))),
        );
        let (total_add, total_cur) = (set_exp.wrapping_add(set_aaxp), cur_exp + cur_aa);
        let mut lost = None;
        if total_add > total_cur {
            let (exp_gained, aa_gained) =
                (set_exp.wrapping_sub(cur_exp), set_aaxp.wrapping_sub(cur_aa));
            if rez {
                let show = self.rules.i("Character:ShowExpValues");
                let (amount, percent) = crate::quest::exp_amount_texts(
                    show,
                    exp_gained,
                    aa_gained,
                    exp_gained as f32 / span.max(1) as f32 * 100.0,
                    aa_gained as f32 / self.rules.i("AA:ExpPerPoint").max(1) as f32 * 100.0,
                );
                if show > 0 {
                    c.message(
                        334,
                        &format!("You regain {amount} experience from resurrection. {percent}"),
                    );
                } else {
                    c.message_string(334, REZ_REGAIN);
                }
            } else {
                c.combat.exp_gain = Some((exp_gained, aa_gained));
            }
        } else if total_add < total_cur {
            lost = Some(cur_exp.wrapping_sub(set_exp));
        }
        let aa = set_aaxp;
        crate::death::set_exp_and_aa(c, &self.combat_data, &self.rules, &m, required, set_exp, aa);
        if let Some(lost) = lost {
            self.send_exp_lost_message(id, lost, span);
        }
        self.client_exp_changed(id, old_level, old_exp);
        self.flush_client_events(id);
        self.client_save_character_data(id).await;
    }

    /// Client::UpdateAdmin(true): the account's status from the database
    async fn reload_admin(&mut self, id: u16) {
        let Some(acct) = self.cl(id).map(|c| c.account_id) else {
            return;
        };
        let sql = format!(
            "SELECT status FROM {} WHERE id = {acct}",
            self.db.t("account")
        );
        let status = self
            .db
            .raw(&sql)
            .await
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .and_then(|v| v.parse::<i16>().ok())
            .unwrap_or(0);
        if let Some(c) = self.cl(id) {
            c.admin = status;
        }
    }

    /// `MobOp::Set` keys of this file
    pub(crate) async fn quest_mob_more_set(&mut self, id: u16, key: &str, a: [f64; 4]) {
        match key {
            // Mob::SendWearChange(material_slot)
            "SendWearChange" => {
                let slot = a[0] as i64 as u8;
                self.send_mob_wear_change(id, slot, None);
            }
            // Mob::SetSlotTint(material_slot, red, green, blue): a slot past the profile does nothing
            "SetSlotTint" => {
                let slot = a[0] as i64 as u8;
                if slot > 8 {
                    return;
                }
                let (r, g, b) = (a[1] as i64 as u32, a[2] as i64 as u32, a[3] as i64 as u32);
                let mut color = ((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF);
                if color != 0 {
                    color |= 0xFF << 24;
                }
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.armor_tint[usize::from(slot)] = color;
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.item_tint.Slot[usize::from(slot)].Color = color;
                } else {
                    return;
                }
                self.send_mob_wear_change(id, slot, Some(color));
            }
            // Mob::SetExtraHaste(haste, need_to_save = true)
            "SetExtraHaste" => {
                let haste = a[0] as i64 as i32;
                let save = a[1] != 0.0;
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.extra_haste = haste;
                    let cid = c.character_id;
                    if save {
                        self.db
                            .raw(&format!(
                                "UPDATE {} SET extra_haste = {haste} WHERE id = {cid}",
                                self.db.t("character_data")
                            ))
                            .await;
                    }
                    self.refresh_client_attack_timers(id);
                }
            }
            // Mob::SetPetOrder(order): a sit or feign remembers a follow or guard order before it
            "SetPetOrder" => {
                let order = match a[0] as i64 {
                    0 => PetOrder::Follow,
                    1 => PetOrder::Sit,
                    2 => PetOrder::Guard,
                    3 => PetOrder::Feign,
                    _ => return,
                };
                if let Some(p) = self.entity.npcs.get_mut(&id).and_then(|n| n.pet.as_mut()) {
                    if matches!(order, PetOrder::Sit | PetOrder::Feign)
                        && matches!(p.order, PetOrder::Follow | PetOrder::Guard)
                    {
                        p.previous_order = p.order;
                    }
                    p.order = order;
                }
            }
            // Client::UpdateLDoNWinLoss(theme[, win[, remove]])
            "AddLDoNLoss" | "AddLDoNWin" | "RemoveLDoNLoss" | "RemoveLDoNWin" => {
                if self.entity.clients.contains_key(&id) {
                    self.update_ldon_win_loss(
                        id,
                        a[0] as i64 as u32,
                        key.ends_with("Win"),
                        key.starts_with("Remove"),
                    )
                    .await;
                }
            }
            // Client::SetLDoNPoints(theme, points): the theme's points, the total, the update packet
            "SetLDoNPoints" => {
                use crate::ldon::theme;
                let points = a[1] as i64 as u32 as i32;
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    match a[0] as i64 as u32 {
                        theme::GUK => c.pp.ldon_points_guk = points,
                        theme::MIR => c.pp.ldon_points_mir = points,
                        theme::MMC => c.pp.ldon_points_mmc = points,
                        theme::RUJ => c.pp.ldon_points_ruj = points,
                        theme::TAK => c.pp.ldon_points_tak = points,
                        _ => {}
                    }
                    c.pp.ldon_points_available = [
                        c.pp.ldon_points_guk,
                        c.pp.ldon_points_mir,
                        c.pp.ldon_points_mmc,
                        c.pp.ldon_points_ruj,
                        c.pp.ldon_points_tak,
                    ]
                    .iter()
                    .fold(0i32, |t, p| t.wrapping_add(*p));
                    self.send_ldon_points(id);
                }
            }
            // Client::SetAAEXPPercentage: AA_ON / AA_OFF when it switches, the percent clamped to 0..100
            "SetAAEXPPercentage" => {
                let percent = (a[0] as i64 as u8).min(100);
                if let Some(c) = self.cl(id) {
                    let before = c.epp.perAA;
                    if before > 0 && percent == 0 {
                        c.message_string(0, 119);
                    } else if before == 0 && percent > 0 {
                        c.message_string(0, 121);
                    }
                    c.epp.perAA = u32::from(percent);
                    self.send_aa_stats(id);
                    self.send_aa_table(id);
                }
            }
            // Client::RemoveAAPoints(points) after the check of the caller: EVENT_AA_LOSS, the stats
            "RemoveAAPoints" => {
                let points = a[0] as i64 as u32;
                if let Some(c) = self.cl(id)
                    && c.pp.aapoints >= points
                {
                    c.pp.aapoints -= points;
                    c.pending_events
                        .push((crate::quest::Event::AaLoss, points.to_string()));
                    self.send_aa_stats(id);
                    self.flush_client_events(id);
                }
            }
            // Client::SetAFK(flag) / Mob::SetFeigned(bool) / SetClientMaxLevel(level)
            "SetAFK" if self.entity.clients.contains_key(&id) => self.set_afk(id, a[0] != 0.0),
            "SetFeigned" if self.entity.clients.contains_key(&id) => {
                self.set_feigned(id, a[0] != 0.0)
            }
            "SetClientMaxLevel" => {
                if let Some(c) = self.cl(id) {
                    c.client_max_level = a[0] as i64 as u8;
                }
            }
            // Client::SetConsumption(hunger, thirst): the profile and OP_Stamina
            "SetConsumption" => {
                let (h, t) = (a[0] as i64 as i32, a[1] as i64 as i32);
                if let Some(c) = self.cl(id) {
                    c.pp.hunger_level = h;
                    c.pp.thirst_level = t;
                    let mut p = h.to_le_bytes().to_vec();
                    p.extend(t.to_le_bytes());
                    c.queue(eq_rof2::ops::OP_Stamina, p);
                }
            }
            // Client::SetEXPEnabled: the character row first, the flag only when it was written
            "SetEXPEnabled" => {
                let on = a[0] != 0.0;
                if let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) {
                    let sql = format!(
                        "UPDATE `{}` SET `exp_enabled` = {} WHERE `id` = {cid}",
                        self.db.t("character_data"),
                        u8::from(on)
                    );
                    if self.db.raw_ok(&sql).await.is_some()
                        && let Some(c) = self.cl(id)
                    {
                        c.exp_enabled = on;
                    }
                }
            }
            // Client::SetBindPoint([to_zone[, to_instance[, x[, y[, z]]]]]): args = [(zone + 1) << 16 | instance, x, y, z],
            // a 0 first word is the current zone and position
            "SetBindPoint" => {
                let packed = a[0] as i64 as u64;
                let to_zone = (packed >> 16) as i64 as i32 - 1;
                let instance = (packed & 0xFFFF) as u32;
                self.set_bind_point_to(
                    id,
                    to_zone,
                    instance,
                    [a[1] as f32, a[2] as f32, a[3] as f32],
                )
                .await;
            }
            // Client::TrainDisc(item_id): TrainDiscipline of the tome
            "TrainDisc" => {
                if self.entity.clients.contains_key(&id) {
                    self.train_discipline(id, a[0] as i64 as u32).await;
                }
            }
            // Client::SetSkillPoints(points) / IncreaseSkill(skill[, value]) / SetBaseClass(class)
            "SetSkillPoints" => {
                if let Some(c) = self.cl(id) {
                    c.pp.points = a[0] as i64 as u32;
                }
            }
            "IncreaseSkill" => {
                let skill = a[0] as i64;
                if let Some(c) = self.cl(id)
                    && (0..=77).contains(&skill)
                {
                    let mut skills = { c.pp.skills };
                    skills[skill as usize] =
                        skills[skill as usize].wrapping_add(a[1] as i64 as u32);
                    c.pp.skills = skills;
                }
            }
            // Client::SetGMStatus(status): the account's status when it differs, then UpdateAdmin(true)
            "SetGMStatus" => {
                let status = a[0] as i64 as i16;
                let Some((acct, admin)) = self.cl(id).map(|c| (c.account_id, c.admin)) else {
                    return;
                };
                if admin != status {
                    let sql = format!(
                        "UPDATE {} SET status = {status} WHERE id = {acct}",
                        self.db.t("account")
                    );
                    self.db.raw(&sql).await;
                    Box::pin(self.reload_admin(id)).await;
                }
            }
            // Client::UpdateAdmin(from_database): the account's status
            "UpdateAdmin" => {
                if a[0] != 0.0 {
                    Box::pin(self.reload_admin(id)).await;
                }
            }
            // Client::SetEXP(set_exp, set_aaxp[, isrezzexp]) (ExpSource::Quest)
            "SetEXP" => {
                let n = |v: f64| if v > 0.0 { v as u64 } else { 0 };
                Box::pin(self.client_quest_set_exp(id, n(a[0]), n(a[1]), a[2] != 0.0)).await;
            }
            // Client::ClearXTargets / ResetTrade (the trade window's items and coin go back to the character)
            "ClearXTargets" => self.clear_xtargets(id),
            "ResetTrade" => {
                if let Some(coin) = self.cl(id).map(|c| c.trade.coin) {
                    Box::pin(self.finish_trade(id, id, coin)).await;
                }
            }
            // Client::SetStats(type, value) / IncStats(type, value): a stat of the profile and OP_IncreaseStats
            "SetStats" | "IncStats" => {
                let kind = a[0] as i64;
                let value = a[1] as i64 as i16;
                if !(0..=11).contains(&kind) {
                    return;
                }
                let Some(c) = self.cl(id) else { return };
                let mut b = vec![0u8; 141];
                if kind <= 6 {
                    let cur = match kind {
                        0 => c.pp.STR,
                        1 => c.pp.STA,
                        2 => c.pp.AGI,
                        3 => c.pp.DEX,
                        4 => c.pp.INT,
                        5 => c.pp.WIS,
                        _ => c.pp.CHA,
                    };
                    if value > 0 {
                        b[1 + kind as usize] = value as u8;
                    }
                    let new = if key == "SetStats" {
                        value.clamp(0, 255) as u32
                    } else {
                        // uint32 arithmetic as the C++: a decrease below zero wraps and lands on 255
                        let sum = cur.wrapping_add((i32::from(value) * 2) as u32);
                        if sum > 255 { 255 } else { sum }
                    };
                    match kind {
                        0 => c.pp.STR = new,
                        1 => c.pp.STA = new,
                        2 => c.pp.AGI = new,
                        3 => c.pp.DEX = new,
                        4 => c.pp.INT = new,
                        5 => c.pp.WIS = new,
                        _ => c.pp.CHA = new,
                    }
                }
                c.queue(eq_rof2::ops::OP_IncreaseStats, b);
            }
            // Client::SetMaterial(slot, item_id): the profile's material of the slot from the worn item
            "SetMaterial" => {
                let item_id = a[1] as i64 as u32;
                self.load_items(vec![item_id]).await;
                let common = self
                    .get_item(item_id)
                    .is_some_and(|i| crate::item_data::ItemDataExt::is_class_common(&*i));
                let mat = crate::inventory_profile::InventoryProfile::calc_material_from_slot(
                    a[0] as i64 as i16,
                );
                if common
                    && mat != 255
                    && mat < 9
                    && let Some(c) = self.cl(id)
                {
                    let mut s: crate::structs::emu::Spawn_Struct = crate::pod::zeroed();
                    c.fill_equipment(&mut s);
                    c.pp.item_material.Slot[usize::from(mat)].Material =
                        s.equipment.Slot[usize::from(mat)].Material;
                }
            }
            // Client::DyeArmorBySlot(slot, red, green, blue, use_tint): the blue argument carries use_tint in bits 8 and up
            "DyeArmorBySlot" => {
                let packed = a[3] as i64 as u32;
                Box::pin(self.dye_armor_by_slot(
                    id,
                    a[0] as i64 as u8,
                    a[1] as i64 as u8,
                    a[2] as i64 as u8,
                    packed as u8,
                    (packed >> 8) as u8,
                ))
                .await;
            }
            // Client::SetPrimaryWeaponOrnamentation / SetSecondaryWeaponOrnamentation(model_id)
            "SetPrimaryWeaponOrnamentation" | "SetSecondaryWeaponOrnamentation" => {
                let (slot, texture) = if key == "SetPrimaryWeaponOrnamentation" {
                    (crate::inventory_profile::invslot::slotPrimary, 7.0)
                } else {
                    (crate::inventory_profile::invslot::slotSecondary, 8.0)
                };
                let model = a[0] as i64 as u32;
                let Some(inst) = self.cl(id).and_then(|c| {
                    c.items.inv.get_mut(slot).map(|i| {
                        i.ornament_idfile = model;
                        i.clone()
                    })
                }) else {
                    return;
                };
                Box::pin(self.inv_save(id, crate::inventory::Save::Slot(slot))).await;
                self.send_item_packet(id, slot, &inst, crate::inventory::packet_type::TRADE);
                self.quest_mob_set(id, "WearChange", [texture, f64::from(model), 0.0, 0.0]);
                if let Some(c) = self.cl(id) {
                    c.message(
                        crate::inventory::chat_color::YELLOW,
                        if slot == crate::inventory_profile::invslot::slotPrimary {
                            "Your primary weapon appearance has been modified."
                        } else {
                            "Your secondary weapon appearance has been modified."
                        },
                    );
                }
            }
            // Client::LockSharedTask(lock) / EndSharedTask([send_fail])
            "LockSharedTask" => self.lock_shared_task(id, a[0] != 0.0),
            "EndSharedTask" => self.end_shared_task(id, a[0] != 0.0),
            // Client::CheckIncreaseSkill(skill, target[, chance_mod]): a skill up on its chance (the target is a mob or 0)
            "CheckIncreaseSkill" => {
                let target = (a[1] > 0.0).then_some(a[1] as u16);
                self.check_increase_skill(id, a[0] as i64 as usize, target, a[2] as i64 as i32);
            }
            // Client::CheckSpecializeIncrease(spell_id)
            "CheckSpecializeIncrease" => {
                let skill = self.spells.get(a[0] as i64 as u16).map(|s| s.formula.skill);
                if let Some(skill) = skill {
                    self.check_specialize_increase(id, skill);
                }
            }
            // Client::OpenLFGuildWindow: OP_LFGuild with the window command 6
            "OpenLFGuildWindow" => {
                if let Some(c) = self.cl(id) {
                    let mut b = 6u32.to_le_bytes().to_vec();
                    b.extend(0u32.to_le_bytes());
                    c.queue(eq_rof2::ops::OP_LFGuild, b);
                }
            }
            // Client::SendOPTranslocateConfirm(caster, spell_id)
            "SendOPTranslocateConfirm" => {
                self.send_translocate_confirm(id, a[0] as u16, a[1] as i64 as u16);
            }
            // Client::UpdateGroupAAs(points, type): group (0) or raid (1) leadership points, then the update
            "UpdateGroupAAs" => {
                if let Some(c) = self.cl(id) {
                    let points = a[0] as i64 as i32 as u32;
                    match a[1] as i64 as u32 {
                        0 => {
                            c.pp.group_leadership_points =
                                { c.pp.group_leadership_points }.wrapping_add(points)
                        }
                        1 => {
                            c.pp.raid_leadership_points =
                                { c.pp.raid_leadership_points }.wrapping_add(points)
                        }
                        _ => {}
                    }
                    crate::leadership::send_leadership_exp_update(c);
                }
            }
            // Client::Escape
            "Escape" => self.client_escape(id),
            // Client::ResetLeadershipAA
            "ResetLeadershipAA" => Box::pin(self.reset_leadership_aa(id)).await,
            // Client::ResetAlternateAdvancementRank(aa_id)
            "ResetAlternateAdvancementRank" => {
                if let Some(data) = self.zone.as_ref().map(|z| z.aa.clone()) {
                    Box::pin(self.reset_aa_rank(id, &data, a[0] as i64 as i32)).await;
                }
            }
            // Client::UseDiscipline(spell_id, target_id): the cast of the discipline slot as the client sends it
            "UseDiscipline" => {
                let mut req: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
                req.slot = 23;
                req.spell_id = a[0] as i64 as u32;
                req.target_id = a[1] as i64 as u32;
                let bytes = eq_rof2::pod::bytes(&req).to_vec();
                Box::pin(self.handle_cast_spell(id, &bytes)).await;
            }
            "SetBaseClass" => {
                if let Some(c) = self.cl(id) {
                    c.pp.class_ = a[0] as i64 as u32;
                }
            }
            // EntityList::ClearFeignAggro(who) / OpenDoorsNear(opener)
            "ClearFeignAggro" => self.clear_feign_aggro(id),
            "OpenDoorsNear" => self.open_doors_near(id),
            "SetPetType" => {
                if let Some(p) = self.entity.npcs.get_mut(&id).and_then(|n| n.pet.as_mut()) {
                    p.pet_type = a[0] as i64 as u8;
                }
            }
            _ => {}
        }
    }

    /// `Mob::SendWearChange(slot)` for a client or an NPC, to every client; `color` replaces the slot's tint
    pub(crate) fn send_mob_wear_change(&mut self, id: u16, slot: u8, color: Option<u32>) {
        if slot > 8 {
            return;
        }
        if let Some(n) = self.entity.npcs.get(&id) {
            let mut w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::zeroed();
            w.spawn_id = id;
            w.material = n.equipment_material(slot);
            w.hero_forge_model = n.heros_forge_model(slot);
            w.color.Color = color.unwrap_or(n.armor_tint[usize::from(slot)]);
            w.wear_slot_id = slot;
            self.entity.queue_clients(
                Some(id),
                false,
                eq_rof2::ops::OP_WearChange,
                eq_rof2::pod::bytes(&w),
            );
        } else {
            self.send_wear_change(id, usize::from(slot));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn server_with_npc() -> (Server, u16, u16) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = NpcType {
            name: "Guard_Test".into(),
            runspeed: 1.25,
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.character_id = 8;
        let cid = s.entity.add_client(c);
        (s, id, cid)
    }

    #[tokio::test]
    async fn tint_wear_change_speed_target_haste_and_pet_state() {
        let (mut s, id, cid) = server_with_npc();
        // SetSlotTint: the color has the alpha byte when it is not black, and the clients are told
        s.quest_mob_more_set(id, "SetSlotTint", [2.0, 255.0, 16.0, 1.0])
            .await;
        assert_eq!(s.entity.npcs[&id].armor_tint[2], 0xFFFF_1001);
        s.quest_mob_more_set(id, "SetSlotTint", [3.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(s.entity.npcs[&id].armor_tint[3], 0);
        s.quest_mob_more_set(id, "SetSlotTint", [9.0, 1.0, 1.0, 1.0])
            .await;
        let sent = s
            .entity
            .clients
            .get_mut(&cid)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
            .count();
        assert_eq!(sent, 2, "the slot past the profile sends nothing");
        s.quest_mob_more_set(id, "SendWearChange", [2.0, 0.0, 0.0, 0.0])
            .await;
        let sent = s
            .entity
            .clients
            .get_mut(&cid)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
            .count();
        assert_eq!(sent, 3);
        // speeds
        assert_eq!(
            s.quest_mob_more_get(id, "GetRunspeed"),
            Some(f64::from(s.entity.npcs[&id].runspeed_int()))
        );
        assert!(s.quest_mob_more_get(id, "GetRunspeed").unwrap() > 0.0);
        // IsTargeted follows a client's target; IsBerserk a client's state
        assert_eq!(s.quest_mob_more_get(id, "IsTargeted"), Some(0.0));
        s.entity.clients.get_mut(&cid).unwrap().combat.target = Some(id);
        assert_eq!(s.quest_mob_more_get(id, "IsTargeted"), Some(1.0));
        assert_eq!(
            s.quest_mob_more_get(id, "IsBerserk"),
            None,
            "an NPC is never berserk here"
        );
        s.entity.clients.get_mut(&cid).unwrap().combat.berserk = true;
        assert_eq!(s.quest_mob_more_get(cid, "IsBerserk"), Some(1.0));
        // SetExtraHaste of a client (not saved: no database)
        s.quest_mob_more_set(cid, "SetExtraHaste", [40.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(s.entity.clients[&cid].extra_haste, 40);
        // the pet state of an NPC pet
        s.quest_mob_more_set(id, "SetPetOrder", [1.0, 0.0, 0.0, 0.0])
            .await;
        assert!(
            s.entity.npcs[&id].pet.is_none(),
            "not a pet: nothing changes"
        );
        s.entity.npcs.get_mut(&id).unwrap().pet =
            Some(crate::pets::PetState::new(cid, b"o".to_vec(), 0, 0, 0));
        s.quest_mob_more_set(id, "SetPetOrder", [1.0, 0.0, 0.0, 0.0])
            .await;
        let p = s.entity.npcs[&id].pet.as_ref().unwrap();
        assert_eq!(
            (p.order, p.previous_order),
            (PetOrder::Sit, PetOrder::Follow)
        );
        s.quest_mob_more_set(id, "SetPetOrder", [2.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(id, "SetPetType", [5.0, 0.0, 0.0, 0.0])
            .await;
        let p = s.entity.npcs[&id].pet.as_ref().unwrap();
        assert_eq!(
            (p.order, p.previous_order, p.pet_type),
            (PetOrder::Guard, PetOrder::Follow, 5)
        );
    }

    #[tokio::test]
    async fn ldon_points_aa_percent_and_aa_points() {
        let (mut s, _id, cid) = server_with_npc();
        // LDoN: wins and losses of a theme, removal goes down, the points set the total
        s.quest_mob_more_set(cid, "AddLDoNWin", [1.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "AddLDoNWin", [1.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "RemoveLDoNWin", [1.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "AddLDoNLoss", [3.0, 0.0, 0.0, 0.0])
            .await;
        let pp = &s.entity.clients[&cid].pp;
        assert_eq!(
            (pp.ldon_wins_guk, pp.ldon_losses_mmc, pp.ldon_losses_guk),
            (1, 1, 0)
        );
        s.quest_mob_more_set(cid, "SetLDoNPoints", [2.0, 40.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "SetLDoNPoints", [5.0, 2.0, 0.0, 0.0])
            .await;
        let pp = &s.entity.clients[&cid].pp;
        assert_eq!(
            (
                pp.ldon_points_mir,
                pp.ldon_points_tak,
                pp.ldon_points_available
            ),
            (40, 2, 42)
        );
        // the AA exp percent switches with a message and clamps at 100
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.quest_mob_more_set(cid, "SetAAEXPPercentage", [50.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].epp.perAA }, 50);
        s.quest_mob_more_set(cid, "SetAAEXPPercentage", [200.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].epp.perAA }, 100);
        // AA points: the removal needs them (the Lua call checks), raises EVENT_AA_LOSS
        s.entity.clients.get_mut(&cid).unwrap().pp.aapoints = 10;
        s.quest_mob_more_set(cid, "RemoveAAPoints", [4.0, 0.0, 0.0, 0.0])
            .await;
        let points = { s.entity.clients[&cid].pp.aapoints };
        assert_eq!(points, 6);
        s.quest_mob_more_set(cid, "RemoveAAPoints", [40.0, 0.0, 0.0, 0.0])
            .await;
        let points = { s.entity.clients[&cid].pp.aapoints };
        assert_eq!(points, 6, "not enough points: nothing");
        assert_eq!(s.quest_mob_more_get(cid, "GetAAEXPPercentage"), Some(0.0));
    }

    #[tokio::test]
    async fn afk_feigned_max_level_consumption_and_exp_flag() {
        let (mut s, _id, cid) = server_with_npc();
        // an empty inventory weighs nothing (the weight rules are the tests of `vitals::current_weight`)
        assert_eq!(s.quest_mob_more_get(cid, "CalcCurrentWeight"), Some(0.0));
        assert_eq!(s.quest_mob_more_get(9999, "CalcCurrentWeight"), None);
        s.quest_mob_more_set(cid, "SetClientMaxLevel", [60.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(s.quest_mob_more_get(cid, "GetClientMaxLevel"), Some(60.0));
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.quest_mob_more_set(cid, "SetConsumption", [3000.0, 2000.0, 0.0, 0.0])
            .await;
        let c = &s.entity.clients[&cid];
        let (h, t) = ({ c.pp.hunger_level }, { c.pp.thirst_level });
        assert_eq!((h, t), (3000, 2000));
        assert!(c.outbox.iter().any(|(o, _)| *o == eq_rof2::ops::OP_Stamina));
        s.quest_mob_more_set(cid, "SetFeigned", [1.0, 0.0, 0.0, 0.0])
            .await;
        assert!(s.entity.clients[&cid].combat.feigned);
        s.quest_mob_more_set(cid, "SetFeigned", [0.0, 0.0, 0.0, 0.0])
            .await;
        assert!(!s.entity.clients[&cid].combat.feigned);
        s.quest_mob_more_set(cid, "SetAFK", [1.0, 0.0, 0.0, 0.0])
            .await;
        assert!(s.entity.clients[&cid].is_afk);
        s.quest_mob_more_set(cid, "SetAFK", [0.0, 0.0, 0.0, 0.0])
            .await;
        assert!(!s.entity.clients[&cid].is_afk);
        // the flag follows the row: with no database to write it stays
        let before = s.entity.clients[&cid].exp_enabled;
        s.quest_mob_more_set(cid, "SetEXPEnabled", [0.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(s.entity.clients[&cid].exp_enabled, before);
    }

    #[tokio::test]
    async fn bind_point_skill_points_skills_and_base_class() {
        let (mut s, _id, cid) = server_with_npc();
        // to a zone, an instance and a place; the heading stays the client's
        s.entity.clients.get_mut(&cid).unwrap().position = [1.0, 2.0, 3.0, 77.0];
        let packed = f64::from((13u32 + 1) << 16 | 5);
        s.quest_mob_more_set(cid, "SetBindPoint", [packed, 10.0, 20.0, 30.0])
            .await;
        let b = { s.entity.clients[&cid].pp.binds[0] };
        assert_eq!((b.zone_id, b.instance_id), (13, 5));
        assert_eq!((b.x, b.y, b.z, b.heading), (10.0, 20.0, 30.0, 77.0));
        // no arguments: the zone the client is in (qeynos2, id 2)
        s.quest_mob_more_set(cid, "SetBindPoint", [0.0; 4]).await;
        let b = { s.entity.clients[&cid].pp.binds[0] };
        let zid = { b.zone_id };
        assert_eq!(zid, 2);
        s.quest_mob_more_set(cid, "SetSkillPoints", [9.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].pp.points }, 9);
        s.quest_mob_more_set(cid, "IncreaseSkill", [5.0, 3.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "IncreaseSkill", [5.0, 1.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "IncreaseSkill", [200.0, 1.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "IncreaseSkill", [-1.0, 1.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].pp.skills }[5], 4);
        s.quest_mob_more_set(cid, "SetBaseClass", [4.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].pp.class_ }, 4);
    }

    #[tokio::test]
    async fn leadership_reset_and_a_discipline_not_learned() {
        let (mut s, _id, cid) = server_with_npc();
        s.entity
            .clients
            .get_mut(&cid)
            .unwrap()
            .pp
            .group_leadership_points = 4;
        s.quest_mob_more_set(cid, "UseDiscipline", [5000.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "ResetAlternateAdvancementRank", [5.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "ResetLeadershipAA", [0.0; 4])
            .await;
        assert_eq!({ s.entity.clients[&cid].pp.group_leadership_points }, 0);
    }

    #[tokio::test]
    async fn set_exp_sets_the_totals_and_turns_aa_experience_into_points() {
        let (mut s, _id, cid) = server_with_npc();
        s.quest_mob_more_set(cid, "SetEXP", [500.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].pp.exp }, 500);
        s.quest_mob_more_set(cid, "SetEXP", [500.0, 100_000_000.0, 0.0, 0.0])
            .await;
        let c = &s.entity.clients[&cid];
        assert!({ c.pp.aapoints } > 0, "points from the AA experience");
        assert!({ c.pp.expAA } < 100_000_000);
        s.quest_mob_more_set(cid, "SetEXP", [100.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!({ s.entity.clients[&cid].pp.exp }, 100);
        assert_eq!({ s.entity.clients[&cid].pp.expAA }, 0);
    }

    #[tokio::test]
    async fn stats_trade_xtargets_material_dye_and_ornamentation_calls() {
        let (mut s, _id, cid) = server_with_npc();
        let stat = |s: &Server| {
            ({ s.entity.clients[&cid].pp.STR }, {
                s.entity.clients[&cid].pp.CHA
            })
        };
        s.quest_mob_more_set(cid, "SetStats", [0.0, 70.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s).0, 70);
        s.quest_mob_more_set(cid, "SetStats", [0.0, 300.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s).0, 255);
        s.quest_mob_more_set(cid, "SetStats", [0.0, -5.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s).0, 0);
        s.quest_mob_more_set(cid, "IncStats", [6.0, 10.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s).1, 20, "twice the value");
        s.quest_mob_more_set(cid, "IncStats", [6.0, 200.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s).1, 255);
        // a decrease past zero wraps in the C++ and lands on 255
        s.quest_mob_more_set(cid, "SetStats", [0.0, 1.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "IncStats", [0.0, -5.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s).0, 255);
        // a type past the stats is refused, one of the resists changes nothing
        let before = stat(&s);
        s.quest_mob_more_set(cid, "SetStats", [12.0, 9.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "SetStats", [8.0, 9.0, 0.0, 0.0])
            .await;
        assert_eq!(stat(&s), before);
        // the calls with nothing to act on
        s.quest_mob_more_set(cid, "Escape", [0.0; 4]).await;
        assert_ne!({ s.entity.clients[&cid].mob.nobuff_invisible }, 0);
        s.quest_mob_more_set(cid, "ClearXTargets", [0.0; 4]).await;
        s.quest_mob_more_set(cid, "ResetTrade", [0.0; 4]).await;
        s.quest_mob_more_set(cid, "SetMaterial", [7.0, 999_999.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "SetPrimaryWeaponOrnamentation", [5.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_more_set(cid, "SetSecondaryWeaponOrnamentation", [5.0, 0.0, 0.0, 0.0])
            .await;
        // DyeArmorBySlot with nothing worn: the profile's tint and the wear change
        let packed = f64::from(30u32 | (1 << 8));
        s.quest_mob_more_set(cid, "DyeArmorBySlot", [2.0, 10.0, 20.0, packed])
            .await;
        let t = { s.entity.clients[&cid].pp.item_tint.Slot[2].Color };
        assert_eq!(t & 0xFF_FFFF, (10 << 16) | (20 << 8) | 30);
    }

    #[tokio::test]
    async fn medding_in_zone_and_aggro_count_reads() {
        let (mut s, _id, cid) = server_with_npc();
        assert_eq!(s.quest_mob_more_get(cid, "InZone"), Some(1.0));
        assert_eq!(s.quest_mob_more_get(9999, "InZone"), Some(0.0));
        assert_eq!(s.quest_mob_more_get(cid, "GetAggroCount"), Some(0.0));
        s.entity.clients.get_mut(&cid).unwrap().vitals.aggro_count = 3;
        assert_eq!(s.quest_mob_more_get(cid, "GetAggroCount"), Some(3.0));
        assert_eq!(s.quest_mob_more_get(cid, "TGB"), Some(0.0));
        s.entity.clients.get_mut(&cid).unwrap().tgb = true;
        assert_eq!(s.quest_mob_more_get(cid, "TGB"), Some(1.0));
        s.entity.clients.get_mut(&cid).unwrap().casting.target_ring = [1.5, 2.5, 3.5];
        assert_eq!(s.quest_mob_more_get(cid, "GetTargetRingY"), Some(2.5));
        assert_eq!(s.quest_mob_more_get(cid, "GetRawItemAC"), Some(0.0));
        s.entity.clients.get_mut(&cid).unwrap().lead_bonus.offense = 19;
        assert_eq!(s.quest_mob_more_get(cid, "CalcATK"), Some(19.0));
        let standing = s.quest_mob_more_get(cid, "IsMedding");
        assert_eq!(standing, Some(0.0));
    }
}
