//! A client an NPC charmed (SE_Charm on a client, `Mob::SpellEffect` / `BuffFadeBySlot`): it loses control to
//! the zone (`Client::AI_Start`, the same stand-in mob as a fear run) and becomes its owner's pet until the
//! charm fades.

use crate::Server;

const APPEARANCE_PET: u16 = 25;
const APPEARANCE_ANIMATION: u16 = 14;
const ANIM_STANDING: u32 = 100;
/// SE_Fear
const SE_FEAR: i32 = 23;

impl Server {
    /// SE_Charm landing on the client `target` from the NPC `owner`: its spell is interrupted, its detrimental
    /// buffs on others fade, nobody hates it, and the zone takes it over (`Client::AI_Start`).
    pub(crate) fn client_charm_start(&mut self, target: u16, owner: u16) {
        self.interrupt_active_spell(target);
        self.remove_debuffs_by(target);
        self.remove_from_hate_lists(target);
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.combat.hate = Default::default();
            c.combat.target = None;
            c.combat.auto_attack = false;
            c.charmed_by = Some(owner);
        }
        // spell_effects.cpp:801, 833: SetAppearance(eaStanding) before AI_Start
        self.quest_set_appearance(target, u32::from(crate::npc::EA_STANDING), true);
        self.client_ai_start(target);
        if let Some(n) = self
            .entity
            .clients
            .get_mut(&target)
            .and_then(|c| c.fear_run.as_mut())
        {
            n.ai.currently_fleeing = false;
        }
    }

    /// `BuffFadeBySlot`'s SE_Charm for a charmed client: no owner any more, whoever hated it hates the former
    /// owner, it stands and has control again (unless a fear holds it). False when `id` is not a charmed client.
    pub(crate) fn client_charm_faded(&mut self, id: u16) -> bool {
        let Some(owner) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.charmed_by.take())
        else {
            return false;
        };
        self.send_appearance(id, APPEARANCE_PET, 0, true);
        // ReplaceWithTarget(this, owner), WipeHateList
        self.replace_with_target(id, owner);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.combat.hate = Default::default();
            c.combat.target = None;
        }
        self.send_appearance(id, APPEARANCE_ANIMATION, ANIM_STANDING, true);
        self.interrupt_active_spell(id);
        let feared = self.entity.mob_ref(id).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| s.formula.effect_id.contains(&SE_FEAR))
            })
        });
        if feared {
            if let Some(n) = self
                .entity
                .clients
                .get_mut(&id)
                .and_then(|c| c.fear_run.as_mut())
            {
                n.ai.currently_fleeing = true;
            }
        } else {
            self.client_ai_stop(id);
        }
        true
    }
}

/// The skill of `Client::DoClassAttacks` for a class: kick, frenzy, bash, the monk's best special, backstab.
fn class_attack_skill(class: u8, level: u8) -> Option<usize> {
    use crate::special_attacks::sk::*;
    Some(match class {
        1 | 4 | 15 => KICK,
        16 => FRENZY,
        3 | 5 => BASH,
        7 => match level {
            30.. => FLYING_KICK,
            25.. => DRAGON_PUNCH,
            20.. => EAGLE_STRIKE,
            10.. => TIGER_CLAW,
            5.. => ROUND_KICK,
            _ => KICK,
        },
        9 => BACKSTAB,
        _ => return None,
    })
}

/// What the AI pass decided for a charmed client's stand-in mob.
enum Move {
    Stay,
    Stop,
    To([f32; 3], crate::movement::Mode),
    Teleport([f32; 4]),
}

impl Server {
    /// `AI_Start(CLIENT_LD_TIMEOUT)` of a link dead client: the zone runs it, and it fights back whoever hits
    /// it (Client::AI_Process with no owner) until the link dead timer takes it out
    pub(crate) fn client_linkdead_ai_start(&mut self, id: u16) {
        self.client_ai_start(id);
        if let Some(c) = self.entity.clients.get_mut(&id)
            && c.fear_run.is_some()
        {
            c.ld_ai = true;
        }
    }

