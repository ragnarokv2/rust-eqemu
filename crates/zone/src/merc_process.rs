//! `Merc::Process` and `Merc::AI_Process` (zone/merc.cpp:851, 947), with `CheckHateList`, `CheckConfidence`,
//! `FindTarget`, `MercMeditate`, `Sit`/`Stand` and `EntityList::GetHatedCount`. Run once per pass over the zone's
//! mercs before the NPC loop (which leaves a merc alone: `Merc::Process` never calls `NPC::Process`).
//!
//! `Merc::FindTarget` is the top of the hate list; `Merc::AI_Stop` and `Merc::~Merc` only end the AI timers, which
//! the Rust NPC drops with it. The swings and `DoClassAttacks` are merc_combat.rs's; the regeneration of the 6 second tic, the hit point
//! update and `DoEnduranceUpkeep` are merc_calc.rs's. shortcut: `SetRunAnimSpeed` is not modeled.

use crate::Server;
use crate::merc_ai::{CASTERDPS, HEALER};
use crate::movement::{self, Ctx, Mode};
use crate::npc::{EA_DEAD, EA_STANDING, Npc};
use crate::quest_merc::max_melee_range;

/// `Class::Warrior`, `Paladin`, `ShadowKnight`, `Rogue`
const WARRIOR: u8 = 1;
const PALADIN: u8 = 3;
const SHADOWKNIGHT: u8 = 5;
const ROGUE: u8 = 9;
/// `PlayerState::Aggressive`
const PLAYER_STATE_AGGRESSIVE: u32 = 4;
/// `EQ::skills::SkillHide`, `HideReuseTime`
const SKILL_HIDE: usize = crate::special_attacks::sk::HIDE;
const HIDE_REUSE_TIME: i32 = 8;

/// `Mob::GetArchetype() == Archetype::Caster`: cleric, druid, shaman, necromancer, wizard, magician, enchanter
fn is_caster_archetype(class: u8) -> bool {
    matches!(class, 2 | 6 | 10 | 11 | 12 | 13 | 14)
}

/// `Merc::IsMercCaster`
fn is_merc_caster(class: u8) -> bool {
    class == HEALER || class == CASTERDPS
}

