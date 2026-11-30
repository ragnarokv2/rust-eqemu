//! The solo NPC death and non-hover client death paths from zone/attack.cpp.

use eq_formulas::{
    Formulas, Vanilla,
    combat::DamageHitInfo,
    exp::{ExpZone, con},
};
use eq_rof2::ops::*;

use crate::Server;
use crate::client::ZoneMode;
use crate::combat::{Body, client_mob, damage_type, mob_health, npc_mob};
use crate::npc::Npc;
use crate::pod;
use crate::structs::emu::{
    DeleteSpawn_Struct, ExpUpdate_Struct, NewSpawn_Struct, SpawnHPUpdate_Struct,
};
use crate::timer::Timer;

pub struct NpcCorpse {
    pub position: [f32; 4],
    pub spawn: NewSpawn_Struct,
    decay: Timer,
}

fn death_packet(target: u16, source: u16, bind: u32, hit: &DamageHitInfo) -> Vec<u8> {
    [
        u32::from(target),
        u32::from(source),
        u32::from(target),
        bind,
        u32::MAX,
        u32::from(damage_type(hit.skill)),
        hit.damage_done as u32,
        0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect()
}

fn corpse_name(n: &Npc, apostrophe: u8) -> Vec<u8> {
    let mut name = crate::npc::remove_numbers(&n.name);
    name.truncate(54);
    name.push(apostrophe);
    name.extend_from_slice(b"s_corpse");
    name
}

fn rename_packet(n: &Npc) -> Vec<u8> {
    let old = corpse_name(n, b'\'');
    let new = corpse_name(n, b'`');
    let mut data = vec![0; 200];
    data[..old.len()].copy_from_slice(&old);
    data[64..64 + old.len()].copy_from_slice(&old);
    data[128..128 + new.len()].copy_from_slice(&new);
    data[196] = 1;
    data
}

impl Server {
    pub(crate) async fn apply_melee_damage(
        &mut self,
        source: u16,
        target: u16,
        hit: &DamageHitInfo,
    ) {
        let from = self
            .entity
            .clients
            .get(&source)
            .map(Body::from)
            .or_else(|| self.npcs.npcs.get(&source).map(Body::from));
        let Some(from) = from else { return };
        if let Some(n) = self.npcs.npcs.get_mut(&target) {
            let previous = mob_health(target, n.current_hp, n.max_hp);
            n.current_hp = n.current_hp.saturating_sub(hit.damage_done.max(0));
            if n.current_hp <= 0 {
                self.npc_death(target, source, hit).await;
                return;
            }
            let packet = mob_health(target, n.current_hp, n.max_hp);
            if packet != previous {
                for c in self
                    .entity
                    .clients
                    .values_mut()
                    .filter(|c| c.combat.target == Some(target))
                {
                    c.queue_connected(OP_MobHealth, packet.clone());
                }
            }
        } else if let Some(c) = self.entity.clients.get_mut(&target) {
            let previous = c.pp.cur_hp;
            c.pp.cur_hp =
                previous.saturating_sub(hit.damage_done.clamp(0, i64::from(u32::MAX)) as u32);
            if c.pp.cur_hp == 0 && hit.damage_done > 0 {
                self.client_melee_death(target, source, hit).await;
                return;
            }
            if c.pp.cur_hp != previous {
                let m = client_mob(c, &self.combat_data, &self.rules);
                let hp = Vanilla.calc_max_hp(&m, &self.rules.formula, &self.combat_data.base);
                let packet = SpawnHPUpdate_Struct {
                    cur_hp: (i64::from(c.pp.cur_hp) - m.itembonuses.hp) as u32,
                    max_hp: (hp.max - m.itembonuses.hp) as i32,
                    spawn_id: target as i16,
                };
                c.queue(OP_HPUpdate, pod::to_vec(&packet));
            }
        }
        self.send_melee_damage(source, target, hit, from);
    }

    async fn npc_death(&mut self, target: u16, source: u16, hit: &DamageHitInfo) {
        let Some(n) = self.npcs.npcs.remove(&target) else {
            return;
        };
        let credited = n.combat.hate.damage_top();
        self.clear_combat_target(target);
        self.entity
            .queue_clients(None, false, OP_Death, &death_packet(target, source, 0, hit));

        if let Some(z) = self.zone.as_mut()
            && let Some(spawn) = z
                .spawns
                .spawn2_list
                .iter_mut()
                .find(|s| s.npc == Some(target))
        {
            let duration = spawn.death_reset(true, z.spawns.random.as_mut());
            if let Some(seconds) = duration {
                self.update_respawn_time(n.spawn2_id, seconds).await;
            }
        }

        let merchant = matches!(n.class_, 41 | 61) || n.npc_type.merchanttype != 0;
        if let Some(winner) = credited.filter(|&id| self.entity.clients.contains_key(&id)) {
            if !merchant && n.class_ != 62 {
                self.award_kill_exp(winner, &n).await;
            }
            if !merchant || self.rules.b("Merchant:AllowCorpse") {
                let mut spawn = n.create_spawn_packet(&self.rules);
                spawn.spawn.NPC = 2;
                spawn.spawn.max_hp = 120;
                spawn.spawn.curHp = 0;
                pod::strn0cpy(&mut spawn.spawn.name, &corpse_name(&n, b'`'));
                let delay = self
                    .rules
                    .i("NPC:EmptyNPCCorpseDecayTime")
                    .saturating_add(1000)
                    .max(1);
                self.entity.corpses.insert(
                    target,
                    NpcCorpse {
                        position: n.position,
                        spawn,
                        decay: Timer::new(delay as u32),
                    },
                );
                self.entity
                    .queue_clients(None, false, OP_MobRename, &rename_packet(&n));
                return;
            }
        }
        self.delete_combat_spawn(target, 1);
    }

    fn delete_combat_spawn(&mut self, id: u16, decay: u8) {
        let packet = DeleteSpawn_Struct {
            spawn_id: u32::from(id),
            Decay: decay,
        };
        self.entity
            .queue_clients(None, false, OP_DeleteSpawn, pod::bytes(&packet));
        self.entity.free_ids.push_back(id);
    }

    pub(crate) fn process_corpses(&mut self) {
        let expired: Vec<_> = self
            .entity
            .corpses
            .iter_mut()
            .filter_map(|(&id, c)| c.decay.check().then_some(id))
            .collect();
        for id in expired {
            self.clear_combat_target(id);
            self.entity.corpses.remove(&id);
            self.delete_combat_spawn(id, 0);
        }
    }

    async fn award_kill_exp(&mut self, id: u16, n: &Npc) {
        let Some(c) = self
            .entity
            .clients
            .get_mut(&id)
            .filter(|c| c.exp_enabled && c.data_loaded)
        else {
            return;
        };
        let Some(zone) = &self.zone else { return };
        let r = &self.rules.formula;
        let m = client_mob(c, &self.combat_data, &self.rules);
        let npc = npc_mob(n, &self.combat_data, &self.rules);
        let consider = Vanilla.level_con(r, m.level, npc.level);
        if consider == con::GRAY {
            return;
        }
        let z = ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            ..ExpZone::default()
        };
        let raw = Vanilla.experience_for_kill(Some(&npc));
        let (xp, aa) = Vanilla.calculate_exp(&m, r, &z, raw, consider as u8, false);
        if xp == u64::from(c.pp.exp) && aa == 0 {
            return;
        }
        let max_level = self.rules.i("Character:MaxLevel").clamp(1, 126) as u8;
        let cap = Vanilla
            .exp_for_level(&m, r, u16::from(max_level) + 1)
            .saturating_sub(1);
        c.pp.exp = xp.min(u64::from(cap.max(c.pp.exp))) as u32;
        c.pp.expAA =
            c.pp.expAA
                .saturating_add(aa.min(u64::from(u32::MAX)) as u32);
        let previous = c.level;
        while c.level < max_level
            && c.pp.exp >= Vanilla.exp_for_level(&m, r, u16::from(c.level) + 1)
        {
            c.level += 1;
        }
        if c.level != previous {
            c.pp.level = u32::from(c.level);
            c.pp.level2 = c.level;
        }
        send_exp_bar(c, &m, r);
        self.client_save_character_data(id).await;
    }

    async fn client_melee_death(&mut self, target: u16, source: u16, hit: &DamageHitInfo) {
        let Some(c) = self
            .entity
            .clients
            .get_mut(&target)
            .filter(|c| !c.combat.dead)
        else {
            return;
        };
        c.combat.dead = true;
        c.combat.death_timer = Some(Timer::new(5000));
        c.combat.auto_attack = false;
        c.combat.target = None;
        c.moving = false;
        c.send_logout_packets();
        let [x, y, z, _] = c.position;
        let mut become_packet = u32::from(target).to_le_bytes().to_vec();
        become_packet.extend([y, x, z].into_iter().flat_map(f32::to_le_bytes));
        c.queue(OP_BecomeCorpse, become_packet);
        let bind = c.pp.binds[0];
        let m = client_mob(c, &self.combat_data, &self.rules);
        let max_hp = Vanilla
            .calc_max_hp(&m, &self.rules.formula, &self.combat_data.base)
            .max;
        c.pp.cur_hp = max_hp.clamp(1, i64::from(u32::MAX)) as u32;
        if bind.zone_id != 0 && self.store.zone_name(bind.zone_id).is_some() {
            let same_zone = self
                .zone
                .as_ref()
                .is_some_and(|z| z.zone_id == bind.zone_id);
            let mut packet = (if same_zone { 0 } else { bind.zone_id as u16 })
                .to_le_bytes()
                .to_vec();
            packet.extend(0u16.to_le_bytes());
            packet.extend(
                [bind.x, bind.y, bind.z, bind.heading]
                    .into_iter()
                    .flat_map(f32::to_le_bytes),
            );
            packet.extend(
                self.store
                    .zone_long_name(bind.zone_id)
                    .unwrap_or_default()
                    .as_bytes(),
            );
            packet.push(0);
            c.pp.zone_id = bind.zone_id as _;
            c.pp.zoneInstance = bind.instance_id as _;
            c.position = [bind.x, bind.y, bind.z, bind.heading];
            c.zone_mode = ZoneMode::ZoneToBindPoint;
            c.zonesummon_ignorerestrictions = 1;
            c.zone_summon_location = c.position;
            c.zonesummon_id = bind.zone_id as u16;
            self.entity.queue_clients(
                None,
                false,
                OP_Death,
                &death_packet(target, source, bind.zone_id, hit),
            );
            self.entity
                .clients
                .get_mut(&target)
                .unwrap()
                .queue(OP_ZonePlayerToBind, packet);
        } else {
            self.entity.queue_clients(
                None,
                false,
                OP_Death,
                &death_packet(target, source, bind.zone_id, hit),
            );
        }
        self.clear_combat_target(target);
        self.client_save(target, 0).await;
    }
}