    /// `Client::AI_Process` of the charmed clients (the charm part; the fear run is `client_fear_process`): a
    /// charmed client takes on its owner's target, fights what it hates most (the closest while rooted) with its
    /// own melee (`client_melee_tick`, only in combat range and facing it), runs to it, casts (`AI_SpellCast`),
    /// and with nothing to fight follows its owner. Its owner gone, the charm fades.
    pub(crate) async fn client_charm_process(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| {
                (c.charmed_by.is_some() || c.ld_ai) && c.fear_run.is_some() && !c.combat.dead
            })
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            let Some(c) = self.entity.clients.get_mut(&id) else {
                continue;
            };
            let think = c
                .fear_run
                .as_mut()
                .is_some_and(|n| n.ai_think_timer.check());
            if !think || c.casting.is_casting() {
                continue;
            }
            let mv = Box::pin(self.client_charm_think(id)).await;
            self.client_charm_move(id, mv);
        }
    }

    async fn client_charm_think(&mut self, id: u16) -> Move {
        let Some(c) = self.entity.clients.get(&id) else {
            return Move::Stay;
        };
        let rooted = c.buffs.rooted;
        // a link dead client has no owner: it fights what hates it and otherwise stands
        if c.charmed_by.is_none() && c.ld_ai {
            if c.combat.hate.is_empty() {
                let c = self.entity.clients.get_mut(&id).unwrap();
                c.combat.auto_attack = false;
                c.combat.target = None;
                return Move::Stay;
            }
            return Box::pin(self.client_ai_fight(id, rooted)).await;
        }
        let owner = c.charmed_by.unwrap_or(0);
        let Some(o) = self
            .entity
            .npcs
            .get(&owner)
            .filter(|n| !n.p_depop && n.current_hp > 0)
        else {
            // no owner: the charm ends (a feared client keeps running)
            if !c.buffs.feared {
                self.buff_fade_by_effect(id, crate::pet_kinds::SE_CHARM, None);
            }
            return Move::Stay;
        };
        let (owner_engaged, owner_target, owner_pos) =
            (!o.combat.hate.is_empty(), o.combat.target, o.position);
        let c = self.entity.clients.get_mut(&id).unwrap();
        if c.combat.hate.is_empty()
            && owner_engaged
            && let Some(t) = owner_target.filter(|&t| t != id)
        {
            c.combat.hate.add(t, 1, 0);
        }
        if c.combat.hate.is_empty() {
            c.combat.auto_attack = false;
            c.combat.target = None;
            // IsPet: follow the owner
            let p = c.position;
            let d2: f32 = (0..3).map(|k| (owner_pos[k] - p[k]).powi(2)).sum();
            return if d2 >= 202_500.0 {
                Move::Teleport(owner_pos)
            } else if d2 >= 400.0 {
                let mode = if d2 >= 1225.0 {
                    crate::movement::Mode::Running
                } else {
                    crate::movement::Mode::Walking
                };
                Move::To([owner_pos[0], owner_pos[1], owner_pos[2]], mode)
            } else {
                Move::Stop
            };
        }
        Box::pin(self.client_ai_fight(id, rooted)).await
    }

    /// `Client::AI_Process` engaged: fight what it hates most (the closest while rooted) with its own melee,
    /// facing it in range, running to it otherwise, casting (`AI_SpellCast`)
    async fn client_ai_fight(&mut self, id: u16, rooted: bool) -> Move {
        let Some(c) = self.entity.clients.get(&id) else {
            return Move::Stay;
        };
        // the most hated, or while rooted the closest on the list
        let target = if rooted {
            let p = c.position;
            let ids: Vec<u16> = c.combat.hate.ids().collect();
            ids.into_iter()
                .filter_map(|t| {
                    self.mob_pos(t)
                        .map(|q| (t, (0..3).map(|k| (q[k] - p[k]).powi(2)).sum::<f32>()))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(t, _)| t)
        } else {
            c.combat.hate.target()
        };
        let Some(target) = target else {
            return Move::Stay;
        };
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            // gone or a corpse: off the list
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.combat.hate.remove(target);
            }
            return Move::Stay;
        };
        let divine_aura = self.entity.mob_ref(id).is_some_and(|m| m.buffs.divine_aura);
        let in_range = self.melee_range(a, b, self.melee_los(a, b));
        let to = [b.pos[0], b.pos[1], b.pos[2]];
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return Move::Stay;
        };
        c.combat.target = Some(target);
        if divine_aura {
            c.combat.auto_attack = false;
            return Move::Stay;
        }
        // in range it swings (the attack timers of its own melee tick) facing the target
        c.combat.auto_attack = in_range;
        let mv = if in_range {
            c.position[3] = eq_map::position::calculate_heading_angle_between_positions(
                a.pos[0], a.pos[1], to[0], to[1],
            );
            // Client::DoClassAttacks every 3 s (charm_class_attacks_timer), once its ability timer is up
            if c.charm_class_attacks.check()
                && !c.combat.ability.active()
                && let Some(skill) = class_attack_skill(c.class_, c.level)
            {
                Box::pin(self.op_combat_ability(id, u32::from(target), 0, skill)).await;
            }
            Move::Stop
        } else if !rooted {
            Move::To(to, crate::movement::Mode::Running)
        } else {
            Move::Stay
        };
        Box::pin(self.client_charm_spell_cast(id, target)).await;
        mv
    }

    fn client_charm_move(&mut self, id: u16, mv: Move) {
        if let Move::Teleport(to) = mv {
            if let Some((zone, instance)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id)) {
                self.move_pc(id, zone, instance, to);
            }
            return;
        }
        let mut updates = vec![];
        {
            let Some(z) = self.zone.as_mut() else { return };
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            let here = c.position;
            let Some(n) = c.fear_run.as_mut() else {
                return;
            };
            let sp = &mut z.spawns;
            let mut ctx = crate::movement::Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: crate::timer::current_time64(),
                out: &mut updates,
            };
            n.position = here;
            match mv {
                Move::To(p, mode) => {
                    crate::movement::navigate_to(&mut ctx, n, p[0], p[1], p[2], mode)
                }
                Move::Stop => crate::movement::stop_navigation(n),
                _ => {}
            }
        }
        self.deliver_updates(updates);
    }

    /// `Client::AI_SpellCast` (every 3.5 s, `charm_cast_timer`): one of the memorized detrimental spells the
    /// target is in range of, the mana suffices for, that is ready and not a charm or a bard song and that stacks
    /// on the target, at random, cast from its gem. A fear lands on the target; a mesmerize is never cast
    /// (upstream looks for a mez target and then casts nothing).
    pub(crate) async fn client_charm_spell_cast(&mut self, id: u16, target: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if !c.charm_cast.check() {
            return;
        }
        let (p, level, mana, mem) = (c.position, c.level, c.mana, c.pp.mem_spells);
        let Some(q) = self.mob_pos(target) else {
            return;
        };
        let gems: Vec<u32> = mem.iter().take(9).copied().collect();
        let mut slots = vec![];
        let dist2 = (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2);
        let mut valid = vec![];
        for (slot, g) in gems.into_iter().enumerate() {
            let Some(s) = u16::try_from(g)
                .ok()
                .and_then(|g| self.spells.get(g).cloned())
            else {
                continue;
            };
            let ready = self.entity.clients.get(&id).is_some_and(|c| {
                c.casting
                    .recast
                    .get(&s.id)
                    .is_none_or(|t| t.remaining() == 0)
            });
            if s.is_beneficial()
                || dist2 > s.range * s.range
                || mana < i64::from(s.formula.mana)
                || Self::is_charm_spell(&s)
                || !ready
                || crate::bard::is_bard_song(&s)
                || !self.can_buff_stack(target, &s, level, true)
            {
                continue;
            }
            valid.push(s);
            slots.push(slot as u32);
        }
        if valid.is_empty() {
            return;
        }
        let pick = if valid.len() == 1 {
            0
        } else {
            self.zone.as_mut().map_or(0, |z| {
                z.spawns.random.int(0, valid.len() as i32 - 1) as usize
            })
        };
        let (s, slot) = (valid.swap_remove(pick), slots.swap_remove(pick));
        let has = |e: i32| s.formula.effect_id.contains(&e);
        // SE_Mez 31; SE_Fear 23: a mez is never cast, a fear only on the target when there is nobody to mez
        // (EntityList::GetTargetForMez)
        if has(31) || (has(23) && self.target_for_mez(id).is_some()) {
            return;
        }
        if let Some(n) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.fear_run.as_mut())
        {
            crate::movement::stop_navigation(n);
        }
        // CastSpell(spell, target, the gem): mana, the gem's recast and the cast bar as the client's own
        let p = eq_rof2::structs::emu::CastSpell_Struct {
            slot,
            spell_id: u32::from(s.id),
            inventoryslot: 0xFFFF_FFFF,
            target_id: u32::from(target),
            cs_unknown1: 0,
            cs_unknown2: 0,
            y_pos: 0.0,
            x_pos: 0.0,
            z_pos: 0.0,
        };
        Box::pin(self.cast_spell_request(id, eq_rof2::pod::bytes(&p))).await;
    }
}

