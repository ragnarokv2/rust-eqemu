//! `Merc::Process` and `Merc::AI_Process` (zone/merc.cpp:851, 947), with `CheckHateList`, `CheckConfidence`,
//! `FindTarget`, `MercMeditate`, `Sit`/`Stand` and `EntityList::GetHatedCount`. Run once per pass over the zone's
//! mercs before the NPC loop (which leaves a merc alone: `Merc::Process` never calls `NPC::Process`).
//!
//! shortcuts: the regeneration of the 6 second tic reads the merc's stats from its NPC type and bonuses (the
//! `Calc*` family of the merc stats phase will give them); `SetRunAnimSpeed` is not modeled. The swings are
//! `merc_combat.rs`.

use crate::Server;
use crate::merc_ai::{CASTERDPS, HEALER};
use crate::movement::{self, Ctx, Mode};
use crate::npc::{EA_DEAD, EA_STANDING, Npc};
use crate::quest_merc::max_melee_range;
use crate::timer::current_time;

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
            .filter(|(_, n)| n.merc.is_some())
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
        let follow_id = n.follow_id;
        // `HasGroup() && GetMercenaryOwner() && GetFollowID() == 0`
        if follow_id == 0
            && self.entity.clients.contains_key(&owner)
            && !self.merc_group_ids(id).is_empty()
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.follow_id = owner;
        }
        // tic_timer: 6 seconds, or whatever the rule is
        if self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.regen_tic.check())
        {
            self.merc_tic(id);
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let (stunned, mezzed) = (n.combat.stun.active(), n.buffs.mezzed);
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        if m.ai.confidence.check() {
            m.ai.check_confidence = true;
        }
        let hp_due = m.ai.hp_update.check_reset(false);
        let upkeep_due = m.ai.endupkeep.check();
        if hp_due {
            self.merc_send_hp_update(id);
        }
        if upkeep_due && self.entity.npcs.get(&id).is_some_and(|n| n.current_hp > 0) {
            self.merc_do_endurance_upkeep(id);
        }
        if stunned || mezzed {
            return;
        }
        Box::pin(self.merc_ai_process(id)).await;
    }

    /// The tic of `Merc::Process` (zone/merc.cpp:874-897): the rest timer, `CalcRestState`, then the regeneration of
    /// hit points, mana and endurance. (`BuffProcess` is the zone's buff tic, `process_spell_ticks`; the position
    /// packet `SentPositionPacket` that goes out here when not engaged only repeats the last one.)
    fn merc_tic(&mut self, id: u16) {
        // not engaged: the clients get the position (SentPositionPacket) before the rest timer starts
        if self.entity.npcs.get(&id).is_some_and(|n| !n.is_engaged()) {
            self.merc_sent_position_packet(id);
        }
        let rest_enabled = self.rules.b("Character:RestRegenEnabled");
        let rest_secs = self.rules.i("Character:RestRegenTimeToActivate");
        let mult = [
            i64::from(self.rules.i("Character:HPRegenMultiplier")),
            i64::from(self.rules.i("Character:ManaRegenMultiplier")),
            i64::from(self.rules.i("Character:EnduranceRegenMultiplier")),
        ];
        // crash guard: upstream divides by the zone's fast regen values unchecked
        let fast = self.zone.as_ref().map_or([1; 3], |z| {
            [
                i64::from(z.newzone_data.fast_regen_hp).max(1),
                i64::from(z.newzone_data.fast_regen_mana).max(1),
                i64::from(z.newzone_data.fast_regen_endurance).max(1),
            ]
        });
        let group_regen = self.merc_group_regen_aa(id);
        let sitting_now = self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == 1 && !n.moving);
        if sitting_now {
            // CalcManaRegen: BuffFadeBySitModifier
            self.fade_sit_modifier_buffs(id);
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let engaged = n.is_engaged();
        let (level, class) = (n.level, n.class_);
        let item = n.item_bonuses.clone();
        let spell = n.mob.buffs.stats.clone();
        let (hp_regen, mana_regen) = (n.npc_type.combat.hp_regen, n.npc_type.combat.mana_regen);
        let sitting = n.appearance == 1 && !n.moving;
        let detrimental_blocks_rest = n.mob.buffs.slots.iter().flatten().any(|b| {
            b.row.ticsremaining > 0
                && self.spells.get(b.row.spell_id).is_some_and(|sp| {
                    sp.formula.detrimental
                        && !self.merc_spell_is_pub("is_rest_allowed_spell", sp.id)
                })
        });
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        // not engaged: the rest timer starts if it is not running
        if !engaged && !m.ai.rest.enabled() {
            m.ai.rest.start((rest_secs as u32).wrapping_mul(1000));
        }
        // CalcRestState
        if rest_enabled {
            m.ai.rest_regen = [0; 3];
            if !engaged && sitting && m.ai.rest.check_reset(false) && !detrimental_blocks_rest {
                m.ai.rest_regen = [
                    6 * (n.mob.max_hp / fast[0]),
                    6 * (n.mob.max_mana / fast[1]),
                    6 * (n.mob.max_end / fast[2]),
                ];
            }
        }
        let rest = m.ai.rest_regen;
        let ib = |f: fn(&eq_formulas::StatBonuses) -> i64| item.as_deref().map_or(0, f);
        if n.mob.current_hp < n.mob.max_hp {
            // CalcHPRegen
            let regen =
                (hp_regen + ib(|b| b.hp_regen) + spell.hp_regen + group_regen) * mult[0] / 100;
            n.mob.current_hp = (n.mob.current_hp + regen + rest[0]).clamp(0, n.mob.max_hp);
        }
        if n.mob.mana < n.mob.max_mana {
            // CalcManaRegen: only the caster classes regenerate by it
            let meditate = if sitting {
                i64::from(self.combat_data.cap(class, level, 31) / 10)
            } else {
                0
            };
            let base = mana_regen + spell.more.mana_regen + ib(|b| b.more.mana_regen);
            let regen = if matches!(class, 5 | 8 | 11 | 12 | 13 | 14 | 2 | 3 | 4 | 6 | 10 | 15) {
                (meditate + base) * mult[1] / 100
            } else {
                0
            };
            let n = self.entity.npcs.get_mut(&id).expect("merc");
            n.mob.mana = (n.mob.mana + regen + rest[1]).clamp(0, n.mob.max_mana);
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.mob.endurance < n.mob.max_end {
            // CalcEnduranceRegen
            let regen =
                (i64::from(level) * 4 / 10 + 2 + spell.endurance_regen + ib(|b| b.endurance_regen))
                    * mult[2]
                    / 100;
            n.mob.endurance = (n.mob.endurance + regen + rest[2]).clamp(0, n.mob.max_end);
        }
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

    /// `Merc::GroupLeadershipAAHealthRegeneration` (zone/merc.cpp:246)
    fn merc_group_regen_aa(&self, id: u16) -> i64 {
        let Some(g) = self
            .mob_latin1_name(id)
            .and_then(|nm| self.groups.get_group_by_client_name(&nm))
        else {
            return 0;
        };
        if g.count() < 3 {
            return 0;
        }
        match g.leader_aas[crate::leadership::GROUP_AA_HEALTH_REGENERATION] {
            1 => 4,
            2 => 6,
            3 => 8,
            _ => 0,
        }
    }

    fn merc_spell_is_pub(&self, name: &str, id: u16) -> bool {
        self.bot_spell_is(name, id)
    }

    /// `Mob::SendHPUpdate` of a merc (the 2 s `send_hp_update_timer`): the clients that target it and its group
    /// hear of a change in the percent.
    fn merc_send_hp_update(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let pct = (n.current_hp.max(0) * 100 / n.max_hp.max(1)) as i32;
        let (hp, max) = (n.current_hp, n.max_hp);
        let Some(m) = n.merc.as_deref_mut() else {
            return;
        };
        m.ai.hp_update.start(0);
        if pct == m.ai.last_hp_percent {
            return;
        }
        m.ai.last_hp_percent = pct;
        let packet = crate::combat::mob_health(id, hp, max);
        for c in self.entity.clients.values_mut() {
            if c.combat.target == Some(id) {
                c.queue(eq_rof2::ops::OP_MobHealth, packet.clone());
            }
        }
        self.send_hp_packets_from(id);
    }

    /// `Merc::DoEnduranceUpkeep` (zone/merc.cpp:717): as `Client::DoEnduranceUpkeep`, on the merc's endurance.
    fn merc_do_endurance_upkeep(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if !n.buffs.endur_upkeep {
            return;
        }
        let reduction = n.buffs.stats.endurance_reduction
            + n.item_bonuses
                .as_deref()
                .map_or(0, |b| b.endurance_reduction);
        let endurance = n.mob.endurance;
        let upkeeps: Vec<(usize, i64)> = n
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| {
                let u = i64::from(
                    self.spells
                        .get(b.as_ref()?.row.spell_id)?
                        .formula
                        .endurance_upkeep,
                );
                (u > 0).then_some((slot, u))
            })
            .collect();
        let has_effect = !upkeeps.is_empty();
        let (mut sum, mut unpaid) = (0i64, vec![]);
        for (slot, mut upkeep) in upkeeps {
            if reduction > 0 {
                if upkeep <= reduction {
                    continue;
                }
                upkeep -= reduction;
            }
            if upkeep + sum > endurance {
                // they do not have enough to keep this one going
                unpaid.push(slot);
            } else {
                sum += upkeep;
            }
        }
        for slot in unpaid {
            self.fade_spell_buff(id, slot);
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            if sum != 0 {
                n.mob.endurance = (n.mob.endurance - sum).clamp(0, n.mob.max_end);
            }
            if !has_effect {
                n.buffs.endur_upkeep = false;
            }
        }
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
                now: current_time(),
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
            if nid == id || !mob.is_engaged() || mob.buffs.feared || mob.buffs.mezzed {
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
                || mob.buffs.mezzed
                || mob.combat.stun.is_active()
                || mob.buffs.rooted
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

    /// `Merc::Sit` and `Stand`, `Merc::MercMeditate` (zone/merc.cpp:3869)
    fn merc_meditate(&mut self, id: u16, sit: bool) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if n.is_engaged() || n.appearance == EA_DEAD {
            return;
        }
        let sitting = n.appearance == 1 && !n.moving;
        let ratio = self.merc_mana_ratio_pub(id);
        if sit && ratio < 99.0 {
            if !sitting {
                // Sit: a moving merc stops first
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && n.moving
                {
                    n.moved = false;
                    movement::stop_navigation(n);
                }
                self.quest_set_appearance(id, 1);
            }
        } else if sitting {
            self.quest_set_appearance(id, u32::from(EA_STANDING));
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
                        let fled = self
                            .merc_move(id, |ctx, n, rng| {
                                crate::ai::calculate_new_fearpoint(ctx, n, rng);
                                n.ai.currently_fleeing
                            })
                            .unwrap_or(false);
                        if fled {
                            return;
                        }
                    } else if let Some(n) = self.entity.npcs.get_mut(&id) {
                        let ms = 12000 - (6000 - i64::from(n.regen_tic.remaining()));
                        n.combat.stun.start(ms.max(0) as i32);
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
            let feared = self.entity.mob_ref(t).is_some_and(|m| m.buffs.feared);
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
                .map(|n| (n.buffs.feared, n.combat.stun.is_active(), n.buffs.rooted))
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
        s.entity.npcs.insert(id, n);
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

    /// zone/merc.cpp:874-897: after the 6 s tic a hurt merc regenerates its type's hit point regen, a caster its
    /// mana, and every merc its endurance.
    #[tokio::test]
    async fn the_tic_regenerates_the_merc() {
        let (mut s, _o, m, _n) = world(2, vec![]);
        {
            let n = s.entity.npcs.get_mut(&m).unwrap();
            std::sync::Arc::make_mut(&mut n.npc_type).combat.hp_regen = 5;
            std::sync::Arc::make_mut(&mut n.npc_type).combat.mana_regen = 3;
            n.mob.current_hp = 500;
            n.mob.mana = 100;
            n.mob.max_end = 100;
            n.mob.endurance = 10;
        }
        crate::timer::set_for_test(6500);
        s.merc_process(m).await;
        let n = &s.entity.npcs[&m];
        assert_eq!(n.mob.current_hp, 505);
        assert_eq!(n.mob.mana, 103);
        assert_eq!(n.mob.endurance, 10 + (20 * 4 / 10 + 2));
        // no tic yet: nothing more
        s.merc_process(m).await;
        assert_eq!(s.entity.npcs[&m].mob.current_hp, 505);
    }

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
}