fn send_exp_bar(c: &mut crate::client::Client, m: &eq_formulas::mob::Mob, r: &eq_formulas::Rules) {
    let floor = Vanilla.exp_for_level(m, r, u16::from(c.level));
    let next = Vanilla.exp_for_level(m, r, u16::from(c.level) + 1);
    if next > floor && next != u32::MAX {
        let exp =
            (330.0 * ((c.pp.exp as f32 - floor as f32) / (next as f32 - floor as f32))) as u32;
        c.queue(
            OP_ExpUpdate,
            pod::to_vec(&ExpUpdate_Struct { exp, aaxp: 0 }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_melee_death_fields_match_upstream() {
        let hit = DamageHitInfo {
            skill: eq_formulas::mob::skill::ONE_HAND_PIERCING,
            damage_done: 17,
            ..Default::default()
        };
        let packet = death_packet(32, 55, 2, &hit);
        let (fields, remainder) = packet.as_chunks::<4>();
        assert!(remainder.is_empty());
        let fields: Vec<_> = fields.iter().copied().map(u32::from_le_bytes).collect();
        assert_eq!(fields, [32, 55, 32, 2, u32::MAX, 36, 17, 0]);
    }

    #[tokio::test]
    async fn client_death_stops_combat_and_sends_bind_transfer() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.pp.cur_hp = 5;
        c.pp.binds[0].zone_id = 2;
        c.pp.binds[0].x = 10.0;
        c.combat.auto_attack = true;
        c.combat.target = Some(2);
        let client = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        npc.id = 2;
        npc.combat.hate.add(client, 10, 0);
        npc.combat.target = Some(client);
        s.npcs.npcs.insert(2, npc);

        let hit = DamageHitInfo {
            damage_done: 5,
            ..Default::default()
        };
        s.apply_melee_damage(2, client, &hit).await;
        let c = &s.entity.clients[&client];
        assert!(c.combat.dead && !c.combat.auto_attack);
        assert_eq!(c.combat.target, None);
        assert_eq!(c.position[0], 10.0);
        assert_eq!(s.npcs.npcs[&2].combat.hate.target(), None);
        let ops: Vec<_> = c.outbox.iter().map(|&(op, _)| op).collect();
        assert!(ops.ends_with(&[OP_BecomeCorpse, OP_Death, OP_ZonePlayerToBind]));
    }
}