fn dist2(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn dist2_no_z(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..2).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// `Merc::IsMercCasterCombatRange`: half the squared spell range, in x and y.
pub fn caster_combat_range(me: [f32; 4], target: [f32; 4]) -> bool {
    let range = crate::merc_ai::MERC_AI_SPELL_RANGE * crate::merc_ai::MERC_AI_SPELL_RANGE * 0.5;
    dist2_no_z(me, target) <= range
}

impl Server {
    /// What a pass over the zone's mercs does: each merc's `Process`.
    pub(crate) async fn merc_process_all(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.merc.is_some() && !n.asleep)
            .map(|(&i, _)| i)
            .collect();
        for id in ids {
            self.merc_process(id).await;
        }
    }

    /// `Merc::Process` (zone/merc.cpp:851) up to and including the AI.
    async fn merc_process(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        // GetDepop(): the merc forgets its owner
        if n.p_depop {
            m.owner = 0;
            m.owner_character_id = 0;
            return;
        }
        if m.suspended {
            return;
        }
        let owner = m.owner;
        if m.ai.confidence.check() {
            m.ai.check_confidence = true;
        }
        let (stunned, mezzed) = (n.combat.stun.active(), n.buffs.mezzed);
        let follow_id = n.follow_id;
        // `HasGroup() && GetMercenaryOwner() && GetFollowID() == 0`
        if follow_id == 0
            && self.entity.clients.contains_key(&owner)
            && !self.merc_group_ids(id).is_empty()
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.follow_id = owner;
        }
        // tic_timer: the rest state and the regeneration
        if self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.regen_tic.check())
        {
            self.merc_tic(id);
        }
        self.merc_timers(id);
        if stunned || mezzed {
            return;
        }
        Box::pin(self.merc_ai_process(id)).await;
    }

    /// `Mob::SentPositionPacket(0, 0, 0, 0, 0)`: where the merc stands, to every client (it never moves them by it).
    pub(crate) fn merc_sent_position_packet(&mut self, id: u16) {
        use crate::client::{float_to_eq10, float_to_eq12, float_to_eq19};
        let Some(p) = self.entity.npcs.get(&id).map(|n| n.position) else {
            return;
        };
        let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct = crate::pod::zeroed();
        u.spawn_id = id;
        u.set_x_pos(float_to_eq19(p[0]));
        u.set_y_pos(float_to_eq19(p[1]));
        u.set_z_pos(float_to_eq19(p[2]));
        u.set_heading(float_to_eq12(p[3]));
        u.set_delta_heading(float_to_eq10(0.0));
        self.entity.queue_clients(
            None,
            false,
            eq_rof2::ops::OP_ClientUpdate,
            crate::pod::bytes(&u),
        );
    }

    /// Runs `f` with the movement context of the zone and the merc; the position updates it queues go out.
    fn merc_move<R>(
        &mut self,
        id: u16,
        f: impl FnOnce(&mut Ctx, &mut Npc, &mut dyn crate::random::ZoneRandom) -> R,
    ) -> Option<R> {
        let z = self.zone.as_mut()?;
        let sp = &mut z.spawns;
        let n = self.entity.npcs.get_mut(&id)?;
        let mut updates = vec![];
        let r = {
            let mut ctx = Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: crate::timer::current_time64(),
                out: &mut updates,
            };
            f(&mut ctx, n, sp.random.as_mut())
        };
        self.deliver_updates(updates);
        Some(r)
    }

    /// `Merc::AI_Process` (zone/merc.cpp:947)
    async fn merc_ai_process(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        // IsCasting()
        if n.mob.casting.is_casting() {
            return;
        }
        // a merc won't start its AI if not grouped
        if self.merc_group_ids(id).is_empty() {
            return;
        }
        let owner = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.merc.as_deref())
            .map_or(0, |m| m.owner);
        // GetOwner(): the owner id is cleared when nothing is there
        let owner_here = self.entity.mob_ref(owner).is_some();
        if !owner_here && let Some(m) = self.merc_state_mut(id) {
            m.owner = 0;
        }
        if self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == EA_DEAD)
        {
            if !owner_here {
                self.merc_depop(id).await;
            }
            return;
        }
        // the merc needs an owner
        if !owner_here {
            return;
        }
        let check_target = self
            .merc_state_mut(id)
            .is_some_and(|m| m.ai.check_target.check());
        if check_target {
            self.merc_check_hate_list(id);
        }
        let engaged = self.entity.npcs.get(&id).is_some_and(|n| n.is_engaged());
        if engaged {
            self.merc_ai_engaged(id).await;
        } else {
            self.merc_ai_idle(id).await;
        }
    }

    fn merc_state_mut(&mut self, id: u16) -> Option<&mut crate::merc::MercState> {
        self.entity.npcs.get_mut(&id)?.merc.as_deref_mut()
    }

    /// `Mob::SetTarget` of a merc (`Merc::SetTarget` is `NPC::SetTarget`)
    fn merc_set_target(&mut self, id: u16, t: Option<u16>) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.target = t;
        }
    }

    /// `SendAddPlayerState` / `SendRemovePlayerState` of the Aggressive state
    fn merc_player_state(&mut self, id: u16, add: bool) {
        let Some(m) = self.merc_state_mut(id) else {
            return;
        };
        let has = m.ai.player_state & PLAYER_STATE_AGGRESSIVE != 0;
        if has == add {
            return;
        }
        if add {
            m.ai.player_state |= PLAYER_STATE_AGGRESSIVE;
        } else {
            m.ai.player_state &= !PLAYER_STATE_AGGRESSIVE;
        }
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&u32::from(id).to_le_bytes());
        b[4..].copy_from_slice(&PLAYER_STATE_AGGRESSIVE.to_le_bytes());
        let op = if add {
            eq_rof2::ops::OP_PlayerStateAdd
        } else {
            eq_rof2::ops::OP_PlayerStateRemove
        };
        self.entity.queue_clients(None, false, op, &b);
    }

    /// `Merc::CheckHateList` (zone/merc.cpp:2070): the merc takes up the fights of its group.
    pub(crate) fn merc_check_hate_list(&mut self, id: u16) {
        if let Some(m) = self.merc_state_mut(id) {
            m.ai.check_target.disable();
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if n.is_engaged() || n.follow_id == 0 {
            return;
        }
        let group = self.merc_group_ids(id);
        if group.is_empty() {
            return;
        }
        let me = n.position;
        let owner = n.merc.as_deref().map_or(0, |m| m.owner);
        let (aggro, puller_aggro) = (
            self.rules.i("Mercs:AggroRadius") as f32,
            self.rules.i("Mercs:AggroRadiusPuller") as f32,
        );
        let is_puller = |s: &Self, m: u16| {
            s.mob_latin1_name(m).is_some_and(|nm| {
                s.mob_latin1_name(id)
                    .and_then(|me| s.groups.get_group_by_client_name(&me))
                    .is_some_and(|g| g.roles.has_role(&nm, crate::group_roles::Role::Puller))
            })
        };
        let radius_of = |s: &Self, m: u16| {
            if is_puller(s, m) { puller_aggro } else { aggro }
        };
        // the owner's target, when it is an NPC the owner hates it or attacks
        let owner_target = self.entity.clients.get(&owner).and_then(|c| {
            c.combat
                .target
                .filter(|t| self.entity.npcs.contains_key(t))
                .map(|t| (t, c.combat.auto_attack))
        });
        let wanted = owner_target.filter(|&(t, auto)| {
            (self
                .entity
                .npcs
                .get(&t)
                .is_some_and(|tn| tn.combat.hate.hate_of(owner) != 0)
                || auto)
                && self.is_attack_allowed(id, t)
        });
        let mut add: Vec<u16> = vec![];
        if let Some((t, _)) = wanted {
            let r = radius_of(self, owner);
            if let Some(tp) = self.mob_pos(t)
                && dist2_no_z(me, tp) < r * r
            {
                add.push(t);
            }
        } else {
            let radius = aggro * aggro;
            let mut ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
            ids.sort_unstable();
            for nid in ids {
                let Some(npc) = self.entity.npcs.get(&nid) else {
                    continue;
                };
                if dist2_no_z(me, npc.position) > radius {
                    continue;
                }
                for &m in &group {
                    if npc.combat.hate.contains(m)
                        && !n.combat.hate.contains(nid)
                        && !add.contains(&nid)
                    {
                        let r = radius_of(self, m);
                        if dist2_no_z(me, npc.position) < r * r {
                            add.push(nid);
                        }
                    }
                }
            }
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            for t in add {
                n.combat.add_hate(t, 1, 0, false);
            }
        }
    }

    /// `EntityList::GetHatedCount(merc, nullptr, false)` (zone/aggro.cpp:673): the engaged, not feared or mezzed,
    /// not gray NPCs within their aggro range that hate the merc.
    pub(crate) fn merc_hated_count(&self, id: u16) -> i32 {
        let Some(me) = self.entity.npcs.get(&id) else {
            return 0;
        };
        let level = me.level;
        let mut count = 0;
        for (&nid, mob) in &self.entity.npcs {
            if nid == id || !mob.is_engaged() || self.is_feared(nid) || mob.buffs.mezzed {
                continue;
            }
            let con = self
                .rules
                .f()
                .level_con(&self.rules.formula, level, mob.level);
            if con == eq_formulas::exp::con::GRAY {
                continue;
            }
            if !mob.combat.hate.contains(id) {
                continue;
            }
            let range = mob.aggro_range();
            if dist2(mob.position, me.position) > range * range {
                continue;
            }
            count += 1;
        }
        count
    }

    /// `Merc::CheckConfidence` (zone/merc.cpp:3780): false when the merc loses its confidence.
    pub(crate) fn merc_check_confidence(&mut self, id: u16) -> bool {
        let Some(me) = self.entity.npcs.get(&id) else {
            return true;
        };
        let (level, pos) = (me.level, me.position);
        let (proficiency, tier) = me
            .merc
            .as_deref()
            .map_or((0, 0), |m| (m.proficiency_id, m.tier_id));
        let mut rating = 0.0f32;
        for mob in self.entity.npcs.values() {
            if !mob.is_engaged()
                || mob.buffs.feared
                || mob.ai.flee_mode
                || mob.buffs.mezzed
                || mob.combat.stun.is_active()
                || mob.is_rooted()
                || mob
                    .pet
                    .as_ref()
                    .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
                || !mob.combat.hate.contains(id)
            {
                continue;
            }
            let range = mob.aggro_range();
            if dist2(pos, mob.position) > range * range {
                continue;
            }
            let con = self
                .rules
                .f()
                .level_con(&self.rules.formula, level, mob.level);
            rating += crate::merc_ai::con_rating(con);
        }
        let loss = crate::merc_ai::confidence_loss_chance(proficiency, tier, rating);
        !self.merc_roll(loss)
    }

    /// `Merc::IsSitting` (zone/merc.cpp:3914): sitting and not moving
    pub(crate) fn merc_is_sitting(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == 1 && !n.moving)
    }

    /// `Merc::IsStanding` (zone/merc.cpp:3923)
    #[allow(dead_code)] // upstream defines it and never calls it
    pub(crate) fn merc_is_standing(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == EA_STANDING)
    }

    /// `Merc::Sit` (zone/merc.cpp:3899): a moving merc stops (and the clients get its position), then sits.
    pub(crate) fn merc_sit(&mut self, id: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && n.moving
        {
            n.moved = false;
            movement::stop_navigation(n);
            self.merc_sent_position_packet(id);
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.moving = false;
            }
        }
        self.quest_set_appearance(id, 1, true);
    }

    /// `Merc::Stand` (zone/merc.cpp:3910)
    pub(crate) fn merc_stand(&mut self, id: u16) {
        self.quest_set_appearance(id, u32::from(EA_STANDING), true);
    }

    /// `Merc::MercMeditate(isSitting)` (zone/merc.cpp:3869): a caster that is not full of mana sits, anything else
    /// that sits stands.
    fn merc_meditate(&mut self, id: u16, sit: bool) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        // don't try to meditate if engaged or dead
        if n.is_engaged() || n.appearance == EA_DEAD {
            return;
        }
        let sitting = self.merc_is_sitting(id);
        if sit && self.merc_mana_ratio_pub(id) < 99.0 {
            if !sitting {
                self.merc_sit(id);
            }
        } else if sitting {
            self.merc_stand(id);
        }
    }

    /// `GetManaRatio`
    fn merc_mana_ratio_pub(&self, id: u16) -> f32 {
        self.entity.npcs.get(&id).map_or(100.0, |n| {
            if n.mob.max_mana == 0 {
                100.0
            } else {
                n.mob.mana as f32 * 100.0 / n.mob.max_mana as f32
            }
        })
    }

    /// The engaged half of `Merc::AI_Process`.
    async fn merc_ai_engaged(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let class = n.class_;
        let rooted = n.buffs.rooted;
        let pos = n.position;
        if let Some(m) = n.merc.as_deref_mut() {
            m.ai.rest.disable();
        }
        // rooted: the closest on the hate list; else the top (`FindTarget`)
        let hate: Vec<u16> = n.combat.hate.ids().collect();
        let top = n.combat.hate.target();
        let target = if rooted {
            hate.into_iter()
                .filter_map(|h| self.mob_pos(h).map(|p| (h, dist2(pos, p))))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(h, _)| h)
        } else {
            top
        };
        // (upstream keeps a stale target when the rooted list has no one)
        if rooted || target.is_some() {
            self.merc_set_target(id, target);
        }
        let Some(t) = self.entity.npcs.get(&id).and_then(|n| n.combat.target) else {
            return;
        };
        if let Some(p) = self.pet_of(id)
            && let Some(pn) = self.entity.npcs.get_mut(&p)
        {
            pn.combat.target = Some(t);
        }
        let sitting = self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == 1 && !n.moving);
        let Some(tp) = self.mob_pos(t) else {
            return;
        };
        if !sitting {
            self.merc_face(id, tp);
        }
        // DivineAura()
        if self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.buffs.divine_aura)
        {
            return;
        }
        let hated = self.merc_hated_count(id);
        if self
            .merc_state_mut(id)
            .is_some_and(|m| m.ai.hated_count < hated)
        {
            if let Some(m) = self.merc_state_mut(id) {
                m.ai.hated_count = hated;
            }
            if !self.merc_check_confidence(id)
                && let Some(m) = self.merc_state_mut(id)
                && !m.ai.confidence.enabled()
            {
                m.ai.confidence.start(10000);
            }
        }
        // the conditions under which the merc loses confidence and flees, or regains it
        if self
            .merc_state_mut(id)
            .is_some_and(|m| m.ai.check_confidence)
        {
            let lost = self
                .merc_state_mut(id)
                .is_some_and(|m| m.ai.lost_confidence);
            if !lost {
                if !self.merc_check_confidence(id) {
                    if let Some(m) = self.merc_state_mut(id) {
                        m.ai.lost_confidence = true;
                    }
                    if self.rules.b("Combat:EnableFearPathing") {
                        // a blind merc runs at its target (fearpath.cpp:262)
                        let target = self
                            .entity
                            .npcs
                            .get(&id)
                            .and_then(|n| n.combat.target)
                            .and_then(|t| {
                                self.entity
                                    .npcs
                                    .get(&t)
                                    .map(|x| (x.position, x.moving))
                                    .or_else(|| {
                                        self.entity
                                            .clients
                                            .get(&t)
                                            .map(|c| (c.position, c.animation != 0))
                                    })
                            });
                        let area = crate::ai::FearArea {
                            target_moving: target.is_some_and(|t| t.1),
                            ..self.fear_area()
                        };
                        let at = target.map(|(p, _)| [p[0], p[1], p[2]]);
                        let fled = self
                            .merc_move(id, |ctx, n, rng| {
                                crate::ai::calculate_new_fearpoint(ctx, n, rng, area, at);
                                n.ai.currently_fleeing
                            })
                            .unwrap_or(false);
                        if fled {
                            return;
                        }
                    } else if let Some(n) = self.entity.npcs.get_mut(&id) {
                        let ms = 12000 - (6000 - i64::from(n.regen_tic.remaining()));
                        self.stun_mob(id, ms.max(0) as i32);
                    }
                }
            } else if self.merc_check_confidence(id)
                && let Some(m) = self.merc_state_mut(id)
            {
                m.ai.lost_confidence = false;
            }
            // they are in flee mode
            if self
                .merc_state_mut(id)
                .is_some_and(|m| m.ai.lost_confidence)
            {
                return;
            }
        }
        // no line of sight, or a target that cannot be fought: the hate list goes
        let target_mezzed = self.entity.mob_ref(t).is_some_and(|m| m.buffs.mezzed);
        if target_mezzed || !self.is_attack_allowed(id, t) {
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.combat.hate.clear();
                if n.moving {
                    n.position[3] = 0.0;
                    if n.moved {
                        n.moved = false;
                        movement::stop_navigation(n);
                    }
                }
            }
            return;
        }
        let los = self
            .entity
            .npcs
            .get(&id)
            .zip(self.entity.mob_ref(t))
            .is_some_and(|(n, tm)| {
                self.zone.as_ref().is_none_or(|z| z.spawns.map.is_none())
                    || movement::check_los_fn(
                        self.zone.as_ref().and_then(|z| z.spawns.map.as_ref()),
                        n,
                        tm.position[0],
                        tm.position[1],
                        tm.position[2],
                        tm.size,
                    )
            });
        if !los {
            self.merc_move(id, |ctx, n, _| {
                movement::navigate_to(ctx, n, tp[0], tp[1], tp[2], Mode::Running);
            });
            return;
        }
        self.merc_player_state(id, true);
        let (Some(me), Some(tm)) = (
            self.entity
                .npcs
                .get(&id)
                .map(|n| (n.size, n.race, n.position, n.level)),
            self.entity.mob_ref(t).map(|m| (m.size, m.race)),
        ) else {
            return;
        };
        let mut melee_distance = max_melee_range(me.0, me.1, tm.0, tm.1);
        if matches!(class, SHADOWKNIGHT | PALADIN | WARRIOR) {
            melee_distance *= 0.30;
        } else {
            melee_distance *=
                self.zone
                    .as_mut()
                    .map_or(0.5, |z| z.spawns.random.real(0.50, 0.85)) as f32;
        }
        let at_combat_range = if is_merc_caster(class) && me.3 > 12 {
            caster_combat_range(me.2, tp)
        } else {
            dist2(me.2, tp) <= melee_distance
        };
        if at_combat_range {
            if let Some(n) = self.entity.npcs.get_mut(&id)
                && n.moving
            {
                n.position[3] = eq_map::position::calculate_heading_angle_between_positions(
                    n.position[0],
                    n.position[1],
                    tp[0],
                    tp[1],
                );
                if n.moved {
                    movement::stop_navigation(n);
                }
            }
            if self.merc_position_around(id, t, tp, class, melee_distance) {
                return;
            }
            // the swings
            if Box::pin(self.merc_attack_rounds(id, t)).await {
                return;
            }
        } else {
            let feared = self.is_feared(t);
            let casting = self
                .entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.mob.casting.is_casting());
            if feared && !casting {
                self.merc_pursue_cast_check(id);
            }
            let due = self
                .entity
                .npcs
                .get_mut(&id)
                .is_some_and(|n| n.ai_movement_timer.check());
            if due && !self.entity.npcs.get(&id).is_some_and(|n| n.buffs.rooted) {
                self.merc_move(id, |ctx, n, _| {
                    movement::navigate_to(ctx, n, tp[0], tp[1], tp[2], Mode::Running);
                });
                return;
            }
        }
        // the casting checks
        let (moving, casting) = self
            .entity
            .npcs
            .get(&id)
            .map_or((false, false), |n| (n.moving, n.mob.casting.is_casting()));
        if !moving && !casting {
            if self.merc_engaged_cast_check(id).await {
                self.merc_meditate(id, false);
            } else if is_caster_archetype(class) {
                self.merc_meditate(id, true);
            }
        }
    }

    /// The part of the at-combat-range branch that moves the merc around its target (zone/merc.cpp:1130-1210).
    /// True when the merc was sent somewhere (upstream returns).
    fn merc_position_around(
        &mut self,
        id: u16,
        t: u16,
        tp: [f32; 4],
        class: u8,
        melee_distance: f32,
    ) -> bool {
        let due = self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.ai_movement_timer.check());
        if !due || self.entity.npcs.get(&id).is_none_or(|n| n.moving) {
            return false;
        }
        let tsize = self.entity.mob_ref(t).map_or(0.0, |m| m.size);
        let me = match self.entity.npcs.get(&id) {
            Some(n) => n.position,
            None => return false,
        };
        let goal = if class == ROGUE {
            let reflects = self
                .entity
                .npcs
                .get(&t)
                .and_then(|n| n.combat.target)
                .or_else(|| self.entity.clients.get(&t).and_then(|c| c.combat.target))
                == Some(id);
            let (t_feared, t_stunned, t_rooted) = self
                .entity
                .npcs
                .get(&t)
                .map(|n| (self.is_feared(t), n.combat.stun.is_active(), n.is_rooted()))
                .or_else(|| {
                    self.entity
                        .clients
                        .get(&t)
                        .map(|c| (c.buffs.feared, c.combat.stun.is_active(), c.buffs.rooted))
                })
                .unwrap_or_default();
            if reflects && !t_feared && !t_stunned {
                // hate redux actions
                let evade_due = self
                    .merc_state_mut(id)
                    .is_some_and(|m| m.ai.evade.check_reset(false));
                if evade_due {
                    let reuse = (HIDE_REUSE_TIME - self.skill_reuse_time(id, SKILL_HIDE)) * 1000;
                    if let Some(m) = self.merc_state_mut(id) {
                        m.ai.evade.start(reuse.max(0) as u32);
                    }
                    let skill = {
                        let n = &self.entity.npcs[&id];
                        i32::from(self.combat_data.cap(n.class_, n.level, SKILL_HIDE))
                    };
                    if self.roll_int(0, 260) < skill {
                        self.rogue_evade(id, t);
                    }
                    return true;
                } else if t_rooted {
                    // move the rogue back from a rooted mob, out of combat range if necessary
                    if dist2(me, tp) <= melee_distance {
                        self.merc_face(id, tp);
                        // (upstream plots around itself, not the target)
                        if let Some(p) = self.merc_plot_position(id, id, true) {
                            self.merc_run_to(id, p);
                            return true;
                        }
                    }
                }
                None
            } else if !self.merc_behind(id, t) {
                // move the rogue to behind the mob
                self.merc_plot_position(id, t, true)
            } else {
                None
            }
        } else if dist2_no_z(me, tp) < tsize && !is_caster_archetype(class) {
            // adjust the melee range so we don't appear to be bunched up
            self.merc_plot_position(id, t, false)
        } else {
            None
        };
        match goal {
            Some(p) => {
                self.merc_run_to(id, p);
                true
            }
            None => false,
        }
    }

    fn merc_run_to(&mut self, id: u16, p: [f32; 3]) {
        self.merc_move(id, |ctx, n, _| {
            movement::navigate_to(ctx, n, p[0], p[1], p[2], Mode::Running);
        });
    }

    /// `Mob::BehindMob(target, GetX(), GetY())`: the merc stands behind the target
    fn merc_behind(&self, id: u16, t: u16) -> bool {
        let (Some(me), Some(tp)) = (self.mob_pos(id), self.mob_pos(t)) else {
            return true;
        };
        id == t || crate::ops_skills::mob_angle(tp, me[0], me[1]) > 90.0
    }

    /// `FaceTarget`: the merc turns to face a place when it is not already facing it
    fn merc_face(&mut self, id: u16, to: [f32; 4]) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            let h = eq_map::position::calculate_heading_angle_between_positions(
                n.position[0],
                n.position[1],
                to[0],
                to[1],
            );
            let diff = (h - n.position[3]).rem_euclid(512.0);
            if diff.min(512.0 - diff) > 0.0 && !n.moving {
                movement::rotate_to(n, h, Mode::Walking);
            }
        }
    }

    /// `Mob::PlotPositionAroundTarget(target, x, y, z, lookForAftArc)` (zone/mob.cpp:4746) for the merc `id`: a
    /// place along the line of the target's heading (or the opposite one) from the merc's own position that the
    /// merc sees.
    fn merc_plot_position(&mut self, id: u16, target: u16, aft_arc: bool) -> Option<[f32; 3]> {
        let n = self.entity.npcs.get(&id)?;
        let (tpos, tsize) = {
            let m = self.entity.mob_ref(target)?;
            (m.position, m.size)
        };
        let me = n.position;
        let mut heading = if aft_arc {
            // GetReciprocalHeading(target position)
            let h = eq_map::position::calculate_heading_angle_between_positions(
                tpos[0], tpos[1], me[0], me[1],
            );
            h.rem_euclid(512.0)
        } else {
            tpos[3]
        };
        heading = (heading / 512.0) * 6.283184;
        let map = self.zone.as_ref().and_then(|z| z.spawns.map.as_ref());
        let los = |x: f32, y: f32, z: f32, size: f32| {
            self.zone.as_ref().is_none_or(|z| z.spawns.map.is_none())
                || movement::check_los_fn(map, n, x, y, z, size)
        };
        let reduction = tsize * 0.25;
        let try_arc = |heading: f32| {
            let mut size = tsize;
            let mut counter = 0;
            while size > 0.0 && counter != 4 {
                let x = me[0] + size * (f64::from(heading).sin() as f32);
                let y = me[1] + size * (f64::from(heading).cos() as f32);
                let z = tpos[2];
                if los(x, y, z, size) {
                    return Some([x, y, z]);
                }
                size -= reduction;
                counter += 1;
            }
            None
        };
        // upstream's literal for pi/2's pi, kept
        #[allow(clippy::approx_constant)]
        let quarter = (3.141592 / 2.0) as f32;
        try_arc(heading).or_else(|| try_arc(heading + quarter))
    }

    /// `NPC::AI_PursueCastCheck` of a merc: its `AIspells` are empty, so nothing is cast and the timer restarts.
    fn merc_pursue_cast_check(&mut self, id: u16) {
        let (min, max) = (
            self.rules.i("Spells:AI_PursueNoSpellMinRecast"),
            self.rules.i("Spells:AI_PursueNoSpellMaxRecast"),
        );
        let ms = self
            .zone
            .as_mut()
            .map_or(min, |z| z.spawns.random.int(min, max.max(min)));
        if let Some(m) = self.merc_state_mut(id)
            && m.ai.autocast.check_reset(false)
        {
            m.ai.autocast.disable();
            m.ai.autocast.start_change(ms as u32, false);
        }
    }

    /// The part of `Merc::AI_Process` for a merc that is not engaged: it forgets its target and follows.
    async fn merc_ai_idle(&mut self, id: u16) {
        self.merc_set_target(id, None);
        if let Some(m) = self.merc_state_mut(id) {
            m.ai.hated_count = 0;
            m.ai.confidence.disable();
            m.ai.check_confidence = false;
            if !m.ai.check_target.enabled() {
                m.ai.check_target.start_change(2000, false);
            }
        }
        self.merc_player_state(id, false);
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let class = n.class_;
        let (moving, casting) = (n.moving, n.mob.casting.is_casting());
        let think = !moving && n.ai_think_timer.check() && !casting;
        if think {
            let did = self.merc_idle_cast_check(id).await;
            let casting = self
                .entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.mob.casting.is_casting());
            if !did && !casting && is_caster_archetype(class) {
                self.merc_meditate(id, true);
            }
        }
        let due = self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.ai_movement_timer.check());
        if !due {
            return;
        }
        let follow_id = self.entity.npcs.get(&id).map_or(0, |n| n.follow_id);
        if follow_id == 0 {
            return;
        }
        let Some(fp) = self.mob_pos(follow_id) else {
            return;
        };
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let (d, follow_distance) = (dist2(n.position, fp), n.follow_distance as f32);
        let running = d >= follow_distance + 1000.0;
        if d > follow_distance {
            let mode = if running {
                Mode::Running
            } else {
                Mode::Walking
            };
            self.merc_move(id, |ctx, n, _| {
                movement::navigate_to(ctx, n, fp[0], fp[1], fp[2], mode);
            });
            if let Some(m) = self.merc_state_mut(id) {
                m.ai.rest.disable();
            }
        } else if let Some(n) = self.entity.npcs.get_mut(&id)
            && n.moved
        {
            n.moved = false;
            movement::stop_navigation(n);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::merc::{MercSpell, MercState};
    use crate::merc_ai::spell_type as st;
    use crate::npc_types::NpcType;
    use crate::spell_effects::tests::spell;
    use std::sync::Arc;

    /// A merc entry of the spell list: `kind` the spell types, `stance` the stance column.
    pub(crate) fn entry(spell_id: u16, kind: u32, slot: i16) -> MercSpell {
        MercSpell {
            spell_id,
            kind,
            stance: 0,
            slot,
            proc_chance: 0,
            time_cancast: 0,
        }
    }

    /// A single target heal of `cast_ms` casting time.
    pub(crate) fn heal(id: u16, cast_ms: u32) -> crate::spell_data::SpellData {
        let mut s = spell(id, 0, 100, 0, false);
        s.formula.target_type = 5;
        s.formula.good_effect = 1;
        s.formula.cast_time = cast_ms;
        s.formula.mana = 10;
        s.range = 200.0;
        s
    }

    /// (server, the owner client "Owner" at 50 of 100 hit points, a grouped merc of `class` with `spells`, a hostile NPC)
    pub(crate) fn world(class: u8, spells: Vec<MercSpell>) -> (Server, u16, u16, u16) {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.name = b"Owner".to_vec();
            c.character_id = 9;
            c.max_hp = 100;
            c.current_hp = 50;
            c.position = [10.0, 10.0, 0.0, 0.0];
        }
        let t = NpcType {
            class_: class,
            level: 20,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let mut n = crate::npc::Npc::new(Arc::new(t), 0, [10.0, 20.0, 0.0, 0.0], None);
        n.name = b"Soldier".to_vec();
        n.max_mana = 1000;
        n.mana = 1000;
        n.merc = Some(Box::new(MercState {
            merc_id: 5,
            template_id: 1,
            owner,
            owner_character_id: 9,
            stance: 2,
            proficiency_id: 2,
            tier_id: 1,
            spells,
            ..Default::default()
        }));
        let id = s.entity.get_free_id();
        n.id = id;
        s.entity.npcs.insert(id, n.into());
        let mut g = crate::groups::Group::new(5, "Owner".into());
        g.add_member("Owner".into(), 9, false);
        g.add_member("Soldier".into(), 9, true);
        s.groups.groups.insert(5, g);
        (s, owner, id, npc)
    }

    /// zone/merc.cpp:2450, 2628-2830: the pickers read the merc's list from its lowest slot, for its stance, ready
    /// and in the class of heal asked for.
    #[test]
    fn the_pickers_choose_by_cast_time_stance_and_recast() {
        let spells = vec![entry(900, st::HEAL, 2), entry(901, st::HEAL, 1)];
        let (mut s, _o, m, _n) = world(2, spells);
        crate::timer::set_for_test(100);
        s.spells.insert_for_test(heal(900, 3000));
        s.spells.insert_for_test(heal(901, 800));
        assert_eq!(s.merc_best_very_fast_heal(m).map(|x| x.spell_id), Some(901));
        assert_eq!(
            s.merc_best_regular_single_target_heal(m)
                .map(|x| x.spell_id),
            Some(900)
        );
        // a spell of another stance is not on the list; a spell not ready is not picked
        s.entity
            .npcs
            .get_mut(&m)
            .unwrap()
            .merc
            .as_deref_mut()
            .unwrap()
            .spells[0]
            .stance = 3;
        assert!(s.merc_spell_by_id(m, 900).is_none());
        assert!(s.merc_best_regular_single_target_heal(m).is_none());
        assert!(s.merc_best_very_fast_heal(m).is_some());
        crate::timer::set_for_test(10);
        let spells = &mut s
            .entity
            .npcs
            .get_mut(&m)
            .unwrap()
            .merc
            .as_deref_mut()
            .unwrap()
            .spells;
        spells
            .iter_mut()
            .find(|x| x.spell_id == 901)
            .unwrap()
            .time_cancast = 5000;
        assert!(s.merc_best_very_fast_heal(m).is_none());
    }

    /// zone/merc.cpp:1626-1770: a healer heals the hurt owner of its group with its regular heal, the cast starts,
    /// the spell's recast is kept and the group hears about it.
    #[tokio::test]
    async fn a_healer_heals_the_hurt_owner() {
        let spells = vec![entry(900, st::HEAL, 1)];
        let (mut s, _owner, m, _n) = world(2, spells);
        s.spells.insert_for_test(heal(900, 3000));
        crate::timer::set_for_test(100);
        assert!(s.merc_ai_cast_spell(m, 100, st::HEAL).await);
        let n = &s.entity.npcs[&m];
        let cast = n.mob.casting.active.as_ref().expect("casting");
        assert_eq!((cast.spell.id, cast.slot), (900, 1));
        let ms = n.merc.as_deref().unwrap().spells[0];
        assert!(ms.time_cancast >= 100, "the entry's recast is set");
        // casting already: a second try casts nothing
        assert!(!s.merc_ai_cast_spell(m, 100, st::HEAL).await);
    }

    /// zone/merc.cpp:2070: a merc that follows its owner and is not fighting takes up the owner's target when the
    /// owner is hated by it and it is near; another NPC that hates a group member joins its list within the radius.
    #[test]
    fn the_merc_takes_up_its_groups_fights() {
        let (mut s, owner, m, npc) = world(1, vec![]);
        s.rules.set("Mercs:AggroRadius", "100");
        s.rules.set("Mercs:AggroRadiusPuller", "200");
        s.entity.npcs.get_mut(&m).unwrap().follow_id = owner;
        s.entity.npcs.get_mut(&npc).unwrap().position = [10.0, 50.0, 0.0, 0.0];
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(owner, 10, 0);
        s.merc_check_hate_list(m);
        assert!(s.entity.npcs[&m].combat.hate.contains(npc));
        assert_eq!(s.entity.npcs[&m].combat.hate.hate_of(npc), 1);
        // out of the radius: nothing
        let (mut s, owner, m, npc) = world(1, vec![]);
        s.rules.set("Mercs:AggroRadius", "10");
        s.entity.npcs.get_mut(&m).unwrap().follow_id = owner;
        s.entity.npcs.get_mut(&npc).unwrap().position = [10.0, 50.0, 0.0, 0.0];
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(owner, 10, 0);
        s.merc_check_hate_list(m);
        assert!(!s.entity.npcs[&m].combat.hate.contains(npc));
    }

    /// zone/aggro.cpp:673, merc.cpp:3780: the engaged mobs that hate the merc within their aggro range count,
    /// and confidence is lost with 25 percent only when their con rating exceeds twice the proficiency.
    #[test]
    fn hated_count_and_confidence() {
        let (mut s, _owner, m, npc) = world(1, vec![]);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.position = [10.0, 25.0, 0.0, 0.0];
            n.level = 20;
            std::sync::Arc::make_mut(&mut n.npc_type).aggroradius = 70;
            n.combat.hate.add(m, 5, 0);
        }
        assert_eq!(s.merc_hated_count(m), 1);
        // gray con (the merc is far above the mob) is not counted
        s.entity.npcs.get_mut(&npc).unwrap().level = 1;
        assert_eq!(s.merc_hated_count(m), 0);
        // a white mob rates 1.0, under twice a proficiency of 2: the merc keeps its confidence every time
        s.entity.npcs.get_mut(&npc).unwrap().level = 20;
        for _ in 0..20 {
            assert!(s.merc_check_confidence(m));
        }
    }

    /// zone/merc.cpp:1017-1067: when the number of mobs that hate the merc rises and its confidence check fails, the
    /// confidence timer starts; when it fires and the check fails again the merc loses confidence and runs (fear
    /// pathing) instead of fighting, until a check passes. The zone's random source is the scripted one that is out of
    /// numbers: every roll gives its lowest, so every check with a chance of loss fails.
    #[tokio::test]
    async fn a_merc_that_fails_its_confidence_check_runs_and_comes_back() {
        let (mut s, _o, m, npc) = world(1, vec![]);
        s.zone.as_mut().unwrap().can_combat = true;
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[]));
        {
            let n = s.entity.npcs.get_mut(&m).unwrap();
            n.spawned = true;
            n.combat.target = Some(npc);
            n.combat.hate.add(npc, 5, 0);
            n.position = [10.0, 20.0, 0.0, 0.0];
            n.merc.as_deref_mut().unwrap().proficiency_id = 0;
        }
        {
            let t = s.entity.npcs.get_mut(&npc).unwrap();
            t.position = [10.0, 25.0, 0.0, 0.0];
            t.level = 20;
            t.max_hp = 100_000;
            t.current_hp = 100_000;
            std::sync::Arc::make_mut(&mut t.npc_type).aggroradius = 70;
            t.combat.hate.add(m, 5, 0);
            t.combat.target = Some(m);
        }
        let lost = |s: &Server| {
            s.entity.npcs[&m]
                .merc
                .as_deref()
                .unwrap()
                .ai
                .lost_confidence
        };
        crate::timer::set_for_test(1000);
        s.merc_process(m).await;
        assert!(
            !lost(&s),
            "the check that starts the timer does not yet run the merc"
        );
        assert!(
            s.entity.npcs[&m]
                .merc
                .as_deref()
                .unwrap()
                .ai
                .confidence
                .enabled()
        );
        // the timer (10 s) fires: the second failed check loses the confidence
        crate::timer::set_for_test(12_000);
        s.merc_process(m).await;
        assert!(lost(&s), "the merc lost its confidence");
        // the mob that frightened it is gone (no hate on the merc, no rating): the next check passes
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        crate::timer::set_for_test(23_000);
        s.merc_process(m).await;
        assert!(!lost(&s), "the merc regained its confidence");
    }

    /// zone/merc.cpp:947-1385: a grouped, idle merc far from the owner it follows runs to it (a path is queued); an
    /// ungrouped merc does nothing.
    #[tokio::test]
    async fn the_idle_merc_follows_its_owner() {
        let (mut s, owner, m, _npc) = world(1, vec![]);
        {
            let n = s.entity.npcs.get_mut(&m).unwrap();
            n.follow_id = owner;
            n.position = [10.0, 400.0, 0.0, 0.0];
            n.follow_distance = 100;
        }
        crate::timer::set_for_test(5000);
        s.merc_process(m).await;
        assert!(
            !s.entity.npcs[&m].mv.commands.is_empty(),
            "a path is queued"
        );
        // no group: nothing
        s.groups.groups.clear();
        let (mut s2, owner2, m2, _) = world(1, vec![]);
        s2.groups.groups.clear();
        s2.entity.npcs.get_mut(&m2).unwrap().follow_id = owner2;
        s2.entity.npcs.get_mut(&m2).unwrap().position = [10.0, 400.0, 0.0, 0.0];
        crate::timer::set_for_test(5000);
        s2.merc_process(m2).await;
        assert!(s2.entity.npcs[&m2].mv.commands.is_empty());
    }
}

