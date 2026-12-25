//! The small `Merc` and merc-owner functions of zone/merc.cpp the rest of the port reaches through other
//! shapes: `Merc::UpdateMercStats`, `Client::UpdateMercLevel`, `Client::CheckCanRetainMerc`,
//! `Client::InitializeMercInfo`, `Merc::GetMercenaryOwner`, `Merc::GetOwnerOrSelf`, `Merc::IsSitting`,
//! `Merc::IsStanding`, `Merc::AddItem`, `Merc::SetMercData`, `Merc::Zone` and `Merc::ProcessClientZoneChange`.
//!
//! Not here: the name type of the template (nothing reads it). Upstream's only call of
//! `Merc::UpdateMercAppearance` is commented out.

use std::sync::Arc;

use crate::Server;
use crate::merc::{MercState, MercTemplate};
use crate::merc_calc::calc_max_vitals;
use crate::merc_mob::scale_merc_type;
use crate::npc::{EA_STANDING, Npc};

/// `AppearanceType::WhoLevel`
const APPEARANCE_WHO_LEVEL: u16 = 1;

/// `Merc::IsSitting` (merc.cpp:3914): sitting and not moving.
pub fn is_sitting(n: &Npc) -> bool {
    n.appearance == 1 && !n.moving
}

/// `Merc::IsStanding` (merc.cpp:3923)
pub fn is_standing(n: &Npc) -> bool {
    n.appearance == EA_STANDING
}

/// `Merc::SetMercData` (merc.cpp:5625): what the template says of the merc.
pub fn set_merc_data(m: &mut MercState, t: &MercTemplate) {
    m.template_id = t.merc_template_id;
    m.merc_type = t.merc_type;
    m.merc_sub_type = t.merc_sub_type;
    m.proficiency_id = t.proficiency_id;
    m.tier_id = t.tier_id;
    m.cost_formula = t.cost_formula;
}

impl crate::client::Client {
    /// `Client::InitializeMercInfo` (merc.cpp:5566): every slot an empty `MercInfo`.
    pub fn initialize_merc_info(&mut self) {
        for i in &mut self.merc_info {
            *i = crate::merc::MercInfo::default();
        }
    }
}

impl Server {
    /// `Merc::GetMercenaryOwner` (merc.cpp:4106): the entity id of the owner when it is a client.
    pub fn merc_mercenary_owner(&self, merc: u16) -> Option<u16> {
        let owner = self.entity.npcs.get(&merc)?.merc.as_deref()?.owner;
        self.entity.clients.contains_key(&owner).then_some(owner)
    }

    /// `Merc::GetOwnerOrSelf` (merc.cpp:4079): the owner, or the merc itself.
    pub fn merc_owner_or_self(&self, merc: u16) -> u16 {
        self.merc_mercenary_owner(merc).unwrap_or(merc)
    }

    /// `Merc::AddItem` (merc.cpp:4662): the item in the slot, then `UpdateEquipmentLight`.
    pub fn merc_add_item(&self, n: &mut Npc, slot: usize, item_id: u32) {
        if slot < n.equipment.len() {
            n.equipment[slot] = self.get_item(item_id);
        }
        let source = &self.items.source;
        crate::loot::update_equipment_light(n, &|i| source.get_item(i));
    }

    /// `Merc::UpdateMercAppearance` (merc.cpp:4610): the look of every slot the merc wears to the zone, then
    /// its light when that changed.
    pub fn merc_update_appearance(&mut self, merc: u16) {
        let Some(n) = self.entity.npcs.get(&merc) else {
            return;
        };
        let worn: Vec<usize> = (0..=22)
            .filter(|&i| n.equipment.get(i).is_some_and(Option::is_some))
            .collect();
        for i in worn {
            let material =
                crate::inventory_profile::InventoryProfile::calc_material_from_slot(i as i16);
            if material != 255
                && let Some(w) = self.npc_wear_change_packet(merc, material, None)
            {
                self.entity
                    .queue_clients(Some(merc), false, eq_rof2::ops::OP_WearChange, &w);
            }
        }
        self.npc_update_light(merc);
    }

