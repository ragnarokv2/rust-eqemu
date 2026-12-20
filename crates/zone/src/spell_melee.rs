//! SE_Rampage 205 and SE_AEMelee 211 (`EntityList::AEAttack`, the Rampage AA timer) and SE_FadingMemories 194.
//! Kept C++ quirks: Rampage's attack rounds are `Attack` calls from the spell, so a caster that is casting is
//! not stopped; the AE rampage timer's length is the spell value x 10 seconds ("live bug"); Fading Memories
//! with a non-client target removes the CASTER from the hate lists (`RemoveFromTargets(caster)`).
//! A horse is skipped by `AEAttack` through `attack_allowed` (`Mob::IsAttackAllowed`); Fading Memories with
//! Shroud of Stealth leaves the client improved hidden. The extra attack chance bonuses of `DoAttackRounds` are
//! in `client_attack_rounds`.

use crate::Server;
use crate::procs::SLOT_PRIMARY;
use crate::spell_data::SpellData;

pub(crate) const SE_FADING_MEMORIES: i32 = 194;
pub(crate) const SE_ADD_FACTION: i32 = 19;
pub(crate) const SE_BIND_SIGHT: i32 = 73;
pub(crate) const SE_MASS_GROUP_BUFF: i32 = 203;
pub(crate) const SE_REDUCE_SKILL_TIMER: i32 = 227;
pub(crate) const SE_RAMPAGE: i32 = 205;
pub(crate) const SE_AE_MELEE: i32 = 211;
const MEMORY_FADE_IMMUNITY: usize = 52;
const SPELL_FAILURE: u32 = 289;
const CHAT_SKILLS: u32 = 270;
const ESCAPE: u32 = 114;