#[cfg(test)]
mod combat_tests {
    use super::tests::{entry, heal, world};
    use crate::merc_ai::spell_type as st;

    /// zone/merc.cpp:3977: a warrior merc of level 6 and up kicks or bashes and its class attack timer takes the reuse.
    #[tokio::test]
    async fn a_warrior_merc_uses_its_class_attack_then_waits() {
        let (mut s, _o, m, npc) = world(1, vec![]);
        s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(npc);
        crate::timer::set_for_test(5000);
        assert!(
            s.entity
                .npcs
                .get_mut(&m)
                .unwrap()
                .combat
                .classattack
                .check_reset(false)
        );
        s.merc_do_class_attacks(m, npc).await;
        assert!(
            !s.entity
                .npcs
                .get_mut(&m)
                .unwrap()
                .combat
                .classattack
                .check_reset(false)
        );
    }

    /// mob_ai.cpp `NPC::AI_Process` is not run for a merc (`Merc::AI_Process` is its own): the NPC-only hate wipe of
    /// the target check timer must leave the NPC a merc fights on its hate list, or a caster merc that never swings
    /// is engaged for a single frame every two seconds (the check_target timer adds the owner's target, the wipe
    /// takes it) and its engaged cast check hardly ever fires.
    #[tokio::test]
    async fn a_mercs_fight_is_not_wiped_by_the_npc_ai_pass() {
        let (mut s, _o, m, npc) = world(12, vec![entry(372, st::NUKE, 1)]);
        {
            let n = s.entity.npcs.get_mut(&m).unwrap();
            n.spawned = true;
            n.combat.hate.add(npc, 1, 0);
            n.ai.target_check = crate::timer::Timer::new(1);
        }
        s.zone.as_mut().unwrap().can_combat = true;
        for i in 1..20u32 {
            crate::timer::set_for_test(i * 1000);
            s.ai_events();
        }
        assert!(
            s.entity.npcs[&m].combat.hate.contains(npc),
            "the merc still hates the NPC it fights"
        );
        assert!(s.entity.npcs[&m].is_engaged());
    }