    /// `Merc::Signal` (merc.cpp:5968): EVENT_SIGNAL of the merc with the signal id.
    pub fn merc_signal(&mut self, merc: u16, signal_id: i32) {
        self.quest_event_npc(
            crate::quest::Event::Signal,
            merc,
            None,
            &signal_id.to_string(),
            0,
            &[],
        );
    }

    /// `Merc::SendPayload` (merc.cpp:5975): EVENT_PAYLOAD of the merc with "id value".
    pub fn merc_send_payload(&mut self, merc: u16, payload_id: i32, payload_value: &str) {
        self.quest_event_npc(
            crate::quest::Event::Payload,
            merc,
            None,
            &format!("{payload_id} {payload_value}"),
            0,
            &[],
        );
    }

    /// `Merc::Zone` (merc.cpp:5364): save, then depop.
    pub async fn merc_zone(&mut self, merc: u16) {
        self.merc_save(merc).await;
        self.merc_depop(merc).await;
    }

    /// `Merc::ProcessClientZoneChange` (merc.cpp:5111): the merc zones with its owner.
    pub async fn merc_process_client_zone_change(&mut self, merc: u16, owner: Option<u16>) {
        if owner.is_some() {
            self.merc_zone(merc).await;
        }
    }

    /// `Client::CheckCanRetainMerc` (merc.cpp:4920): with `Mercs:ChargeMercPurchaseCost` the owner must have
    /// the upkeep (plat) in money, else it is told (response 14).
    pub fn client_check_can_retain_merc(&mut self, id: u16, upkeep: u32) -> bool {
        if self.rules.b("Mercs:ChargeMercPurchaseCost")
            && self.get_merc(id).is_some()
            && upkeep > 0
            && self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.get_carried_money() < u64::from(upkeep) * 100)
        {
            self.send_merc_response_packets(id, 14);
            return false;
        }
        true
    }

    /// `Merc::UpdateMercStats` (merc.cpp:4431): the merc takes the stats of its type at the owner's level,
    /// scaled; `setmax` fills its hit points, mana and endurance.
    pub async fn merc_update_stats(&mut self, merc: u16, c: u16, setmax: bool) {
        let Some(cl) = self.entity.clients.get(&c) else {
            return;
        };
        let (tid, level) = (
            cl.merc_info[cl.merc_slot as usize].merc_template_id,
            cl.level,
        );
        if tid == 0 {
            return;
        }
        let Some(race) = self.entity.npcs.get(&merc).map(|n| n.race) else {
            return;
        };
        crate::log!(
            Mercenaries,
            "Updating Mercenary Stats for {} ({}).",
            self.name_of(merc),
            self.name_of(c)
        );
        let Some(npc_id) = self
            .zone
            .as_mut()
            .map(|z| z.merc.get_or_insert(tid).merc_npc_id)
        else {
            return;
        };
        let Some(mut t) = self
            .get_mercenary_type(npc_id, race, u32::from(level))
            .await
        else {
            return;
        };
        let scalepercent = t.scalerate * self.rules.i("Mercs:ScaleRate") / 100;
        scale_merc_type(&mut t, scalepercent);
        let lead = self.merc_leadership(merc);
        let Some(n) = self.entity.npcs.get_mut(&merc) else {
            return;
        };
        let nt = Arc::make_mut(&mut n.npc_type);
        nt.max_hp = t.max_hp;
        nt.level = t.level;
        let (d, s) = (&mut nt.combat, &t.combat);
        d.mana = s.mana;
        d.mana_regen = s.mana_regen;
        d.hp_regen = s.hp_regen;
        d.hp_regen_per_second = s.hp_regen_per_second;
        d.max_damage = s.max_damage;
        d.min_damage = s.min_damage;
        d.ac = s.ac;
        d.atk = s.atk;
        d.strength = s.strength;
        d.stamina = s.stamina;
        d.dexterity = s.dexterity;
        d.agility = s.agility;
        d.wisdom = s.wisdom;
        d.intelligence = s.intelligence;
        d.charisma = s.charisma;
        d.resists[..6].copy_from_slice(&s.resists[..6]);
        d.attack_count = s.attack_count;
        d.attack_delay = s.attack_delay;
        d.spell_scale = s.spell_scale;
        d.heal_scale = s.heal_scale;
        n.level = t.level;
        calc_max_vitals(n, lead);
        if setmax && scalepercent > 0 {
            n.mob.current_hp = n.mob.max_hp;
            n.mob.mana = n.mob.max_mana;
            n.mob.endurance = n.mob.max_end;
        }
    }

    /// `Client::UpdateMercLevel` (merc.cpp:5682): the merc's stats at the new level, and its who-level.
    pub async fn client_update_merc_level(&mut self, id: u16) {
        let Some(merc) = self.get_merc(id) else {
            return;
        };
        self.merc_update_stats(merc, id, false).await;
        let level = self
            .entity
            .npcs
            .get(&merc)
            .map_or(0, |n| u32::from(n.level));
        self.send_appearance(merc, APPEARANCE_WHO_LEVEL, level, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// merc.cpp:3914-3930: sitting means sitting and standing still.
    #[test]
    fn sitting_and_standing() {
        let (mut s, _o, m, _n) = crate::merc_process::tests::world(1, vec![]);
        let n = s.entity.npcs.get_mut(&m).unwrap();
        n.appearance = 1;
        n.moving = false;
        assert!(is_sitting(n) && !is_standing(n));
        n.moving = true;
        assert!(!is_sitting(n));
        // what a script's IsSitting reads
        assert_ne!(s.npc_info(&s.entity.npcs[&m]).posture, 1);
        let n = s.entity.npcs.get_mut(&m).unwrap();
        n.moving = false;
        assert_eq!(s.npc_info(&s.entity.npcs[&m]).posture, 1);
        let n = s.entity.npcs.get_mut(&m).unwrap();
        n.appearance = EA_STANDING;
        assert!(is_standing(n));
    }

    /// merc.cpp:4106-4090: the owner is the merc's client; without one the merc is its own owner.
    #[test]
    fn the_owner_or_the_merc_itself() {
        let (mut s, owner, m, _n) = crate::merc_process::tests::world(1, vec![]);
        assert_eq!(s.merc_mercenary_owner(m), Some(owner));
        assert_eq!(s.merc_owner_or_self(m), owner);
        s.entity
            .npcs
            .get_mut(&m)
            .unwrap()
            .merc
            .as_deref_mut()
            .unwrap()
            .owner = 0;
        assert_eq!(s.merc_mercenary_owner(m), None);
        assert_eq!(s.merc_owner_or_self(m), m);
    }

    /// merc.cpp:5625: a template's six values.
    #[test]
    fn the_template_sets_the_merc_data() {
        let mut m = MercState::default();
        let t = MercTemplate {
            merc_template_id: 4,
            merc_type: 2,
            merc_sub_type: 3,
            proficiency_id: 5,
            tier_id: 1,
            cost_formula: 7,
            ..Default::default()
        };
        set_merc_data(&mut m, &t);
        assert_eq!(
            (
                m.template_id,
                m.merc_type,
                m.merc_sub_type,
                m.proficiency_id,
                m.tier_id,
                m.cost_formula
            ),
            (4, 2, 3, 5, 1, 7)
        );
    }

    /// merc.cpp:5566: the slots go back to empty.
    #[test]
    fn initialize_clears_the_slots() {
        let (mut s, owner, _m, _n) = crate::merc_process::tests::world(1, vec![]);
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.merc_info[0].mercid = 9;
        c.initialize_merc_info();
        assert_eq!(c.merc_info[0].mercid, 0);
    }
}
