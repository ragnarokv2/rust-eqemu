//! More `Mob` / `Client` calls of scripts: `GetRunspeed` / `GetWalkspeed`, `IsTargeted`, `IsBerserk`,
//! `SendWearChange`, `SetSlotTint`, `SetExtraHaste`, `SetPetOrder`, `SetPetType`.
//!
//! Shortcuts: `IsTargeted` is true while a client has the mob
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
            "GetWalkspeed" => match self.entity.npcs.get(&id) {
                Some(n) => f64::from(n.walkspeed_int()),
                None => f64::from(self.client_walk_speed(id)?),
            },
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
                    self.refresh_melee_attack_timers(id);
                } else if let Some(n) = self.entity.npcs.get_mut(&id) {
                    // any mob: extra_haste = haste (only a client or bot saves it)
                    n.extra_haste = haste;
                    if let Some(b) = n.bot.as_deref().filter(|_| save) {
                        let bid = b.bot_id;
                        self.db
                            .raw(&format!(
                                "UPDATE {} SET extra_haste = {haste} WHERE bot_id = {bid}",
                                self.db.t("bot_data")
                            ))
                            .await;
                    }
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
                } else if let Some(n) = self.entity.npcs.get_mut(&id) {
                    // a mob that is no pet keeps the order too (a pet's owner, a script's NPC)
                    n.loose_pet_order = Some(order);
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
                    None,
                )
                .await;
            }
            // Mob::SetPseudoRoot(on) of an NPC: it stands its ground
            "SetPseudoRoot" => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.pseudo_rooted = a[0] != 0.0;
                    if n.pseudo_rooted {
                        crate::movement::stop_navigation(n);
                    }
                }
            }
            // Client::UseDiscipline(spell, target): the cast (its checks passed when the script asked)
            "UseDiscipline" => {
                if self.entity.clients.contains_key(&id) {
                    self.quest_use_discipline(id, a[0] as u32, a[1] as u32)
                        .await;
                }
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
                } else if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.loose_pet_type = Some(a[0] as i64 as u8);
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
        if let Some(w) = self.npc_wear_change_packet(id, slot, color) {
            self.entity
                .queue_clients(Some(id), false, eq_rof2::ops::OP_WearChange, &w);
        } else {
            self.send_wear_change(id, usize::from(slot));
        }
    }

    /// The OP_WearChange of one material slot of an NPC
    pub(crate) fn npc_wear_change_packet(
        &self,
        id: u16,
        slot: u8,
        color: Option<u32>,
    ) -> Option<Vec<u8>> {
        let n = self.entity.npcs.get(&id)?;
        let mut w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::zeroed();
        w.spawn_id = id;
        w.material = n.equipment_material(slot);
        w.hero_forge_model = n.heros_forge_model(slot);
        w.color.Color = color.unwrap_or_else(|| n.equipment_color(slot));
        w.wear_slot_id = slot;
        Some(eq_rof2::pod::bytes(&w).to_vec())
    }

    /// `Mob::SendArmorAppearance(one_client)`: the clients do not show the armor of a spawn packet reliably, so
    /// an NPC of a player race sends a wear change for each slot that holds an item (to `to`, else everybody).
    /// Then every mob sends a wear change for each slot its texture profile gives a texture.
    pub(crate) fn send_armor_appearance(&mut self, id: u16, to: Option<u16>) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let profile = m.texture_profile;
        let mut packets: Vec<Vec<u8>> = vec![];
        if let Some(n) = self.entity.npcs.get(&id)
            && crate::npc::is_player_race(n.race)
        {
            packets.extend(
                (0..=8u8)
                    .filter(|&slot| {
                        let inv =
                            crate::inventory_profile::InventoryProfile::calc_slot_from_material(
                                slot,
                            );
                        usize::try_from(inv)
                            .ok()
                            .and_then(|i| n.equipment.get(i))
                            .is_some_and(Option::is_some)
                    })
                    .filter_map(|slot| self.npc_wear_change_packet(id, slot, None)),
            );
        }
        // Mob::SendWearChange of each slot with a texture profile material
        for slot in (0..9u8).filter(|&s| profile[usize::from(s)] != 0) {
            let w = if self.entity.npcs.contains_key(&id) {
                self.npc_wear_change_packet(id, slot, None)
            } else {
                self.wear_change_packet(id, usize::from(slot))
            };
            packets.extend(w);
        }
        for w in packets {
            match to {
                Some(c) => {
                    if let Some(c) = self.entity.clients.get_mut(&c) {
                        c.queue(eq_rof2::ops::OP_WearChange, w);
                    }
                }
                None => self
                    .entity
                    .queue_clients(Some(id), false, eq_rof2::ops::OP_WearChange, &w),
            }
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

    /// Mob::SetMobTextureProfile: a texture a script's WearChange gives a mob stays its look: an NPC's later
    /// wear changes and armor appearance show it, as does a client's spawn. Before, the next spawn or wear change
    /// showed the old look again.
    #[test]
    fn a_wear_change_texture_stays_the_mobs_look() {
        let (mut s, id, cid) = server_with_npc();
        s.quest_mob_set(id, "WearChange", [1.0, 21.0, 0.0, 0.0]);
        assert_eq!(s.entity.npcs[&id].equipment_material(1), 21);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.send_armor_appearance(id, Some(cid));
        let sent: Vec<(u8, u32)> = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
            .map(|(_, b)| {
                let w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::read(b).unwrap();
                (w.wear_slot_id, w.material)
            })
            .collect();
        assert_eq!(sent, [(1, 21)]);
        s.quest_mob_set(cid, "WearChange", [4.0, 7.0, 0.0, 0.0]);
        let spawn = s.entity.clients[&cid].fill_spawn_struct(false);
        assert_eq!({ spawn.spawn.equipment.Slot[4].Material }, 7);
    }

    /// `Mob::SendArmorAppearance`: an NPC of a player race sends a wear change for each slot holding an item;
    /// another race sends none.
    #[test]
    fn a_player_race_npc_resends_the_look_of_its_items() {
        use crate::inventory_profile::invslot::{slotChest, slotPrimary};
        let (mut s, id, cid) = server_with_npc();
        let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        item.Material = 3;
        item.IDFile[..4].copy_from_slice(&[b'I' as i8, b'T' as i8, b'1' as i8, b'0' as i8]);
        let item = Arc::new(item);
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.equipment[slotChest as usize] = Some(item.clone());
        n.equipment[slotPrimary as usize] = Some(item);
        let wear = |s: &mut Server, race: u16| -> Vec<(u8, u32)> {
            s.entity.npcs.get_mut(&id).unwrap().race = race;
            s.send_armor_appearance(id, Some(cid));
            let c = s.entity.clients.get_mut(&cid).unwrap();
            let v = c
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
                .map(|(_, b)| {
                    let w: eq_rof2::structs::emu::WearChange_Struct =
                        eq_rof2::pod::read(b).unwrap();
                    (w.wear_slot_id, { w.material })
                })
                .collect();
            c.outbox.clear();
            v
        };
        assert_eq!(wear(&mut s, 1), [(1, 3), (7, 10)]);
        assert_eq!(wear(&mut s, 50), []);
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
        // a client's walk (before: nothing to answer)
        assert_eq!(s.quest_mob_more_get(cid, "GetWalkspeed"), Some(12.0));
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
        // an NPC reads 0 at spawn (its attack speed is not extra haste) and keeps what a script sets
        assert_eq!(s.quest_mob_get(id, "GetExtraHaste", [0.0; 2]), Some(0.0));
        s.quest_mob_more_set(id, "SetExtraHaste", [30.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(s.quest_mob_get(id, "GetExtraHaste", [0.0; 2]), Some(30.0));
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

    /// Client:SetBindPoint with a heading (Client::SetBindPoint2) binds with that heading, not the
    /// client's. Before, the sixth argument was dropped.
    #[tokio::test]
    async fn bind_point_with_a_heading() {
        let (mut s, _id, cid) = server_with_npc();
        s.entity.clients.get_mut(&cid).unwrap().position = [1.0, 2.0, 3.0, 77.0];
        s.quest_do(eq_quest_lua::HostAction::MobOp {
            id: u32::from(cid),
            op: eq_quest_lua::MobOp::SetBindPoint2 {
                to_zone: 13,
                to_instance: 5,
                loc: [10.0, 20.0, 30.0, 128.0],
            },
        })
        .await;
        let b = { s.entity.clients[&cid].pp.binds[0] };
        assert_eq!((b.zone_id, b.instance_id), (13, 5));
        assert_eq!((b.x, b.y, b.z, b.heading), (10.0, 20.0, 30.0, 128.0));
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
}