    /// `Mob::IsAttackAllowed` reads `GetOwner()`, which is a merc's owner: a merc never attacks the client that
    /// hired it, and its detrimental area spells reach the NPCs around, not the owner and not its own side.
    #[tokio::test]
    async fn a_merc_fights_on_its_owners_side() {
        let (s, owner, m, npc) = world(12, vec![]);
        assert_eq!(s.ultimate_owner(m), owner);
        assert!(!s.attack_allowed(m, owner), "not its owner");
        assert!(s.attack_allowed(m, npc));
        assert!(
            s.spell_affects(m, npc, true),
            "a detrimental area spell reaches the NPC"
        );
        assert!(!s.spell_affects(m, owner, true), "not the owner");
        assert!(
            s.spell_affects(m, owner, false),
            "a beneficial one reaches the owner"
        );
    }

    /// zone/merc.cpp:1215-1330: a merc at combat range swings (the target loses hit points over some rounds); a
    /// caster merc never does.
    #[tokio::test]
    async fn a_merc_swings_and_a_caster_does_not() {
        for (class, swings) in [(1u8, true), (12, false)] {
            let (mut s, _o, m, npc) = world(class, vec![]);
            {
                let n = s.entity.npcs.get_mut(&m).unwrap();
                let t = std::sync::Arc::make_mut(&mut n.npc_type);
                t.combat.min_damage = 20;
                t.combat.max_damage = 40;
                t.combat.attack_delay = 20;
                n.combat.target = Some(npc);
                n.position = [1.0, 1.0, 0.0, 0.0];
            }
            {
                let t = s.entity.npcs.get_mut(&npc).unwrap();
                t.position = [1.0, 2.0, 0.0, 0.0];
                t.max_hp = 100_000;
                t.current_hp = 100_000;
                t.combat.hate.add(m, 1, 0);
            }
            for i in 1..60 {
                crate::timer::set_for_test(i * 3000);
                s.merc_attack_rounds(m, npc).await;
            }
            let hurt = s.entity.npcs[&npc].current_hp < 100_000;
            assert_eq!(hurt, swings, "class {class}");
        }
    }

