//! The server-driven run of a feared client: `Client::AI_Start` / `AI_Stop` / `AI_Process`'s fear branch
//! (`Combat:EnableFearPathing`). The client is frozen (`Animation` 102) and shows *LD*; the zone moves it from
//! fear point to fear point with the same movement engine an NPC uses, run on a stand-in `Npc`
//! (`Client::fear_run`) whose position follows the client's. Input that would act for the client is ignored
//! while it runs (`IsAIControlled`: position updates, casting, item clicks, auto attack, chat, animations).
//! `Character:ProcessFearedProximity` keeps the proximity events of a running client. The charm side of
//! `AI_Process` is `client_charm.rs`. Not ported: restoring the target on release.

use std::sync::Arc;

use crate::Server;
use crate::movement::{self, Ctx};
use crate::npc::Npc;
use crate::npc_types::NpcType;

const PLAYER_REGAIN: u32 = 1394;
pub(crate) const NOT_IN_CONTROL: u32 = 12368;
const APPEARANCE_ANIMATION: u16 = 14;
const APPEARANCE_LINKDEAD: u16 = 18;
const ANIM_FREEZE: u32 = 102;
const RED: u32 = 13;

const SE_LEVITATE: i32 = 57;

impl Server {
    /// `Mob::IsAIControlled` of a client.
    pub(crate) fn client_ai_controlled(&self, id: u16) -> bool {
        self.entity
            .clients
            .get(&id)
            .is_some_and(|c| c.fear_run.is_some())
    }

    /// The stand-in mob of the movement engine, taken from the client's speeds and place.
    fn fear_stand_in(&self, id: u16) -> Option<Box<Npc>> {
        let c = self.entity.clients.get(&id)?;
        let mut n = Npc::new(Arc::new(NpcType::default()), 0, c.position, None);
        n.id = id;
        n.client_stand_in = true;
        n.ai.currently_fleeing = true;
        n.ai.fear_target = [c.position[0], c.position[1], c.position[2]];
        Some(Box::new(n))
    }

    /// The per-pass copy of what the movement engine reads from the client.
    fn sync_stand_in(c: &crate::client::Client, n: &mut Npc) {
        n.position = c.position;
        n.size = c.size;
        n.runspeed = if c.gmspeed { 3.125 } else { c.runspeed };
        n.walkspeed = c.walkspeed;
        n.base_runspeed = (n.runspeed * 40.0) as i32;
        if c.runspeed == 0.7 && !c.gmspeed {
            n.base_runspeed = 28;
            n.base_walkspeed = 12;
        } else {
            n.base_walkspeed = n.base_runspeed * 100 / 265;
        }
        let (hp, max) = if c.max_hp > 0 {
            (c.current_hp, c.max_hp)
        } else {
            (100, 100)
        };
        (n.current_hp, n.max_hp) = (hp, max);
        n.buffs.rooted = c.buffs.rooted;
        // Mob::Mob of a client: run speed 0.7, so not rooted for good
        n.perma_rooted = c.perma_rooted;
        // a charmed client's stand-in only walks where the charm AI sends it (client_charm.rs)
        n.buffs.feared = c.charmed_by.is_none() || c.buffs.feared;
        n.buffs.speed = c.buffs.speed;
    }