impl Server {
    /// The landing cases of this wave (corpse, melee, pet and LDoN effects) behind one boxed call, so the future
    /// of the cast path stays small (`gmcmd::tests::castspell_runs_on_a_512_kb_stack`).
    pub(crate) async fn wave_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
        effect: i32,
        amount: i64,
    ) {
        use crate::{spell_corpse as co, spell_pets as pe};
        match effect {
            SE_FADING_MEMORIES => self.fading_memories_effect(caster, target, entry, i),
            SE_RAMPAGE => {
                if caster != 0 {
                    Box::pin(self.rampage_effect(caster, entry, i)).await;
                }
            }
            SE_AE_MELEE => self.ae_melee_effect(target, amount),
            SE_ADD_FACTION => self.add_faction_effect(caster, target, amount),
            SE_BIND_SIGHT => self.bind_sight_effect(caster, target),
            SE_MASS_GROUP_BUFF => self.mass_group_buff_effect(target),
            crate::spell_last::SE_EYE_OF_ZOMM => {
                Box::pin(self.eye_of_zomm_effect(caster, target, entry)).await;
            }
            crate::spell_last::SE_SUMMON_PC => {
                if caster != 0 {
                    self.summon_pc_effect(caster, target);
                }
            }
            crate::spell_last::SE_STOP_RAIN => self.stop_rain_effect(),
            crate::spell_last::SE_FLESH_TO_BONE => {
                Box::pin(self.flesh_to_bone_effect(target)).await;
            }
            crate::spell_last::SE_GROUP_FEAR_IMMUNITY => {
                if self.entity.clients.contains_key(&caster) {
                    self.group_fear_immunity_effect(caster, entry.formula.base_value[i]);
                }
            }
            pe::SE_WAKE_THE_DEAD | pe::SE_ARMY_OF_THE_DEAD => {
                let army = effect == pe::SE_ARMY_OF_THE_DEAD;
                Box::pin(self.wake_the_dead_effect(caster, entry, i, army)).await;
            }
            pe::SE_DOPPELGANGER => {
                Box::pin(self.doppelganger_effect(caster, target, entry, i)).await;
            }
            co::SE_LOCATE_CORPSE => {
                if self.entity.clients.contains_key(&target) {
                    self.locate_corpse(target);
                }
            }
            co::SE_SENSE_DEAD | co::SE_SENSE_SUMMONED | co::SE_SENSE_ANIMALS => {
                self.sense_effect(target, effect)
            }
            co::SE_SENTINEL => self.sentinel_effect(caster, target),
            co::SE_SUMMON_CORPSE => {
                Box::pin(self.summon_corpse_effect(caster, target, amount)).await;
            }
            co::SE_SUMMON_CORPSE_ZONE => {
                Box::pin(self.summon_corpse_zone_effect(caster, target)).await;
            }
            co::SE_SUMMON_AND_RES_ALL_CORPSES => {
                if self.entity.clients.contains_key(&target) {
                    Box::pin(self.summon_and_rezz_all_corpses(target)).await;
                }
            }
            164..=166 => {
                Box::pin(self.ldon_spell_effect(caster, target, entry, effect)).await;
            }
            _ => {}
        }
    }

    /// `EntityList::AEAttack`: every attackable NPC within `distance` of the attacker gets `rounds` attack
    /// rounds (a client that is not a monk or ranger runs full `DoAttackRounds`); `hit_count` NPCs at most
    /// (0 = no limit).
    pub(crate) async fn ae_attack(
        &mut self,
        attacker: u16,
        distance: f32,
        slot: i32,
        hit_count: i32,
        from_spell: bool,
        rounds: i32,
    ) {
        // `IsFromSpell`: a spell's attack may be made while the attacker casts (`Mob::Attack`, attack.cpp:1578); a nested one keeps the
        // outer flag when it is done
        let was = self
            .entity
            .clients
            .get_mut(&attacker)
            .map(|c| std::mem::replace(&mut c.combat.attack_from_spell, from_spell));
        self.ae_attack_rounds(attacker, distance, slot, hit_count, rounds)
            .await;
        if let (Some(was), Some(c)) = (was, self.entity.clients.get_mut(&attacker)) {
            c.combat.attack_from_spell = was;
        }
    }

    async fn ae_attack_rounds(
        &mut self,
        attacker: u16,
        distance: f32,
        slot: i32,
        hit_count: i32,
        rounds: i32,
    ) {
        let Some(me) = self.combat_body(attacker) else {
            return;
        };
        let victims: Vec<u16> = self
            .entity
            .npcs
            .keys()
            .copied()
            .filter(|&n| {
                n != attacker
                    && self.attack_allowed(attacker, n)
                    && self.combat_body(n).is_some_and(|b| {
                        (0..3).map(|k| (me.pos[k] - b.pos[k]).powi(2)).sum::<f32>()
                            <= distance * distance
                    })
            })
            .collect();
        let mut hits = 0;
        for t in victims {
            for _ in 0..rounds {
                if !self.attackable_target(t) || !self.fighter_alive(attacker) {
                    break;
                }
                let plain = self.entity.clients.get(&attacker).is_none_or(|c| {
                    c.class_ == eq_formulas::mob::class::MONK
                        || c.class_ == eq_formulas::mob::class::RANGER
                });
                if plain {
                    Box::pin(self.melee_swing(attacker, t, slot)).await;
                } else if let Some(c) = self.entity.clients.get(&attacker) {
                    let mut m =
                        Box::new(crate::combat::client_mob(c, &self.combat_data, &self.rules));
                    let against = self.skill_target(t);
                    Box::pin(self.client_attack_rounds_hand(attacker, t, &mut m, &against, slot))
                        .await;
                }
            }
            hits += 1;
            if hit_count != 0 && hits >= hit_count {
                return;
            }
        }
    }

    /// SE_Rampage: an area attack at once (range 40 or the spell's `aoe_range`, `base` rounds, at most
    /// `limit` targets).
    pub(crate) async fn rampage_effect(&mut self, caster: u16, entry: &SpellData, i: usize) {
        let range = if entry.aoe_range != 0.0 {
            entry.aoe_range
        } else {
            40.0
        };
        let rounds = entry.formula.base_value[i];
        let hits = entry.limit_value[i];
        Box::pin(self.ae_attack(caster, range, SLOT_PRIMARY, hits, true, rounds)).await;
    }

    /// (Mob::AddFactionBonus: `combat.alliance` is current_alliance_faction / current_alliance_mod)
    /// SE_AddFaction: an alliance spell on an NPC (not a pet) with a primary faction gives the caster that
    /// faction's bonus (one alliance at a time).
    pub(crate) fn add_faction_effect(&mut self, caster: u16, target: u16, value: i64) {
        let faction = self.primary_faction_of(target);
        let pet = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.pet.is_some());
        if faction > 0
            && !pet
            && let Some(c) = self.entity.clients.get_mut(&caster)
        {
            c.combat.alliance = (faction, value as i32);
        }
    }

    /// SE_BindSight: a client caster sees through the mob the spell landed on.
    pub(crate) fn bind_sight_effect(&mut self, caster: u16, target: u16) {
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.combat.bind_sight = Some(target);
        }
    }

    /// SE_MassGroupBuff: the next group buff the target casts hits everyone in range (for twice the mana).
    pub(crate) fn mass_group_buff_effect(&mut self, target: u16) {
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.combat.mgb = true;
            c.message_string(271, 113); // Chat::Disciplines, MGB_STRING
        }
    }

    /// `EntityList::MassGroupBuff` with the caster as the center: the clients and the pets of clients within the
    /// spell's area range of the caster (a detrimental spell reaches nobody).
    pub(crate) fn mass_group_buff_targets(&mut self, caster: u16, spell: &SpellData) -> Vec<u16> {
        if spell.formula.detrimental {
            return vec![caster];
        }
        let range = self.caster_aoe_range(caster, spell);
        let Some(me) = self.combat_body(caster) else {
            return vec![caster];
        };
        let mut out = vec![caster];
        let near = |id: u16| {
            self.combat_body(id).is_some_and(|b| {
                (0..3).map(|k| (me.pos[k] - b.pos[k]).powi(2)).sum::<f32>() <= range * range
            })
        };
        out.extend(
            self.entity
                .clients
                .keys()
                .copied()
                .filter(|&c| c != caster && near(c)),
        );
        out.extend(
            self.entity
                .npcs
                .iter()
                .filter(|(_, n)| {
                    n.pet
                        .as_ref()
                        .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
                })
                .map(|(&id, _)| id)
                .filter(|&id| near(id)),
        );
        out
    }

    /// `Mob::GetSkillReuseTime`: the seconds SE_ReduceSkillTimer (227) takes off the reuse time of `skill`: the
    /// best buff and the best worn effect (each one of the effects whose limit names the skill), and the
    /// AAs' values added.
    pub(crate) fn skill_reuse_time(&self, id: u16, skill: usize) -> i32 {
        let skill = skill as i32;
        let mut best = 0;
        let mut take = |v: i32| {
            if best < v {
                best = v;
            }
        };
        if let Some(m) = self.entity.mob_ref(id) {
            for b in m.buffs.slots.iter().flatten() {
                let Some(sd) = self.spells.get(b.row.spell_id) else {
                    continue;
                };
                for i in 0..sd.formula.effect_id.len() {
                    if sd.formula.effect_id[i] == SE_REDUCE_SKILL_TIMER
                        && sd.limit_value[i] == skill
                    {
                        take(sd.formula.base_value[i]);
                    }
                }
            }
        }
        let mut worn = 0;
        if let Some(c) = self.entity.clients.get(&id) {
            for fx in &c.vitals.worn_fx {
                if fx.id == SE_REDUCE_SKILL_TIMER && fx.limit == skill && worn < fx.value {
                    worn = fx.value;
                }
            }
        }
        let aa = match (self.entity.clients.get(&id), self.zone.as_ref()) {
            (Some(c), Some(z)) => {
                c.aa.ranks
                    .iter()
                    .filter_map(|(&aa, &(points, _))| z.aa.ability_and_rank(aa, points as i32))
                    .flat_map(|(_, r)| r.effects.iter())
                    .filter(|e| e.effect_id == SE_REDUCE_SKILL_TIMER && e.limit_value == skill)
                    .map(|e| e.base_value)
                    .sum()
            }
            _ => 0,
        };
        best + worn + aa
    }

    /// SE_AEMelee: the client rampages with every auto attack round for `value x 10` seconds.
    pub(crate) fn ae_melee_effect(&mut self, target: u16, value: i64) {
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.combat
                .aa_rampage
                .start((value * 10 * 1000).clamp(0, i64::from(i32::MAX)) as i32);
        }
    }

    fn hated_by_count(&self, id: u16) -> usize {
        self.entity
            .npcs
            .values()
            .filter(|n| n.combat.hate.contains(id))
            .count()
    }

    /// `EntityList::RemoveFromTargetsFadingMemories` / `RemoveFromTargets`: the NPCs (of level `max_level` and
    /// under when it is not 0, never the memory fade immune ones) drop `who` from their hate and rampage lists.
    pub(crate) fn remove_from_targets(&mut self, who: u16, max_level: i64, fading: bool) {
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for nid in ids {
            let Some(n) = self.entity.npcs.get_mut(&nid) else {
                continue;
            };
            if fading
                && ((max_level != 0 && i64::from(n.level) > max_level)
                    || n.ai.special[MEMORY_FADE_IMMUNITY] != 0)
            {
                continue;
            }
            let had = n.combat.hate.contains(who) || n.combat.feign_memory.contains(&who);
            n.combat.hate.remove(who);
            n.combat.rampage.retain(|&r| r != who);
            if n.combat.target == Some(who) {
                n.combat.target = n.combat.hate.target();
                n.try_depop_target_locked();
            }
            if had {
                self.client_remove_xtarget(who, nid);
            }
        }
        // `m->RemoveFromHateList(mob)` runs for every mob of the list, clients included: `Mob::RemoveFromHateList`
        // moves a mob whose target is `who` to its most hated mob, which for a client (no hate list) is nobody
        let cids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for cid in cids {
            let Some(c) = self.entity.clients.get_mut(&cid) else {
                continue;
            };
            if fading && max_level != 0 && i64::from(c.level) > max_level {
                continue;
            }
            if c.combat.target == Some(who) {
                c.combat.target = None;
                // Mob::SetTarget(nullptr): the raid's assist target follows, and no OP_TargetHoTT goes to the client itself
                // (only a target change it asked for does, or its target's own change: EntityList::UpdateHoTT); the HoTT
                // the client holds is forgotten so the per-tick refresh_hott does not send it a cleared one either
                c.hott = None;
                self.raid_target_changed(cid);
            }
        }
    }

    /// SE_FadingMemories: on a roll of `base` percent the target drops out of every hate list and turns
    /// invisible.
    pub(crate) fn fading_memories_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        i: usize,
    ) {
        let (base, limit, max) = (
            i64::from(entry.formula.base_value[i]),
            i64::from(entry.limit_value[i]),
            i64::from(entry.formula.max_value[i]),
        );
        let mut max_level = 0;
        if self.rules.b("Spells:UseFadingMemoriesMaxLevel") {
            let level = self
                .entity
                .mob_ref(target)
                .map_or(0, |m| i64::from(m.level));
            if limit != 0 {
                max_level = limit;
            } else if max != 0 {
                max_level = if max >= 1000 { 1000 - max } else { level + max };
            }
        }
        if !self.roll_percent(base) {
            return;
        }
        if self.entity.clients.contains_key(&target) {
            let pre = self.hated_by_count(target);
            self.remove_from_targets(target, max_level, true);
            self.clear_zone_feign_aggro(target);
            // ShroudofStealth (SE 256): the escape leaves the client improved hidden
            if self.bonus_sum_limit(target, 256, None) != 0
                && let Some(c) = self.entity.clients.get_mut(&target)
            {
                c.combat.improved_hidden = true;
                c.combat.hidden = true;
            }
            self.set_invisible_plain(target);
            let post = self.hated_by_count(target);
            if self.rules.b("Spells:UseFadingMemoriesMaxLevel") {
                let msg = if pre == post {
                    Some("You failed to escape from all your opponents.")
                } else if post != 0 {
                    Some("You failed to escape from combat but you evade some of your opponents.")
                } else {
                    None
                };
                if let Some(m) = msg {
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.message(SPELL_FAILURE, m);
                    }
                    return;
                }
            }
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_SKILLS, ESCAPE);
            }
        } else {
            self.remove_from_targets(caster, 0, false);
            self.set_invisible_plain(target);
        }
    }

    /// `Client::Escape` (Lua `Client:Escape`): out of every hate list, invisible, "You escape from combat".
    pub(crate) fn client_escape(&mut self, id: u16) {
        self.remove_from_targets(id, 0, false);
        self.set_invisible_plain(id);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(CHAT_SKILLS, ESCAPE);
        }
    }

    /// `SetInvisible(Invisibility::Invisible)`: the permanent (non-buff) invisibility, sent to the clients.
    pub(crate) fn set_invisible_plain(&mut self, id: u16) {
        if let Some(m) = self.entity.mob_mut(id) {
            m.nobuff_invisible = 1;
        }
        self.calc_invisible_levels(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    async fn land(s: &mut Server, caster: u16, target: u16, sp: &SpellData) {
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, sp).await;
    }

    /// SE_FadingMemories with Shroud of Stealth leaves the client improved hidden.
    #[tokio::test]
    async fn fading_memories_with_a_shroud_improves_the_hide() {
        let (mut s, caster, _) = zone_fixture();
        let sp = spell(921, SE_FADING_MEMORIES, 100, 0, false);
        land(&mut s, caster, caster, &sp).await;
        assert!(!s.entity.clients[&caster].combat.improved_hidden);
        let mut shroud = spell(922, 256, 1, 100, false);
        shroud.formula.effect_id[1] = SE_FADING_MEMORIES;
        shroud.formula.base_value[1] = 100;
        s.spells.insert_for_test(shroud.clone());
        land(&mut s, caster, caster, &shroud).await;
        assert!(s.entity.clients[&caster].combat.improved_hidden);
    }

    /// SE_AEMelee starts the Rampage timer (value x 10 seconds); the client melee tick reads it.
    #[tokio::test]
    async fn ae_melee_starts_the_rampage_timer() {
        let (mut s, caster, _) = zone_fixture();
        let sp = spell(920, SE_AE_MELEE, 3, 0, false);
        assert!(!s.entity.clients[&caster].combat.aa_rampage.is_active());
        land(&mut s, caster, caster, &sp).await;
        assert!(
            s.entity
                .clients
                .get_mut(&caster)
                .unwrap()
                .combat
                .aa_rampage
                .active()
        );
    }

    /// SE_Rampage attacks the NPCs around the caster; one out of the range is left alone.
    #[tokio::test]
    async fn rampage_attacks_the_npcs_in_range() {
        let (mut s, caster, near) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&near).unwrap().position = [5.0, 5.0, 0.0, 0.0];
        let far = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [500.0, 500.0, 0.0, 0.0],
            None,
        ));
        let sp = spell(921, SE_RAMPAGE, 3, 0, true);
        land(&mut s, caster, near, &sp).await;
        let touched = |s: &Server, n: u16| {
            let n = &s.entity.npcs[&n];
            n.combat.hate.contains(caster) || n.current_hp < 100
        };
        assert!(touched(&s, near));
        assert!(!touched(&s, far));
    }

    /// `EntityList::AEAttack` skips a horse (`IsHorse`, here through `attack_allowed`): a rampage next to a
    /// mount leaves it alone.
    #[tokio::test]
    async fn rampage_skips_a_horse() {
        let (mut s, caster, near) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        let n = s.entity.npcs.get_mut(&near).unwrap();
        n.position = [5.0, 5.0, 0.0, 0.0];
        n.is_horse = true;
        let sp = spell(921, SE_RAMPAGE, 3, 0, true);
        land(&mut s, caster, caster, &sp).await;
        let n = &s.entity.npcs[&near];
        assert!(!n.combat.hate.contains(caster));
        assert_eq!(n.current_hp, n.max_hp);
    }

    /// SE_FadingMemories (a certain roll): every NPC forgets the caster and the caster turns invisible.
    #[tokio::test]
    async fn fading_memories_drops_the_hate_and_hides() {
        let (mut s, caster, npc) = zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.hate.add(caster, 100, 0);
        n.combat.target = Some(caster);
        let sp = spell(922, SE_FADING_MEMORIES, 100, 0, false);
        land(&mut s, caster, caster, &sp).await;
        assert!(!s.entity.npcs[&npc].combat.hate.contains(caster));
        assert_eq!(s.entity.npcs[&npc].combat.target, None);
        assert_eq!(s.entity.mob_ref(caster).unwrap().invisible, 1);
        // a spell with no chance does nothing
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(caster, 100, 0);
        let none = spell(923, SE_FADING_MEMORIES, 0, 0, false);
        land(&mut s, caster, caster, &none).await;
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
    }

    /// `EntityList::RemoveFromTargets(this)` (a hidden GM, a successful feign or escape): a client that had the mob
    /// targeted has no target any more, whoever the mob is.
    #[test]
    fn a_player_loses_the_target_that_was_removed_from_the_targets() {
        let (mut s, caster, _npc) = zone_fixture();
        let other = s.entity.add_client(crate::client::Client::new(
            "127.0.0.1:0".parse().unwrap(),
            0,
            &s.rules,
        ));
        s.entity.clients.get_mut(&other).unwrap().combat.target = Some(caster);
        s.entity.clients.get_mut(&caster).unwrap().combat.target = Some(other);
        s.entity.clients.get_mut(&other).unwrap().hott = Some(other);
        s.entity.clients.get_mut(&other).unwrap().outbox.clear();
        s.remove_from_targets(caster, 0, false);
        s.refresh_hott(other);
        assert_eq!(s.entity.clients[&other].combat.target, None);
        // the server clearing a target does not send the client a HoTT (the mouse and /target commands do)
        assert!(
            !s.entity.clients[&other]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_TargetHoTT)
        );
        // the one who hid keeps looking at the other
        assert_eq!(s.entity.clients[&caster].combat.target, Some(other));
    }

    /// `Mob::~Mob` -> `EntityList::RemoveFromTargets` -> `SetTarget(nullptr)`: a mob that despawns while a client has it targeted sends
    /// that client no OP_TargetHoTT, now or on the next tick. Before, the HoTT the client held stayed set and `refresh_hott` sent it
    /// a cleared one (and updated its TargetsTarget extended target slot).
    #[test]
    fn a_despawning_mob_that_was_targeted_sends_no_hott() {
        let (mut s, caster, npc) = zone_fixture();
        let other = s.entity.add_client(crate::client::Client::new(
            "127.0.0.1:0".parse().unwrap(),
            0,
            &s.rules,
        ));
        // `other` targets the NPC, which targets `caster`: `other` holds that as its HoTT
        s.entity.clients.get_mut(&other).unwrap().combat.target = Some(npc);
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
        s.entity.clients.get_mut(&other).unwrap().hott = Some(caster);
        s.entity.clients.get_mut(&other).unwrap().outbox.clear();
        s.clear_combat_target(npc);
        s.refresh_hott(other);
        let c = &s.entity.clients[&other];
        assert_eq!(c.combat.target, None);
        assert_eq!(c.hott, None);
        assert!(
            !c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_TargetHoTT),
            "no OP_TargetHoTT"
        );
    }

    /// SE_AddFaction gives the caster the alliance bonus for the NPC's primary faction, which the faction level
    /// of that faction (and no other) then carries.
    #[test]
    fn the_alliance_bonus_adds_to_its_faction_only() {
        let (mut s, caster, _) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().combat.alliance = (5, 100);
        let c = &s.entity.clients[&caster];
        assert_eq!(
            crate::faction::client_faction_mob(c, 5, false).faction_bonus,
            100
        );
        assert_eq!(
            crate::faction::client_faction_mob(c, 6, false).faction_bonus,
            0
        );
        // an NPC with no primary faction gives nothing
        let npc = *s.entity.npcs.keys().next().unwrap();
        s.entity.clients.get_mut(&caster).unwrap().combat.alliance = (0, 0);
        s.add_faction_effect(caster, npc, 50);
        assert_eq!(s.entity.clients[&caster].combat.alliance, (0, 0));
    }

    /// SE_BindSight points the caster at the mob; the fade lets go.
    #[tokio::test]
    async fn bind_sight_binds_and_fades() {
        let (mut s, caster, npc) = zone_fixture();
        let sp = spell(924, SE_BIND_SIGHT, 0, 0, false);
        land(&mut s, caster, npc, &sp).await;
        assert_eq!(s.entity.clients[&caster].combat.bind_sight, Some(npc));
        s.rest_effects_faded(caster, &sp);
        assert_eq!(s.entity.clients[&caster].combat.bind_sight, None);
    }

    /// SE_ReduceSkillTimer (limit: the skill) takes seconds off that skill's reuse time, the best buff wins; and
    /// SE_MassGroupBuff sets the flag the next group buff reads.
    #[tokio::test]
    async fn reuse_reduction_and_mass_group_buff() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, caster, _) = zone_fixture();
        assert_eq!(s.skill_reuse_time(caster, 29), 0);
        // buffs in slots (a stacking rule would replace one with the other)
        for (slot, (id, value, skill)) in [(930u16, 3, 29), (931, 5, 29), (932, 9, 8)]
            .into_iter()
            .enumerate()
        {
            let mut sp = spell(id, SE_REDUCE_SKILL_TIMER, value, 50, false);
            sp.limit_value[0] = skill;
            s.spells.insert_for_test(sp);
            let buffs = s.buffs_mut(caster).unwrap();
            while buffs.slots.len() <= slot {
                buffs.slots.push(None);
            }
            buffs.slots[slot] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: id,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        assert_eq!(s.skill_reuse_time(caster, 29), 5);
        assert_eq!(s.skill_reuse_time(caster, 8), 9);
        assert_eq!(s.skill_reuse_time(caster, 7), 0);
        let mgb = spell(933, SE_MASS_GROUP_BUFF, 1, 0, false);
        land(&mut s, caster, caster, &mgb).await;
        assert!(s.entity.clients[&caster].combat.mgb);
        let mut group = spell(934, 0, 10, 0, false);
        group.can_mgb = true;
        group.aoe_range = 50.0;
        let t = s.mass_group_buff_targets(caster, &group);
        assert_eq!(t, vec![caster], "nobody else around");
    }
}