#[cfg(test)]
mod tests {
    use crate::special_attacks::sk;

    /// Client::DoClassAttacks: the class's skill (the monk's by level); casters have none.
    #[test]
    fn the_class_attack_follows_the_class() {
        let s = super::class_attack_skill;
        assert_eq!(s(1, 50), Some(sk::KICK));
        assert_eq!(s(16, 50), Some(sk::FRENZY));
        assert_eq!(s(5, 50), Some(sk::BASH));
        assert_eq!(s(7, 30), Some(sk::FLYING_KICK));
        assert_eq!(s(7, 12), Some(sk::TIGER_CLAW));
        assert_eq!(s(7, 1), Some(sk::KICK));
        assert_eq!(s(9, 50), Some(sk::BACKSTAB));
        assert_eq!(s(12, 50), None);
    }

    /// AI_Start stands a charmed client, a script's appearance change freezes it, and the release from charm or fear
    /// sends what it has then (mob_ai.cpp:540).
    #[test]
    fn a_release_sends_the_appearance_the_client_has() {
        use crate::npc::{EA_CROUCHING, EA_SITTING, EA_STANDING};
        for charm in [true, false] {
            let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
            let sent = |s: &mut crate::Server| -> Vec<(u16, u32)> {
                let c = s.cl(client).unwrap();
                let v = c
                    .outbox
                    .iter()
                    .filter(|(o, _)| *o == eq_rof2::ops::OP_SpawnAppearance)
                    .map(|(_, b)| {
                        let sa: crate::structs::emu::SpawnAppearance_Struct =
                            crate::pod::read(b).unwrap();
                        (sa.r#type, sa.parameter)
                    })
                    .collect();
                c.outbox.clear();
                v
            };
            s.cl(client).unwrap().combat.client_action(EA_CROUCHING);
            if charm {
                s.client_charm_start(client, npc);
                assert_eq!(s.cl(client).unwrap().combat.appearance, EA_STANDING);
            } else {
                s.client_ai_start(client);
            }
            s.quest_set_appearance(client, u32::from(EA_SITTING), true);
            let got = sent(&mut s);
            assert!(got.contains(&(14, 102)), "frozen {charm} {got:?}");
            s.quest_set_appearance(client, u32::from(EA_CROUCHING), true);
            sent(&mut s);
            if charm {
                s.client_charm_faded(client);
            } else {
                s.client_ai_stop(client);
            }
            assert!(sent(&mut s).contains(&(14, 111)), "charm {charm}");
        }
    }

    /// `AI_Start(CLIENT_LD_TIMEOUT)`: a link dead client hates who hits it and turns on it with its melee;
    /// nobody hitting it, it stands.
    #[tokio::test]
    async fn a_link_dead_client_fights_back() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [3.0, 0.0, 0.0, 0.0];
        s.client_linkdead_ai_start(client);
        assert!(s.entity.clients[&client].ld_ai);
        crate::timer::set_for_test(100_000);
        s.client_charm_process().await;
        assert!(
            !s.entity.clients[&client].combat.auto_attack,
            "nothing to fight"
        );
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 5,
            ..Default::default()
        };
        s.apply_melee_damage(npc, client, &hit).await;
        assert!(s.entity.clients[&client].combat.hate.contains(npc));
        crate::timer::set_for_test(200_000);
        s.client_charm_process().await;
        let c = &s.entity.clients[&client];
        assert_eq!(c.combat.target, Some(npc));
        assert!(c.combat.auto_attack, "in reach it swings");
    }
}