    /// `Client::AI_Start` (from SE_Fear with `Combat:EnableFearPathing`): the client is frozen and the zone
    /// takes over its movement.
    pub(crate) fn client_ai_start(&mut self, id: u16) {
        if self.client_ai_controlled(id) {
            return;
        }
        let Some(n) = self.fear_stand_in(id) else {
            return;
        };
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.fear_run = Some(n);
            c.combat.feigned = false;
        }
        self.send_appearance(id, APPEARANCE_ANIMATION, ANIM_FREEZE, true);
        self.send_appearance(id, APPEARANCE_LINKDEAD, 1, true);
        // mob_ai.cpp:477
        self.refresh_client_attack_timers(id);
    }

    /// (Mob::AI_Stop: dropping `fear_run` drops the AI timers of the stand-in)
    /// `Client::AI_Stop`: the client has control again.
    pub(crate) fn client_ai_stop(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.fear_run.take().is_none() {
            return;
        }
        c.message_string(RED, PLAYER_REGAIN);
        let anim = crate::npc::appearance_value(c.combat.appearance);
        // Charm_Struct { owner_id 0, pet_id, command 0 } to everyone
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend(u32::from(id).to_le_bytes());
        b.extend(0u32.to_le_bytes());
        self.entity
            .queue_clients(None, false, eq_rof2::ops::OP_Charm, &b);
        // mob_ai.cpp:540
        self.send_appearance(id, APPEARANCE_ANIMATION, anim, true);
        self.send_appearance(id, APPEARANCE_LINKDEAD, 0, true);
    }

    /// `Client::AI_Process` (the fear branch) and the movement manager's pass for the stand-ins.
    pub(crate) fn client_fear_process(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| c.fear_run.is_some())
            .map(|(&id, _)| id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let proximity = self.rules.b("Character:ProcessFearedProximity");
        let fearing = ids.clone();
        let area = self.fear_area();
        let mut updates = vec![];
        {
            let Some(z) = self.zone.as_mut() else { return };
            let sp = &mut z.spawns;
            let mut ctx = Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: crate::timer::current_time64(),
                out: &mut updates,
            };
            for id in ids {
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    continue;
                };
                let Some(mut n) = c.fear_run.take() else {
                    continue;
                };
                Self::sync_stand_in(c, &mut n);
                n.ai.levitating = c.flymode != 0
                    || c.buffs.slots.iter().flatten().any(|b| {
                        self.spells
                            .get(b.row.spell_id)
                            .is_some_and(|s| s.formula.effect_id.contains(&SE_LEVITATE))
                    });
                // a casting client waits: the think timer is only checked when it is not
                // (a link dead client fights in client_charm_process; it runs only when feared)
                if c.charmed_by.is_none()
                    && (!c.ld_ai || c.buffs.feared)
                    && !c.casting.is_casting()
                    && !c.combat.dead
                    && n.ai_think_timer.check()
                {
                    crate::ai::engaged_step(&mut ctx, &mut n, sp.random.as_mut(), None, area);
                }
                movement::process(&mut ctx, &mut n);
                c.moving = n.moving;
                c.position = n.position;
                c.fear_run = Some(n);
            }
        }
        self.deliver_updates(updates);
        // ProcessFearedProximity: the proximity timer of the feared client keeps running
        if proximity {
            for id in fearing {
                if let Some(p) = self.entity.clients.get(&id).map(|c| c.position) {
                    self.quest_proximity_update(id, [p[0], p[1], p[2]]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// fearpath.cpp:362: a client that levitates or does not walk is marked for the straight run.
    #[test]
    fn a_flying_clients_stand_in_levitates() {
        let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
        s.client_ai_start(id);
        for flymode in [1, 0] {
            s.entity.clients.get_mut(&id).unwrap().flymode = flymode;
            s.client_fear_process();
            let n = s.entity.clients[&id].fear_run.as_ref().unwrap();
            assert_eq!(n.ai.levitating, flymode != 0);
        }
    }

    /// A charmed client's stand-in runs at a client's speed: the buffs take their percent (mob.cpp:855).
    #[test]
    fn a_stand_in_has_a_clients_run_speed_under_buffs() {
        let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&id).unwrap().runspeed = 0.7;
        let mut n = s.fear_stand_in(id).unwrap();
        for (buff, want) in [(-55, 13), (-75, 7), (55, 43)] {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.buffs.speed = buff;
            c.charmed_by = Some(1);
            Server::sync_stand_in(c, &mut n);
            assert_eq!(n.runspeed_int(), want, "{buff}");
        }
    }
}