    /// zone/merc.cpp:4090: a merc that dies is saved and suspended (its owner is in the zone), or depops.
    #[tokio::test]
    async fn a_dying_merc_is_suspended_or_goes() {
        let (mut s, _o, m, _n) = world(1, vec![]);
        s.entity.npcs.get_mut(&m).unwrap().current_hp = 0;
        s.merc_death(m).await;
        let n = &s.entity.npcs[&m];
        assert!(n.p_depop, "the merc is gone from the zone");
    }

    /// zone/merc.cpp:1571-1625: `AIDoSpellCast` starts the cast with the cast time the spell has and hands back the
    /// time the target may be tried again, `now + cast time + 100`.
    #[tokio::test]
    async fn the_cast_finish_time_is_the_cast_time_plus_a_little() {
        let (mut s, owner, m, _n) = world(2, vec![entry(900, st::HEAL, 1)]);
        s.spells.insert_for_test(heal(900, 3000));
        crate::timer::set_for_test(1000);
        let until = s.merc_ai_do_spell_cast(m, 900, owner, -1);
        assert_eq!(until, Some(1000 + 3000 + 100));
    }

    /// attack.cpp:3217: a merc that hits an NPC puts its owner on the NPC's hate list (a feigning owner in its feign
    /// memory instead); mob.cpp: the formulas see a merc as a client, bot or merc.
    #[test]
    fn a_mercs_target_hates_its_owner_and_the_formulas_know_a_merc() {
        let (mut s, owner, m, npc) = world(1, vec![]);
        s.merc_owner_joins_hate(m, npc);
        assert!(s.entity.npcs[&npc].combat.hate.contains(owner));
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(owner), 0);
        let (mut s, owner, m, npc) = world(1, vec![]);
        s.entity.clients.get_mut(&owner).unwrap().combat.feigned = true;
        s.merc_owner_joins_hate(m, npc);
        assert!(!s.entity.npcs[&npc].combat.hate.contains(owner));
        assert!(s.entity.npcs[&npc].combat.feign_memory.contains(&owner));
        let n = &s.entity.npcs[&m];
        assert!(crate::combat::npc_mob(n, &s.combat_data, &s.rules).is_of_client_bot_merc());
        assert!(
            !crate::combat::npc_mob(&s.entity.npcs[&npc], &s.combat_data, &s.rules)
                .is_of_client_bot_merc()
        );
    }

    /// zone/merc.cpp:3899-3925: a moving merc that sits stops first; sitting needs a merc that does not move.
    #[test]
    fn a_merc_sits_and_stands() {
        let (mut s, _o, m, _n) = world(2, vec![]);
        s.entity.npcs.get_mut(&m).unwrap().moving = true;
        assert!(!s.merc_is_sitting(m));
        s.merc_sit(m);
        let n = &s.entity.npcs[&m];
        assert!(!n.moving && n.appearance == 1);
        assert!(s.merc_is_sitting(m));
        s.merc_stand(m);
        assert!(s.merc_is_standing(m) && !s.merc_is_sitting(m));
    }

    /// spells.cpp:830: a spell for players only takes hold of a merc, and a spell for NPCs only does not.
    #[test]
    fn a_merc_is_a_player_for_the_pc_and_npc_only_spells() {
        let (s, _o, m, npc) = world(1, vec![]);
        let mut sp = heal(900, 1000);
        sp.pcnpc_only = 1;
        assert_eq!(s.pcnpc_refusal(m, &sp), None);
        assert!(s.pcnpc_refusal(npc, &sp).is_some());
        sp.pcnpc_only = 2;
        assert!(s.pcnpc_refusal(m, &sp).is_some());
        assert_eq!(s.pcnpc_refusal(npc, &sp), None);
    }

    /// spells.cpp:1754, mob.cpp:6205: a merc's cast triggers the sympathetic focus of its buffs (a merc has no items
    /// or AAs for it, as `GetSympatheticFocusEffect` reads those only for a client or bot); an NPC never does.
    #[tokio::test]
    async fn a_merc_procs_its_sympathetic_focus_buff() {
        use crate::spell_effects::tests::spell;
        let (mut s, _o, m, npc) = world(12, vec![]);
        let mut nuke = spell(332, 0, -10, 0, true);
        nuke.formula.cast_time = 2000;
        let mut focus = spell(330, 383, 1000, 10, false);
        focus.limit_value[0] = 331;
        s.spells.insert_for_test(focus.clone());
        s.spells.insert_for_test(nuke.clone());
        assert_eq!(s.sympathetic_proc(m, &nuke), None);
        let mob = s.spell_mob(m).unwrap();
        s.land_spell(m, m, &mob, &focus).await;
        assert_eq!(s.sympathetic_proc(m, &nuke), Some(331));
        // an NPC that is no merc has none, whatever it wears
        let mob = s.spell_mob(npc).unwrap();
        s.land_spell(npc, npc, &mob, &focus).await;
        assert_eq!(s.sympathetic_proc(npc, &nuke), None);
    }

    /// mob.cpp:8633: a merc is in a group with its owner (and with itself), not with a stranger or an NPC.
    /// mob.cpp:8690: an NPC that hates the merc is no exemption from the door check; one that hates a player is.
    #[test]
    fn a_merc_is_in_its_owners_group_and_the_door_check_does_not_trust_its_hate() {
        let (mut s, owner, m, npc) = world(1, vec![]);
        assert!(s.mob_in_group_or_raid(m, owner, false));
        assert!(s.mob_in_group_or_raid(owner, m, false));
        assert!(s.mob_in_group_or_raid(m, m, false));
        assert!(!s.mob_in_group_or_raid(m, npc, false));
        // the door between the owner and the merc, the merc hating the owner: still blocked
        s.entity.clients.get_mut(&owner).unwrap().position = [-50.0, -30.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&m).unwrap().position = [-50.0, 30.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [-50.0, 30.0, 0.0, 0.0];
        let row = eq_db_repos::tables::doors::Doors {
            name: "DOOR1".into(),
            size: 100,
            keyitem: 5,
            ..Default::default()
        };
        s.entity.doors.insert(1, crate::doors::Door::new(row));
        s.rules.set("Map:ZonesToCheckDoorCheat", "all");
        s.entity
            .npcs
            .get_mut(&m)
            .unwrap()
            .combat
            .hate
            .add(owner, 1, 1);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(owner, 1, 1);
        assert!(!s.do_los_checks(owner, m));
        assert!(s.do_los_checks(owner, npc));
    }

    /// bonuses.cpp:224-250, 288: a merc's item bonuses are capped like a client's (`ItemHealAmtCap`) and its focus
    /// items count whatever `Spells:NPC_UseFocusFromItems` says; an NPC's are not capped.
    #[test]
    fn a_mercs_items_are_capped_and_focus() {
        let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        item.ID = 8001;
        item.HealAmt = 5000;
        item.Focus.Effect = 777;
        item.Focus.Type = 6;
        let mut eq: Vec<Option<std::sync::Arc<crate::item_data::ItemData>>> = vec![None; 23];
        eq[1] = Some(std::sync::Arc::new(item));
        let (s, _o, _m, _n) = world(2, vec![]);
        let merc = crate::bonuses::ItemBonuses::calc_merc(20, &eq, &s.rules);
        let npc = crate::bonuses::ItemBonuses::calc_npc(20, &eq, &s.rules);
        let cap = s.rules.i("Character:ItemHealAmtCap");
        assert!(cap < 5000);
        assert_eq!(merc.heal_amt, cap);
        assert_eq!(npc.heal_amt, 5000);
        assert_eq!(merc.focus_effects, vec![(777, 0)]);
        assert!(npc.focus_effects.is_empty());
    }

    /// hate_list.cpp:50: the NPC's target check wipes the NPCs from its hate list but keeps a merc (and the pet of a
    /// client or merc); hate_list.cpp:490 is in quest_snap_tests (a merc at the top holds the mob).
    #[test]
    fn the_target_check_keeps_a_merc_on_the_hate_list() {
        let (mut s, owner, m, npc) = world(1, vec![]);
        let other = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType::default()),
            0,
            [5.0; 4],
            None,
        ));
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(m, 5, 0);
            n.combat.hate.add(other, 5, 0);
            n.combat.hate.add(owner, 5, 0);
            n.npc_aggro = false;
        }
        crate::timer::set_for_test(60_000);
        s.ai_target_check(npc);
        let h = &s.entity.npcs[&npc].combat.hate;
        assert!(h.contains(m) && h.contains(owner));
        assert!(!h.contains(other));
    }

    /// attack.cpp:2615-2640: a merc's kill is its owner's when they are in a group; out of one, nobody's.
    #[test]
    fn a_mercs_kill_is_paid_to_its_owner_in_a_group() {
        let (mut s, owner, m, npc) = world(1, vec![]);
        assert_eq!(s.exp_credit_of(m), owner);
        assert_eq!(s.exp_credit_of(npc), npc);
        s.groups.groups.clear();
        assert_eq!(s.exp_credit_of(m), 0);
    }

    /// `Client::Process` (client_process.cpp:640) takes a zoning owner's mercenary out of the group, and
    /// `Client::OnDisconnect(true)` (693) saves and depops it. Before, it stayed in the group and in the old zone.
    #[tokio::test]
    async fn a_mercenary_leaves_the_group_with_its_owner() {
        let (mut s, owner, m, _n) = world(1, vec![]);
        s.entity.clients.get_mut(&owner).unwrap().merc_id = m;
        s.groups
            .groups
            .get_mut(&5)
            .unwrap()
            .add_member("Friend".into(), 3, false);
        s.group_hears_it_go(owner, true).await;
        assert!(!s.groups.groups[&5].has_member("Soldier"));
        let (mut s, owner, m, _n) = world(1, vec![]);
        s.entity.clients.get_mut(&owner).unwrap().merc_id = m;
        s.on_disconnect(owner, true).await;
        assert!(s.entity.npcs[&m].p_depop);
    }

    /// `Handle_OP_GroupFollow2` to an inviter elsewhere (client_packet.cpp:7413) leaves the old group first; the merc
    /// follows at the ack (worldserver.cpp:1219). Before, the owner ended up listed in two groups.
    #[tokio::test]
    async fn an_accept_to_another_zone_leaves_the_mercs_group_first() {
        let (mut s, owner, m, _n) = world(1, vec![]);
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.merc_id = m;
        c.pending_group_invite = Some("Faraway".into());
        let mut g = [0u8; 128];
        g[..7].copy_from_slice(b"Faraway");
        s.handle_group_follow(owner, &g).await;
        assert!(s.groups.get_group_by_client_name("Owner").is_none());
    }

    /// `Handle_OP_GroupDisband` (client_packet.cpp:7310-7361): who leaves or is kicked takes its merc along
    /// (`Merc::MercJoinClientGroup`). Before, the merc stayed with the group and followed its owner out of it.
    #[tokio::test]
    async fn a_member_that_leaves_takes_its_mercenary() {
        let (mut s, owner, m, _n) = world(1, vec![]);
        s.entity.clients.get_mut(&owner).unwrap().merc_id = m;
        let g = s.groups.groups.get_mut(&5).unwrap();
        g.leader_name = "Lead".into();
        g.add_member("Lead".into(), 3, false);
        g.add_member("Other".into(), 4, false);
        let mut d = [0u8; 128];
        d[64..69].copy_from_slice(b"Owner");
        s.handle_group_disband(owner, &d).await;
        assert!(!s.groups.groups[&5].has_member("Soldier"));
    }
}
