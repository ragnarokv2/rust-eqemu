//! The spell side of the merc AI (zone/merc.cpp): the spell lists by type and effect, the `GetBestMercSpellFor*`
//! pickers, the recast timers, `AIDoSpellCast`, `AICastSpell`, `UseDiscipline`, `AI_EngagedCastCheck`,
//! `AI_IdleCastCheck` and `EntityList::Merc_AICheckCloseBeneficialSpells`. `id` is the merc's entity id.
//!
//! shortcut: the cast starts like an NPC's spell (`Cast::npc`, the NPC cast finish); the checks of `Mob::CastSpell`
//! are those of the NPC path (`caster_requirement_fails`, `target_restriction_fails`, silence). The cast time,
//! the mana cost and the range take the merc's focus effects (`Merc::GetFocusEffect`).

//! The upstream functions and where they are here: `Merc::GetBestMercSpellForVeryFastHeal` (`merc_best_very_fast_heal`),
//! `Merc::GetBestMercSpellForFastHeal` (`merc_best_fast_heal`), `Merc::GetBestMercSpellForHealOverTime`
//! (`merc_best_heal_over_time`), `Merc::GetBestMercSpellForPercentageHeal` (`merc_best_percentage_heal`),
//! `Merc::GetBestMercSpellForRegularSingleTargetHeal` (`merc_best_regular_single_target_heal`),
//! `Merc::GetFirstMercSpellForSingleTargetHeal` (`merc_first_single_target_heal`), `Merc::GetBestMercSpellForGroupHeal`
//! (`merc_best_group_heal`), `Merc::GetBestMercSpellForGroupHealOverTime` (`merc_best_group_heal_over_time`),
//! `Merc::GetBestMercSpellForGroupCompleteHeal` (`merc_best_group_complete_heal`), `Merc::GetBestMercSpellForAETaunt`
//! (`merc_best_ae_taunt`), `Merc::GetBestMercSpellForTaunt` (`merc_best_taunt`), `Merc::GetBestMercSpellForHate`
//! (`merc_best_hate`), `Merc::GetBestMercSpellForStun` (`merc_best_stun`), `Merc::GetBestMercSpellForAENuke`
//! (`merc_best_ae_nuke`), `Merc::GetBestMercSpellForTargetedAENuke`, `Merc::GetBestMercSpellForPBAENuke` and
//! `Merc::GetBestMercSpellForAERainNuke` (`merc_best_ae_nuke_kind`), `Merc::GetBestMercSpellForNuke`
//! (`merc_best_nuke`), `Merc::GetBestMercSpellForNukeByTargetResists` (`merc_best_nuke_by_resists`),
//! `Merc::CheckAENuke` (`merc_check_ae_nuke`).
//!
use crate::Server;
use crate::merc::MercSpell;
use crate::merc_ai::{
    CASTERDPS, HEALER, MELEEDPS, MERC_AI_SPELL_RANGE, TANK, TIMER_DISCIPLINE, TIMER_SPELL,
    ae_nuke_initial_chance, ae_nuke_min_targets, chance_to_cast, check_stance, spell_type as st,
};
use crate::spell_targets::st as target;
use crate::timer::current_time64;

const SE_CURRENT_HP: i32 = 0;
const SE_STUN: i32 = 21;
const SE_DISEASE_COUNTER: i32 = 35;
const SE_POISON_COUNTER: i32 = 36;
const SE_INSTANT_HATE: i32 = 92;
const SE_HEAL_OVER_TIME: i32 = 100;
const SE_COMPLETE_HEAL: i32 = 101;
const SE_CURSE_COUNTER: i32 = 116;
const SE_INCREASE_SPELL_HASTE: i32 = 127;
const SE_DISPEL_DETRIMENTAL: i32 = 154;
const SE_TAUNT: i32 = 199;
const SE_CORRUPTION_COUNTER: i32 = 369;
/// `SpellRaces`/`ResistTypes`: `RESIST_MAGIC`, `RESIST_FIRE`, `RESIST_COLD`
const RESIST_MAGIC: i32 = 1;
const RESIST_FIRE: i32 = 2;
const RESIST_COLD: i32 = 3;
/// `SkillBackstab`
const SKILL_BACKSTAB: i32 = 8;
/// `Class::Necromancer`, `Class::Shaman`
const NECROMANCER: u8 = 11;
const SHAMAN: u8 = 10;

impl Server {
    /// `zone->random.Roll(required)`: `Int(0, 99) < required`.
    pub(crate) fn merc_roll(&mut self, required: i32) -> bool {
        self.zone
            .as_mut()
            .is_some_and(|z| z.spawns.random.int(0, 99) < required)
    }

    /// `Merc::GetStance()`
    pub(crate) fn merc_stance_of(&self, id: u16) -> u32 {
        self.entity
            .npcs
            .get(&id)
            .and_then(|n| n.merc.as_deref())
            .map_or(0, |m| m.stance)
    }

    /// `AI_HasSpells()`
    pub(crate) fn merc_has_spells(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .and_then(|n| n.merc.as_deref())
            .is_some_and(|m| !m.spells.is_empty())
    }

    /// The merc's spells from the end of its list (the lowest slot first) that are valid spells and for its
    /// stance and pass `f`: the loop head of every `GetMercSpells*`.
    fn merc_spell_list(&self, id: u16, f: impl Fn(&MercSpell) -> bool) -> Vec<MercSpell> {
        let Some(m) = self.entity.npcs.get(&id).and_then(|n| n.merc.as_deref()) else {
            return vec![];
        };
        if m.spells.is_empty() {
            return vec![];
        }
        m.spells
            .iter()
            .rev()
            .filter(|s| self.spells.is_valid(u32::from(s.spell_id)))
            .filter(|s| f(s))
            .filter(|s| check_stance(s.stance, m.stance))
            .copied()
            .collect()
    }

    fn spell_has_effect(&self, spell_id: u16, effect: i32) -> bool {
        self.spells
            .get(spell_id)
            .is_some_and(|s| s.formula.effect_id.contains(&effect))
    }

    /// `Merc::GetMercSpellsBySpellType`
    pub(crate) fn merc_spells_by_type(&self, id: u16, spell_type: u32) -> Vec<MercSpell> {
        self.merc_spell_list(id, |s| s.kind & spell_type != 0)
    }

    /// `Merc::GetFirstMercSpellBySpellType`: the first of the type that is ready.
    pub(crate) fn merc_first_spell_by_type(&self, id: u16, spell_type: u32) -> Option<MercSpell> {
        self.merc_spell_list(id, |s| s.kind & spell_type != 0)
            .into_iter()
            .find(|s| self.merc_recast_ok(id, s.spell_id))
    }

    /// `Merc::GetMercSpellBySpellID`
    pub(crate) fn merc_spell_by_id(&self, id: u16, spell_id: u16) -> Option<MercSpell> {
        self.merc_spell_list(id, |s| s.spell_id == spell_id)
            .into_iter()
            .next()
    }

    /// `Merc::GetMercSpellsForSpellEffect`
    pub(crate) fn merc_spells_for_effect(&self, id: u16, effect: i32) -> Vec<MercSpell> {
        self.merc_spell_list(id, |s| self.spell_has_effect(s.spell_id, effect))
    }

    /// `Merc::GetMercSpellsForSpellEffectAndTargetType`
    #[allow(dead_code)] // ported with its siblings; upstream's AI never calls it
    pub(crate) fn merc_spells_for_effect_and_target_type(
        &self,
        id: u16,
        effect: i32,
        target_type: i32,
    ) -> Vec<MercSpell> {
        self.merc_spell_list(id, |s| {
            self.spell_has_effect(s.spell_id, effect)
                && self
                    .spells
                    .get(s.spell_id)
                    .is_some_and(|sp| sp.formula.target_type == target_type)
        })
    }

    /// `Merc::CheckSpellRecastTimers`: the merc's entry for the spell is ready and so is the timer the spell shares.
    pub(crate) fn merc_recast_ok(&self, id: u16, spell_id: u16) -> bool {
        let now = current_time64();
        let Some(ms) = self.merc_spell_by_id(id, spell_id) else {
            return false;
        };
        let Some(m) = self.entity.npcs.get(&id).and_then(|n| n.merc.as_deref()) else {
            return false;
        };
        let timer = self
            .spells
            .get(spell_id)
            .map_or(0, |s| s.extra.ints.endur_timer_index as u16);
        // `time_cancast < GetCurrentTime()` and the timer's time (an int32 compared as unsigned in the C++)
        ms.time_cancast < now && m.ai.timer_time(timer) < now
    }

    /// `Merc::CheckDisciplineRecastTimers`
    fn merc_discipline_recast_ok(&self, id: u16, spell_id: u16, timer_id: u16) -> bool {
        let now = current_time64();
        let Some(ms) = self.merc_spell_by_id(id, spell_id) else {
            return false;
        };
        let Some(m) = self.entity.npcs.get(&id).and_then(|n| n.merc.as_deref()) else {
            return false;
        };
        ms.time_cancast < now && !(timer_id > 0 && m.ai.timer_time(timer_id) >= now)
    }

    /// `Merc::SetSpellTimeCanCast`
    fn merc_set_spell_time_can_cast(&mut self, id: u16, spell_id: u16, delay: u32) {
        let now = current_time64();
        if let Some(m) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.merc.as_deref_mut())
        {
            for s in m.spells.iter_mut().filter(|s| s.spell_id == spell_id) {
                s.time_cancast = now.wrapping_add(u64::from(delay));
            }
        }
    }

    fn merc_spell_is(&self, name: &str, id: u16) -> bool {
        self.bot_spell_is(name, id)
    }

    /// The first spell of `list` ready to cast for which `pred` holds (`Get BestMercSpellFor*` heals, taunts, ...).
    fn merc_first_ready(
        &self,
        id: u16,
        list: Vec<MercSpell>,
        pred: impl Fn(&Self, u16) -> bool,
    ) -> Option<MercSpell> {
        list.into_iter()
            .find(|s| pred(self, s.spell_id) && self.merc_recast_ok(id, s.spell_id))
    }

    pub(crate) fn merc_best_very_fast_heal(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_CURRENT_HP);
        self.merc_first_ready(id, l, |s, sp| {
            s.merc_spell_is("is_very_fast_heal_spell", sp)
        })
    }

    pub(crate) fn merc_best_fast_heal(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_CURRENT_HP);
        self.merc_first_ready(id, l, |s, sp| s.merc_spell_is("is_fast_heal_spell", sp))
    }

    /// `GetBestMercSpellForHealOverTime` and `...GroupHealOverTime`: the first spell the predicate accepts ends the
    /// search, ready or not.
    fn merc_best_hot(&self, id: u16, pred: &str) -> Option<MercSpell> {
        for s in self.merc_spells_for_effect(id, SE_HEAL_OVER_TIME) {
            if self.merc_spell_is(pred, s.spell_id) {
                if s.spell_id == 0 {
                    continue;
                }
                return self.merc_recast_ok(id, s.spell_id).then_some(s);
            }
        }
        None
    }

    pub(crate) fn merc_best_heal_over_time(&self, id: u16) -> Option<MercSpell> {
        self.merc_best_hot(id, "is_heal_over_time_spell")
    }

    #[allow(dead_code)] // ported with its siblings; upstream's AI never calls it
    pub(crate) fn merc_best_group_heal_over_time(&self, id: u16) -> Option<MercSpell> {
        self.merc_best_hot(id, "is_group_heal_over_time_spell")
    }

    pub(crate) fn merc_best_percentage_heal(&self, id: u16) -> Option<MercSpell> {
        if !self.merc_has_spells(id) {
            return None;
        }
        let l = self.merc_spells_for_effect(id, SE_CURRENT_HP);
        self.merc_first_ready(id, l, |s, sp| s.merc_spell_is("is_complete_heal_spell", sp))
    }

    pub(crate) fn merc_best_regular_single_target_heal(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_CURRENT_HP);
        self.merc_first_ready(id, l, |s, sp| {
            s.merc_spell_is("is_regular_single_target_heal_spell", sp)
        })
    }

    /// `GetFirstMercSpellForSingleTargetHeal`
    #[allow(dead_code)] // ported with its siblings; upstream's AI never calls it
    pub(crate) fn merc_first_single_target_heal(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_CURRENT_HP);
        self.merc_first_ready(id, l, |s, sp| {
            s.merc_spell_is("is_regular_single_target_heal_spell", sp)
                || s.merc_spell_is("is_fast_heal_spell", sp)
        })
    }

    pub(crate) fn merc_best_group_heal(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_CURRENT_HP);
        self.merc_first_ready(id, l, |s, sp| {
            s.merc_spell_is("is_regular_group_heal_spell", sp)
        })
    }

    #[allow(dead_code)] // ported with its siblings; upstream's AI never calls it
    pub(crate) fn merc_best_group_complete_heal(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_COMPLETE_HEAL);
        self.merc_first_ready(id, l, |s, sp| {
            s.merc_spell_is("is_group_complete_heal_spell", sp)
        })
    }

    fn merc_target_type_is(&self, spell_id: u16, types: &[i32]) -> bool {
        self.spells
            .get(spell_id)
            .is_some_and(|s| types.contains(&s.formula.target_type))
    }

    pub(crate) fn merc_best_ae_taunt(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_TAUNT);
        self.merc_first_ready(id, l, |s, sp| {
            s.merc_target_type_is(
                sp,
                &[target::AE_CASTER, target::AE_TARGET, target::UNDEAD_AE],
            )
        })
    }

    pub(crate) fn merc_best_taunt(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_TAUNT);
        self.merc_first_ready(id, l, |s, sp| s.merc_target_type_is(sp, &[target::TARGET]))
    }

    pub(crate) fn merc_best_hate(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_INSTANT_HATE);
        self.merc_first_ready(id, l, |_, _| true)
    }

    pub(crate) fn merc_best_stun(&self, id: u16) -> Option<MercSpell> {
        let l = self.merc_spells_for_effect(id, SE_STUN);
        self.merc_first_ready(id, l, |_, _| true)
    }

    /// `Mob::FindType(effect)` over the buffs of `tar`
    fn mob_find_type(&self, tar: u16, effect: i32) -> bool {
        self.entity.mob_ref(tar).is_some_and(|m| {
            m.buffs
                .slots
                .iter()
                .flatten()
                .any(|b| self.spell_has_effect(b.row.spell_id, effect))
        })
    }

    /// `Merc::GetNeedsCured` (zone/merc.cpp:3507)
    pub(crate) fn merc_needs_cured(&self, tar: u16) -> bool {
        const COUNTERS: [i32; 4] = [
            SE_POISON_COUNTER,
            SE_DISEASE_COUNTER,
            SE_CURSE_COUNTER,
            SE_CORRUPTION_COUNTER,
        ];
        if !COUNTERS.iter().any(|&e| self.mob_find_type(tar, e)) {
            return false;
        }
        let Some(m) = self.entity.mob_ref(tar) else {
            return false;
        };
        let mut with_counters = 0;
        for b in m.buffs.slots.iter().flatten() {
            let Some(sp) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            if COUNTERS
                .iter()
                .map(|&e| crate::spell_cures::counters_of(sp, e))
                .sum::<i32>()
                <= 0
            {
                continue;
            }
            with_counters += 1;
            // the first buff with counters may have too many to cure in the time it has left
            if with_counters == 1
                && (b.row.ticsremaining < 2
                    || b.row.counters == 0
                    || (b.row.ticsremaining.wrapping_mul(6) / b.row.counters as i32) < 2)
            {
                return false;
            }
        }
        true
    }

    /// `Merc::GetBestMercSpellForCure` (zone/merc.cpp:3042)
    pub(crate) fn merc_best_cure(&self, id: u16, tar: u16) -> Option<MercSpell> {
        let poisoned = self.mob_find_type(tar, SE_POISON_COUNTER);
        let diseased = self.mob_find_type(tar, SE_DISEASE_COUNTER);
        let cursed = self.mob_find_type(tar, SE_CURSE_COUNTER);
        let corrupted = self.mob_find_type(tar, SE_CORRUPTION_COUNTER);
        if !self.merc_has_spells(id) {
            return None;
        }
        let cures = self.merc_spells_by_type(id, st::CURE);
        let group = self.merc_group_ids(tar);
        let count = group.iter().filter(|&&m| self.merc_needs_cured(m)).count();
        let fits = |sp: u16| {
            (poisoned && self.spell_has_effect(sp, SE_POISON_COUNTER))
                || (diseased && self.spell_has_effect(sp, SE_DISEASE_COUNTER))
                || (cursed && self.spell_has_effect(sp, SE_CURSE_COUNTER))
                || (corrupted && self.spell_has_effect(sp, SE_CORRUPTION_COUNTER))
                || self.spell_has_effect(sp, SE_DISPEL_DETRIMENTAL)
        };
        // a group cure first when more than two need one
        if count > 2 {
            for s in &cures {
                if self
                    .spells
                    .get(s.spell_id)
                    .is_some_and(|sp| crate::quest_spell_preds::is_group(sp))
                    && self.merc_recast_ok(id, s.spell_id)
                    && fits(s.spell_id)
                {
                    return Some(*s);
                }
            }
        }
        cures
            .into_iter()
            .find(|s| self.merc_recast_ok(id, s.spell_id) && fits(s.spell_id))
    }

    /// The entity ids of the members of the group of `id`, in the group's order (itself included): the
    /// `members[]` of `GetGroup()`. Empty for a mob with no group.
    pub(crate) fn merc_group_ids(&self, id: u16) -> Vec<u16> {
        let Some(name) = self.mob_latin1_name(id) else {
            return vec![];
        };
        let Some(g) = self.groups.get_group_by_client_name(&name) else {
            return vec![];
        };
        g.members
            .iter()
            .filter_map(|m| {
                self.entity.by_name(m.name.as_bytes()).or_else(|| {
                    self.entity
                        .npcs
                        .iter()
                        .find(|(_, n)| {
                            (n.bot.is_some() || n.merc.is_some())
                                && n.mob.name.eq_ignore_ascii_case(m.name.as_bytes())
                        })
                        .map(|(&i, _)| i)
                })
            })
            .collect()
    }

    /// `CheckAENuke(caster, tar, spell_id, numTargets)`: the NPCs within the spell's area around `tar`; a mezzed
    /// one stops the search. (`numTargets`, whether the nuke is wanted.)
    fn merc_check_ae_nuke(&self, tar: u16, spell_id: u16) -> (u8, bool) {
        let (Some(t), Some(sp)) = (self.mob_pos(tar), self.spells.get(spell_id)) else {
            return (0, false);
        };
        let r2 = sp.aoe_range * sp.aoe_range;
        let mut n = 0u8;
        for npc in self.entity.npcs.values() {
            let d = (npc.position[0] - t[0]).powi(2) + (npc.position[1] - t[1]).powi(2);
            if d <= r2 {
                if npc.buffs.mezzed {
                    return (0, false);
                }
                n = n.wrapping_add(1);
            }
        }
        (n, n > 1)
    }

    /// `GetBestMercSpellForRainNuke`, `...PBAENuke` and `...TargetedAENuke` share their shape.
    fn merc_best_ae_nuke_kind(&mut self, id: u16, tar: u16, kind: AeKind) -> Option<MercSpell> {
        let stance = self.merc_stance_of(id);
        let (targeted, pb, rain) = ae_nuke_min_targets(stance);
        let list = self.merc_spells_by_type(id, st::NUKE);
        for s in list {
            let sp = s.spell_id;
            let rain_spell = self.merc_spell_is("is_ae_rain_nuke_spell", sp);
            let pb_spell = self.merc_spell_is("is_pbae_nuke_spell", sp);
            let ae_spell = self.merc_spell_is("is_ae_nuke_spell", sp);
            let (min, center) = match kind {
                AeKind::Rain => {
                    // the roll comes before the recast check
                    if !(rain_spell && self.merc_roll(50) && self.merc_recast_ok(id, sp)) {
                        continue;
                    }
                    (rain, tar)
                }
                AeKind::PointBlank => {
                    if !(pb_spell && self.merc_recast_ok(id, sp)) {
                        continue;
                    }
                    (pb, id)
                }
                AeKind::Targeted => {
                    if !(ae_spell && !rain_spell && !pb_spell && self.merc_recast_ok(id, sp)) {
                        continue;
                    }
                    (targeted, tar)
                }
            };
            let (num, wanted) = self.merc_check_ae_nuke(center, sp);
            if wanted && num >= min {
                // Rain has no roll left; the others roll now
                if kind == AeKind::Rain || self.merc_roll(50) {
                    return Some(s);
                }
            }
            return None;
        }
        None
    }

    /// `GetBestMercSpellForAENuke` (zone/merc.cpp:3195)
    pub(crate) fn merc_best_ae_nuke(&mut self, id: u16, tar: u16) -> Option<MercSpell> {
        let initial = ae_nuke_initial_chance(self.merc_stance_of(id));
        if !self.merc_roll(initial) {
            return None;
        }
        let mut r = self.merc_best_ae_nuke_kind(id, tar, AeKind::Rain);
        if r.is_none() && self.merc_roll(75) {
            r = self.merc_best_ae_nuke_kind(id, tar, AeKind::PointBlank);
            if r.is_none() && self.merc_roll(75) {
                r = self.merc_best_ae_nuke_kind(id, tar, AeKind::Targeted);
            }
        }
        r
    }

    /// `GetBestMercSpellForNuke`: a pure nuke that is not an area one, each with a 50% roll.
    pub(crate) fn merc_best_nuke(&mut self, id: u16) -> Option<MercSpell> {
        // each candidate rolls its own 50 percent before the recast check, in list order
        self.merc_spells_by_type(id, st::NUKE)
            .into_iter()
            .find(|s| {
                self.merc_spell_is("is_pure_nuke_spell", s.spell_id)
                    && !self.merc_spell_is("is_ae_nuke_spell", s.spell_id)
                    && self.merc_roll(50)
                    && self.merc_recast_ok(id, s.spell_id)
            })
    }

    /// `GetBestMercSpellForNukeByTargetResists` (zone/merc.cpp:3440)
    pub(crate) fn merc_best_nuke_by_resists(&self, id: u16, target: u16) -> Option<MercSpell> {
        const LURE: i32 = -100;
        const MAX_RESIST: i32 = 300;
        let m = self.spell_mob(target)?;
        let (mr, fr, cr) = (m.mr, m.fr, m.cr);
        let lure = mr > MAX_RESIST && cr > MAX_RESIST && fr > MAX_RESIST;
        for s in self.merc_spells_by_type(id, st::NUKE) {
            let Some(sp) = self.spells.get(s.spell_id) else {
                continue;
            };
            if !(self.merc_spell_is("is_pure_nuke_spell", s.spell_id)
                && !self.merc_spell_is("is_ae_nuke_spell", s.spell_id)
                && self.merc_recast_ok(id, s.spell_id))
            {
                continue;
            }
            let diff = i32::from(sp.formula.resist_difficulty);
            let rt = sp.formula.resist_type;
            let selected = if lure && diff < LURE {
                true
            } else {
                ((mr < cr || mr < fr) && rt == RESIST_MAGIC && diff > LURE)
                    || ((cr < mr || cr < fr) && rt == RESIST_COLD && diff > LURE)
                    || ((fr < cr || fr < mr) && rt == RESIST_FIRE && diff > LURE)
            };
            if selected {
                return Some(s);
            }
        }
        None
    }

    /// `Merc::CheckTaunt`: not on top of the target's hate list.
    pub(crate) fn merc_check_taunt(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .and_then(|n| n.combat.target)
            .and_then(|t| self.hate_top_of(t))
            .is_some_and(|top| top != id)
    }

    /// `Mob::GetHateTop` of an NPC (a client has no hate list the merc reads)
    pub(crate) fn hate_top_of(&self, id: u16) -> Option<u16> {
        self.entity.npcs.get(&id)?.combat.hate.target()
    }

    /// `Merc::CheckAETaunt` (zone/merc.cpp:3694)
    pub(crate) fn merc_check_ae_taunt(&mut self, id: u16) -> bool {
        let Some(s) = self.merc_best_ae_taunt(id) else {
            return false;
        };
        let (Some(me), Some(sp)) = (self.mob_pos(id), self.spells.get(s.spell_id)) else {
            return false;
        };
        let sp = sp.clone();
        let range = self.act_spell_range_of(id, &sp) as i32;
        let range = (range * range) as f32;
        let target = self.entity.npcs.get(&id).and_then(|n| n.combat.target);
        let group = self.merc_group_ids(id);
        let mut result = 0;
        for (&nid, npc) in &self.entity.npcs {
            let d = (npc.position[0] - me[0]).powi(2) + (npc.position[1] - me[1]).powi(2);
            if d > range || npc.buffs.mezzed {
                continue;
            }
            for &m in &group {
                let mt = self
                    .entity
                    .clients
                    .get(&m)
                    .and_then(|c| c.combat.target)
                    .or_else(|| self.entity.npcs.get(&m).and_then(|n| n.combat.target));
                if target != Some(nid) && mt != Some(nid) && npc.combat.hate.contains(m) {
                    result += 1;
                }
            }
        }
        result >= 1
    }

    /// `GetActSpellRange(spell_id, range)` for the merc: the range focus effects on the spell's range.
    fn act_spell_range_of(&mut self, id: u16, spell: &crate::spell_data::SpellData) -> f32 {
        match self.spell_mob_for(id, spell) {
            Some(mob) => self.rules.f().act_spell_range(&mob, spell.range),
            None => spell.range,
        }
    }

    /// `Merc::GetGroupMemberCorpse` (zone/merc.cpp:3736): the first unrezzed player corpse of a client in the group
    /// within `Mercs:ResurrectRadius` of the merc (the radius is compared to the squared distance, as upstream).
    pub(crate) fn merc_group_member_corpse(&self, id: u16) -> Option<u16> {
        let me = self.mob_pos(id)?;
        let radius = self.rules.i("Mercs:ResurrectRadius") as f32;
        for m in self.merc_group_ids(id) {
            let Some(c) = self.entity.clients.get(&m) else {
                continue;
            };
            let found = self.entity.corpses.iter().find(|(_, co)| {
                co.player
                    .as_ref()
                    .is_some_and(|p| p.owner.eq_ignore_ascii_case(&c.name))
                    && (co.position[0] - me[0]).powi(2) + (co.position[1] - me[1]).powi(2) < radius
            });
            if let Some((&cid, co)) = found
                && co.player.as_ref().is_some_and(|p| !p.rezzed)
            {
                return Some(cid);
            }
        }
        None
    }

    /// The `MercGroupSay` line: `Group::GroupMessage` in Common Tongue from the merc.
    pub(crate) async fn merc_group_say(&mut self, id: u16, text: &str) {
        let Some(name) = self.mob_latin1_name(id) else {
            return;
        };
        if self.groups.get_group_by_client_name(&name).is_none() {
            return;
        }
        self.group_chat_from(name, 0, 100, text.as_bytes()).await;
    }

    /// The part of `Mob::CastSpell(spell_id, target, slot, -1, mana_cost)` that starts a cast of the merc: the
    /// checks the NPC path makes, the cast time through `GetActSpellCasttime` and the mana through
    /// `GetActSpellCost` (both with the merc's focus effects: `Merc::GetFocusEffect`), the cast timer and
    /// OP_BeginCast. `mana_cost` -1 is the spell's own. `slot` is 1 for `Gem2`, the AI's own.
    fn merc_begin_cast(
        &mut self,
        id: u16,
        spell_id: u16,
        tar: u16,
        slot: u32,
        mana_cost: i32,
    ) -> bool {
        let Some(entry) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let corpse = self.entity.corpses.contains_key(&tar);
        if !corpse && self.spell_mob(tar).is_none() {
            return false;
        }
        if self.caster_requirement_fails(id, &entry)
            || (!corpse && self.target_restriction_fails(id, tar, &entry))
        {
            return false;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return false;
        };
        if n.mob.casting.is_casting() || n.current_hp <= 0 || n.p_depop || n.buffs.silenced {
            return false;
        }
        let Some(mob) = self.spell_mob_for(id, &entry) else {
            return false;
        };
        let f = self.rules.f();
        let cast_ms = f
            .act_spell_casttime(
                &mob,
                &self.rules.formula,
                &entry.formula,
                entry.formula.cast_time as i32,
            )
            .max(0) as u32;
        let base_mana = if mana_cost == -1 {
            entry.formula.mana
        } else {
            mana_cost
        };
        let cost = match self.zone.as_mut() {
            Some(z) => self
                .rules
                .f()
                .act_spell_cost(
                    &mob,
                    entry.id,
                    &entry.formula,
                    base_mana,
                    false,
                    &mut crate::combat::FormulaRandom(z.spawns.random.as_mut()),
                )
                .max(0),
            None => base_mana.max(0),
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let mut cast = crate::spells::Cast::npc(
            entry.clone(),
            tar,
            cast_ms.max(1),
            // not an entry of the NPC's own list: the mana is paid when the cast finishes
            0,
            0,
        );
        cast.slot = slot;
        cast.mana = i64::from(cost).clamp(0, n.mob.mana.max(0)) as u32;
        cast.origin = n.position;
        n.mob.casting.active = Some(cast);
        let begin = eq_rof2::structs::emu::BeginCast_Struct {
            caster_id: id,
            spell_id: entry.id,
            cast_time: entry.formula.cast_time,
        };
        self.entity.queue_close_clients(
            id,
            false,
            self.rules.i("Range:BeginCast") as f32,
            eq_rof2::ops::OP_BeginCast,
            eq_rof2::pod::bytes(&begin),
        );
        true
    }

    /// `Merc::AIDoSpellCast(spellid, tar, mana_cost, oDontDoAgainBefore)`: the time the target may be tried again
    /// when the cast started (`Some(now + cast_time + 100)`), else `None`.
    pub(crate) fn merc_ai_do_spell_cast(
        &mut self,
        id: u16,
        spell_id: u16,
        tar: u16,
        mana_cost: i32,
    ) -> Option<u64> {
        let spell = self.spells.get(spell_id)?.clone();
        let merc_spell = self.merc_spell_by_id(id, spell_id);
        let (has_mana, max_mana, pos) = {
            let n = self.entity.npcs.get(&id)?;
            (n.mob.mana, n.mob.max_mana, n.position)
        };
        let escape = merc_spell.is_some_and(|s| s.kind & st::ESCAPE != 0);
        let dist2 = if escape {
            0.0
        } else {
            // a corpse (the target of the resurrection) is a mob upstream
            let t = self.mob_pos(tar).or_else(|| {
                self.entity
                    .corpses
                    .get(&tar)
                    .map(|c| [c.position[0], c.position[1], c.position[2], 0.0])
            })?;
            (pos[0] - t[0]).powi(2) + (pos[1] - t[1]).powi(2) + (pos[2] - t[2]).powi(2)
        };
        let f = &spell.formula;
        let heal = merc_spell.is_some_and(|s| s.kind == st::HEAL);
        let group = (f.target_type == target::GROUP_TELEPORT && heal)
            || matches!(
                f.target_type,
                target::AE_CASTER | target::GROUP | target::AE_BARD
            );
        let range = self.act_spell_range_of(id, &spell);
        // `mana_cost <= GetMana()`: the argument, not the cost it stands for (-1 passes)
        let reach = (group && dist2 <= spell.aoe_range * spell.aoe_range) || dist2 <= range * range;
        let mut finish = None;
        if reach && (i64::from(mana_cost) <= has_mana || has_mana == max_mana) {
            // SetRunAnimSpeed(0); SentPositionPacket(0, 0, 0, 0, 0); SetMoving(false)
            self.merc_sent_position_packet(id);
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.moving = false;
            }
            let started = self.merc_begin_cast(
                id,
                spell_id,
                tar,
                crate::bot::spells::cast::AI_SLOT,
                mana_cost,
            );
            if started {
                // `*oSpellWillFinish = now + cast_time + 100`, the cast time as the cast takes it
                let ms = self
                    .entity
                    .npcs
                    .get(&id)
                    .and_then(|n| n.mob.casting.active.as_ref().map(|c| c.timer.duration()));
                finish = Some(
                    current_time64()
                        .wrapping_add(u64::from(ms.unwrap_or(f.cast_time)))
                        .wrapping_add(100),
                );
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && n.appearance == 1
                {
                    n.appearance = crate::npc::EA_STANDING;
                }
            }
        }
        match finish {
            None => {
                // "if the spell wasn't casted, then take back any extra mana": none was given
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.mob.mana = has_mana;
                }
            }
            Some(_) => {
                self.merc_set_spell_time_can_cast(id, spell_id, spell.formula.recast_time);
                let timer = spell.extra.ints.endur_timer_index as u16;
                if timer > 0
                    && let Some(m) = self
                        .entity
                        .npcs
                        .get_mut(&id)
                        .and_then(|n| n.merc.as_deref_mut())
                {
                    m.ai.set_timer(
                        TIMER_SPELL,
                        timer,
                        spell_id,
                        spell.formula.recast_time,
                        current_time64(),
                    );
                }
            }
        }
        finish
    }

    /// `Merc::UseDiscipline(spell_id, target)` (zone/merc.cpp:3556): the Lua method and the AI's disciplines.
    pub(crate) fn merc_use_discipline(&mut self, id: u16, spell_id: u16, tar: u16) -> bool {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let now = current_time64();
        let feared = self.is_feared(id);
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        if n.combat.stun.active() || feared || n.buffs.mezzed || n.buffs.amnesiac {
            return false;
        }
        let timer = spell.extra.ints.endur_timer_index as u16;
        if spell.formula.recast_time > 0 {
            if !self.merc_discipline_recast_ok(id, spell_id, timer) {
                return false;
            }
            if timer > 0
                && let Some(m) = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .and_then(|n| n.merc.as_deref_mut())
            {
                m.ai.set_timer(
                    TIMER_DISCIPLINE,
                    timer,
                    spell_id,
                    spell.formula.recast_time,
                    now,
                );
            }
            self.merc_set_spell_time_can_cast(id, spell_id, spell.formula.recast_time);
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        if n.mob.endurance > i64::from(spell.formula.endurance_cost) {
            n.mob.endurance -= i64::from(spell.formula.endurance_cost);
        } else {
            // too fatigued to use this skill right now
            return false;
        }
        if n.mob.casting.is_casting() {
            self.interrupt_active_spell(id);
        }
        // CastSpell(spell_id, target, CastingSlot::Discipline): the discipline slot is no AI slot
        self.merc_begin_cast(id, spell_id, tar, 23, -1);
        true
    }

    /// `EntityList::Merc_AICheckCloseBeneficialSpells` (zone/merc.cpp:1517)
    pub(crate) async fn merc_close_beneficial(
        &mut self,
        id: u16,
        chance: i32,
        _range: f32,
        spell_type: u32,
    ) -> bool {
        if !self.merc_has_spells(id) {
            return false;
        }
        if chance < 100 {
            let t = self
                .zone
                .as_mut()
                .map_or(0, |z| z.spawns.random.int(1, 100));
            if t > chance {
                return false;
            }
        }
        let class = self.entity.npcs.get(&id).map_or(0, |n| n.class_);
        if self.merc_group_ids(id).is_empty() {
            return false;
        }
        if class == HEALER
            && matches!(spell_type, st::HEAL | st::CURE | st::RESURRECT)
            && self.merc_ai_cast_spell(id, 100, spell_type).await
        {
            return true;
        }
        spell_type == st::BUFF && self.merc_ai_cast_spell(id, 100, st::BUFF).await
    }

    /// `Merc::AI_EngagedCastCheck` (zone/merc.cpp:1410)
    #[allow(clippy::collapsible_match)] // the awaited casts cannot move into a match guard
    pub(crate) async fn merc_engaged_cast_check(&mut self, id: u16) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let class = n.class_;
        let has_target = n.combat.target.is_some();
        let Some(m) = n.merc.as_deref_mut() else {
            return false;
        };
        if !(has_target && m.ai.autocast.check_reset(false)) {
            return false;
        }
        // prevent the timer from going off again while casting
        m.ai.autocast.disable();
        let mut failed = false;
        let chance = |t: u32| i32::from(chance_to_cast(class, t, true));
        match class {
            TANK => {
                if !self
                    .merc_ai_cast_spell(id, chance(st::NUKE), st::NUKE)
                    .await
                    && !self
                        .merc_ai_cast_spell(id, chance(st::IN_COMBAT_BUFF), st::IN_COMBAT_BUFF)
                        .await
                {
                    failed = true;
                }
            }
            HEALER => {
                if !self
                    .merc_close_beneficial(id, chance(st::HEAL), MERC_AI_SPELL_RANGE, st::HEAL)
                    .await
                    && !self
                        .merc_close_beneficial(id, chance(st::BUFF), MERC_AI_SPELL_RANGE, st::BUFF)
                        .await
                {
                    failed = true;
                }
            }
            MELEEDPS => {
                if !self
                    .merc_ai_cast_spell(id, chance(st::ESCAPE), st::ESCAPE)
                    .await
                    && !self
                        .merc_ai_cast_spell(id, chance(st::NUKE), st::NUKE)
                        .await
                    && !self
                        .merc_ai_cast_spell(id, chance(st::IN_COMBAT_BUFF), st::IN_COMBAT_BUFF)
                        .await
                {
                    failed = true;
                }
            }
            CASTERDPS => {
                if !self
                    .merc_ai_cast_spell(id, chance(st::ESCAPE), st::ESCAPE)
                    .await
                    && !self
                        .merc_ai_cast_spell(id, chance(st::NUKE), st::NUKE)
                        .await
                {
                    failed = true;
                }
            }
            _ => {}
        }
        self.merc_restart_autocast(id, 100, 250);
        !failed
    }

    /// `if(!AIautocastspell_timer->Enabled()) Start(RandomTimer(min, max), false)`
    fn merc_restart_autocast(&mut self, id: u16, min: i32, max: i32) {
        let ms = self
            .zone
            .as_mut()
            .map_or(min, |z| z.spawns.random.int(min, max)) as u32;
        if let Some(m) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.merc.as_deref_mut())
            && !m.ai.autocast.enabled()
        {
            m.ai.autocast.start_change(ms, false);
        }
    }

    /// `Merc::AI_IdleCastCheck` (zone/merc.cpp:1467)
    pub(crate) async fn merc_idle_cast_check(&mut self, id: u16) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let class = n.class_;
        let Some(m) = n.merc.as_deref_mut() else {
            return false;
        };
        if !m.ai.autocast.check_reset(false) {
            return false;
        }
        m.ai.autocast.disable();
        let mut failed = false;
        let mut result = false;
        match class {
            TANK => failed = true,
            HEALER => {
                // the healer's idle check always counts as a cast
                if !self
                    .merc_close_beneficial(id, 100, MERC_AI_SPELL_RANGE, st::CURE)
                    .await
                    && !self
                        .merc_close_beneficial(id, 100, MERC_AI_SPELL_RANGE, st::HEAL)
                        .await
                    && !self
                        .merc_close_beneficial(id, 100, MERC_AI_SPELL_RANGE, st::RESURRECT)
                        .await
                    && !self
                        .merc_close_beneficial(id, 100, MERC_AI_SPELL_RANGE, st::BUFF)
                        .await
                {
                    failed = true;
                }
                result = true;
            }
            MELEEDPS => {
                if !self
                    .merc_close_beneficial(id, 100, MERC_AI_SPELL_RANGE, st::BUFF)
                    .await
                {
                    failed = true;
                }
            }
            CASTERDPS => failed = true,
            _ => {}
        }
        self.merc_restart_autocast(id, 500, 1000);
        result || !failed
    }

    /// `Merc::AICastSpell(iChance, iSpellTypes)` (zone/merc.cpp:1626)
    pub(crate) async fn merc_ai_cast_spell(
        &mut self,
        id: u16,
        chance: i32,
        spell_types: u32,
    ) -> bool {
        if !self.merc_has_spells(id) {
            return false;
        }
        if chance < 100 {
            let r = self
                .zone
                .as_mut()
                .map_or(0, |z| z.spawns.random.int(0, 100));
            if r > chance {
                return false;
            }
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return false;
        };
        let (class, level, engaged) = (n.class_, n.level, n.is_engaged());
        let group = self.merc_group_ids(id);
        if group.is_empty() {
            return false;
        }
        let is_discipline = matches!(class, TANK | MELEEDPS);
        let mut casted = false;
        let mut selected: Option<MercSpell> = None;
        match spell_types {
            st::HEAL => {
                let (tar, sel) = self.merc_pick_heal(id, &group, engaged);
                selected = sel;
                // crash guard: upstream casts a group heal at a null target when nobody is hurt enough to be picked
                if let (Some(s), Some(t)) = (selected, tar) {
                    casted = self.merc_ai_do_spell_cast(id, s.spell_id, t, -1).is_some();
                }
                if casted
                    && let (Some(t), Some(s)) = (tar, selected)
                    && t != id
                {
                    let text = format!(
                        "Casting {} on {}.",
                        self.bot_spell_name(s.spell_id),
                        self.bot_clean_name(t)
                    );
                    self.merc_group_say(id, &text).await;
                }
            }
            st::BUFF => {
                if class == HEALER && self.merc_mana_ratio(id) < 50.0 {
                    return false;
                }
                for s in self.merc_spells_by_type(id, st::BUFF) {
                    self.merc_buff_one(id, s, &group, level, is_discipline, &mut casted);
                }
            }
            st::NUKE => {
                let tar = self.entity.npcs.get(&id).and_then(|n| n.combat.target);
                match class {
                    TANK => {
                        if self.merc_check_ae_taunt(id) {
                            selected = self.merc_best_ae_taunt(id);
                        }
                        if selected.is_none() && self.merc_check_taunt(id) {
                            selected = self.merc_best_taunt(id);
                        }
                        if selected.is_none() {
                            selected = self.merc_best_hate(id);
                        }
                    }
                    CASTERDPS => {
                        // (upstream reads the target unchecked)
                        let Some(t) = tar else { return false };
                        selected = self.merc_best_ae_nuke(id, t);
                        let (stun_immune, stunned) = self.merc_target_stun_state(t);
                        if selected.is_none() && !stun_immune && !stunned && self.merc_roll(15) {
                            selected = self.merc_best_stun(id);
                        }
                        if selected.is_none() && self.merc_roll(25) {
                            selected = self.merc_best_nuke_by_resists(id, t);
                        }
                        if selected.is_none() {
                            selected = self.merc_best_nuke(id);
                        }
                    }
                    _ => {}
                }
                if let (Some(s), Some(t)) = (selected, tar) {
                    casted = if is_discipline {
                        self.merc_use_discipline(id, s.spell_id, t)
                    } else {
                        self.merc_ai_do_spell_cast(id, s.spell_id, t, -1).is_some()
                    };
                }
            }
            st::IN_COMBAT_BUFF => {
                let hidden = self
                    .entity
                    .npcs
                    .get(&id)
                    .and_then(|n| n.merc.as_deref())
                    .is_some_and(|m| m.ai.hidden);
                for s in self.merc_spells_by_type(id, st::IN_COMBAT_BUFF) {
                    let Some(sp) = self.spells.get(s.spell_id).cloned() else {
                        continue;
                    };
                    if sp.formula.target_type != target::SELF {
                        continue;
                    }
                    if sp.formula.skill == SKILL_BACKSTAB && !hidden {
                        continue;
                    }
                    if !self.is_immune_to_spell(id, id, &sp)
                        && self.can_buff_stack(id, &sp, level, true)
                    {
                        casted = if is_discipline {
                            self.merc_use_discipline(id, s.spell_id, id)
                        } else {
                            self.merc_ai_do_spell_cast(id, s.spell_id, id, -1).is_some()
                        };
                    }
                }
            }
            st::CURE => {
                let now = current_time64();
                let mut tar = None;
                for &m in &group {
                    if self.merc_needs_cured(m)
                        && self.ai_gates.get(&m).copied().unwrap_or_default().cure < now
                    {
                        tar = Some(m);
                    }
                }
                let a =
                    self.merc_number_needing_healed(&group, if engaged { 25 } else { 40 }, false);
                let b =
                    self.merc_number_needing_healed(&group, if engaged { 40 } else { 60 }, false);
                if let Some(t) = tar
                    && a <= 0
                    && !(b > 2)
                    && let Some(s) = self.merc_best_cure(id, t)
                {
                    let mana = self.spells.get(s.spell_id).map_or(0, |sp| sp.formula.mana);
                    let did = self.merc_ai_do_spell_cast(id, s.spell_id, t, mana);
                    casted = did.is_some();
                    if casted {
                        // the gate becomes the cast's finish time, then a fixed 4 s after the cast
                        let gate = now.wrapping_add(4000);
                        let grp = self
                            .spells
                            .get(s.spell_id)
                            .is_some_and(|sp| crate::quest_spell_preds::is_group(sp));
                        let who = if grp { group.clone() } else { vec![t] };
                        for w in who {
                            self.ai_gates.entry(w).or_default().cure = gate;
                        }
                    }
                }
            }
            st::RESURRECT => {
                if let Some(corpse) = self.merc_group_member_corpse(id)
                    && let Some(s) = self.merc_first_spell_by_type(id, st::RESURRECT)
                {
                    let mana = self.spells.get(s.spell_id).map_or(0, |sp| sp.formula.mana);
                    let did = self.merc_ai_do_spell_cast(id, s.spell_id, corpse, mana);
                    casted = did.is_some();
                    if let Some(t) = did {
                        self.ai_gates.entry(corpse).or_default().root = t;
                    }
                }
            }
            st::ESCAPE => {
                let tar = self.entity.npcs.get(&id).and_then(|n| n.combat.target);
                // `tar && (CASTERDPS) || (MELEEDPS)`: a melee merc needs no target in the test
                if (tar.is_some() && class == CASTERDPS) || class == MELEEDPS {
                    // (upstream reads the target unchecked after the test)
                    let Some(t) = tar else { return false };
                    if self.merc_has_or_may_get_aggro(id)
                        && let Some(s) = self.merc_first_spell_by_type(id, st::ESCAPE)
                    {
                        casted = if is_discipline {
                            self.merc_use_discipline(id, s.spell_id, t)
                        } else {
                            self.merc_ai_do_spell_cast(id, s.spell_id, t, -1).is_some()
                        };
                    }
                }
            }
            _ => {}
        }
        casted
    }

    /// `Mob::GetManaRatio`
    fn merc_mana_ratio(&self, id: u16) -> f32 {
        self.entity.npcs.get(&id).map_or(100.0, |n| {
            if n.mob.max_mana == 0 {
                100.0
            } else {
                n.mob.mana as f32 * 100.0 / n.mob.max_mana as f32
            }
        })
    }

    /// (`GetSpecialAbility(StunImmunity)`, `IsStunned()`) of the target
    fn merc_target_stun_state(&self, t: u16) -> (bool, bool) {
        const STUN_IMMUNITY: usize = 22;
        let stunned = self
            .entity
            .npcs
            .get(&t)
            .is_some_and(|n| n.combat.stun.is_active());
        (self.has_ability(t, STUN_IMMUNITY), stunned)
    }

    /// `Group::GetNumberNeedingHealedInGroup(hpr, include_pets)`
    fn merc_number_needing_healed(&self, group: &[u16], hpr: i32, include_pets: bool) -> i32 {
        let mut n = 0;
        for &m in group {
            if self.bot_hp_ratio_f32(m) <= hpr as f32 {
                n += 1;
            }
            if include_pets
                && let Some(p) = self.pet_of(m)
                && self.bot_hp_ratio_f32(p) <= hpr as f32
            {
                n += 1;
            }
        }
        n
    }

    /// The target and the spell of the `SpellType_Heal` case of `AICastSpell`.
    fn merc_pick_heal(
        &mut self,
        id: u16,
        group: &[u16],
        engaged: bool,
    ) -> (Option<u16>, Option<MercSpell>) {
        let num_to_heal =
            self.merc_number_needing_healed(group, if engaged { 75 } else { 95 }, true) as i8;
        let check_hpr: i32 = if engaged { 95 } else { 99 };
        let mut check_pet_hpr: i32 = check_hpr;
        let mut tar: Option<u16> = None;
        let is_pet = |s: &Self, t: u16| s.entity.npcs.get(&t).is_some_and(|n| n.pet.is_some());
        for &m in group {
            let hpr = self.bot_hp_ratio_f32(m) as i8;
            if let Some(p) = self.pet_of(m) {
                let pr = self.bot_hp_ratio_f32(p);
                if pr < check_hpr as f32
                    && tar.is_none_or(|t| (pr + 25.0) < self.bot_hp_ratio_f32(t))
                {
                    tar = Some(p);
                    check_pet_hpr = (pr + 25.0) as i8 as i32;
                }
            }
            if i32::from(hpr) > check_hpr {
                continue;
            }
            let class = self.entity.mob_ref(m).map_or(0, |x| x.class_);
            // `IsEngaged() && (necro && hpr >= 50) || (shaman && hpr >= 80)`
            if (engaged && class == NECROMANCER && hpr >= 50) || (class == SHAMAN && hpr >= 80) {
                continue;
            }
            let better = |s: &Self, tar: Option<u16>| {
                tar.is_none_or(|t| {
                    (f32::from(hpr) < s.bot_hp_ratio_f32(t))
                        || (is_pet(s, t) && i32::from(hpr) < check_pet_hpr)
                })
            };
            // upstream's three branches (the owner first, then the main tank, then anyone) test the same thing
            if i32::from(hpr) < check_hpr && better(self, tar) {
                tar = Some(m);
            }
        }
        let mut selected = None;
        if num_to_heal > 2 {
            selected = self.merc_best_group_heal(id);
        }
        if let Some(t) = tar
            && selected.is_none()
        {
            let ratio = self.bot_hp_ratio_f32(t);
            if ratio < 15.0 {
                selected = self.merc_best_very_fast_heal(id);
                if selected.is_none() {
                    selected = self.merc_best_fast_heal(id);
                }
                if selected.is_none() {
                    selected = self.merc_best_regular_single_target_heal(id);
                }
            } else if ratio < 35.0 {
                selected = self.merc_best_fast_heal(id);
                if selected.is_none() {
                    selected = self.merc_best_regular_single_target_heal(id);
                }
            } else if ratio < 80.0 {
                selected = self.merc_best_percentage_heal(id);
                if selected.is_none() {
                    selected = self.merc_best_regular_single_target_heal(id);
                }
            } else if !self.mob_find_type(t, SE_HEAL_OVER_TIME) {
                selected = self.merc_best_heal_over_time(id);
                if selected.is_none() {
                    selected = self.merc_best_regular_single_target_heal(id);
                }
            }
        }
        (tar, selected)
    }

    /// One spell of the `SpellType_Buff` loop of `AICastSpell`: a self spell on the merc, any other on each member
    /// of the group (and, for a spell that is no group spell, on a member's pet when the member did not take it).
    /// `casted` is `castedSpell`: each attempt overwrites it, so a later failed attempt (the merc is casting by
    /// then) clears an earlier success, as upstream.
    fn merc_buff_one(
        &mut self,
        id: u16,
        s: MercSpell,
        group: &[u16],
        level: u8,
        is_discipline: bool,
        casted: &mut bool,
    ) {
        let Some(sp) = self.spells.get(s.spell_id).cloned() else {
            return;
        };
        let tt = sp.formula.target_type;
        if !matches!(
            tt,
            target::TARGET | target::PET | target::GROUP | target::GROUP_TELEPORT | target::SELF
        ) {
            return;
        }
        // Archetype::Melee: warrior, monk, rogue, berserker
        let melee = |s: &Self, t: u16| {
            matches!(s.entity.mob_ref(t).map_or(0, |m| m.class_), 1 | 7 | 9 | 16)
        };
        let haste = sp.formula.effect_id.contains(&SE_INCREASE_SPELL_HASTE);
        // `TempDontBuffMeBeforeTime = tar->DontBuffMeBefore()`, the cast sets it to its finish time, then the gate
        // of `set_of` takes it when it differs (for a pet that is the owner's value read before)
        let cast = |s: &mut Self, t: u16, init_of: u16, set_of: u16| -> bool {
            if is_discipline {
                return s.merc_use_discipline(id, sp.id, t);
            }
            let mut temp = s.ai_gates.get(&init_of).copied().unwrap_or_default().buff;
            let did = s.merc_ai_do_spell_cast(id, sp.id, t, -1);
            if let Some(until) = did {
                temp = until;
            }
            if temp != s.ai_gates.get(&set_of).copied().unwrap_or_default().buff {
                s.ai_gates.entry(set_of).or_default().buff = temp;
            }
            did.is_some()
        };
        if tt == target::SELF {
            if !self.is_immune_to_spell(id, id, &sp) && self.can_buff_stack(id, &sp, level, true) {
                if melee(self, id) && haste {
                    return;
                }
                *casted = cast(self, id, id, id);
            }
            return;
        }
        for &m in group {
            if !self.is_immune_to_spell(id, m, &sp) && self.can_buff_stack(m, &sp, level, true) {
                if melee(self, m) && haste {
                    continue;
                }
                *casted = cast(self, m, m, m);
            }
            if !*casted && let Some(p) = self.pet_of(m) {
                // don't cast group spells on pets
                if crate::quest_spell_preds::is_group(&sp)
                    || matches!(tt, target::GROUP | target::GROUP_TELEPORT)
                {
                    continue;
                }
                if !self.is_immune_to_spell(id, p, &sp) && self.can_buff_stack(p, &sp, level, true)
                {
                    *casted = cast(self, p, m, p);
                }
            }
        }
    }

    /// `Merc::HasOrMayGetAggro` (zone/merc.cpp:2119)
    pub(crate) fn merc_has_or_may_get_aggro(&self, id: u16) -> bool {
        let Some(t) = self.entity.npcs.get(&id).and_then(|n| n.combat.target) else {
            return false;
        };
        let Some(top) = self.hate_top_of(t) else {
            return false;
        };
        if top == id {
            return true;
        }
        let Some(tn) = self.entity.npcs.get(&t) else {
            return false;
        };
        let my = tn.combat.hate.hate_of(id) as u32;
        let top_amt = tn.combat.hate.hate_of(top) as u32;
        my > 0 && top_amt > 0 && ((my / top_amt).wrapping_mul(100) as u8) > 90
    }
}

/// The three kinds of area nuke `GetBestMercSpellForAENuke` tries in turn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AeKind {
    Rain,
    PointBlank,
    Targeted,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recast time set before the u32 clock wraps still ends after it (merc spells and disciplines).
    #[test]
    fn a_recast_time_ends_after_the_clock_wrap() {
        let (mut s, _, id) = crate::spell_effects::tests::zone_fixture();
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(900, 254, 0, 0, false));
        s.entity.npcs.get_mut(&id).unwrap().merc = Some(Box::new(crate::merc::MercState {
            spells: vec![MercSpell {
                spell_id: 900,
                kind: 1,
                stance: 0,
                slot: 0,
                proc_chance: 0,
                time_cancast: 0,
            }],
            ..Default::default()
        }));
        let start = u64::from(u32::MAX) - 1_000;
        crate::timer::set_for_test64(start);
        s.merc_set_spell_time_can_cast(id, 900, 3_000);
        assert!(!s.merc_recast_ok(id, 900));
        assert!(!s.merc_discipline_recast_ok(id, 900, 0));
        crate::timer::set_for_test64(start + 3_001);
        assert!(s.merc_recast_ok(id, 900));
        assert!(s.merc_discipline_recast_ok(id, 900, 0));
    }

    /// merc.cpp:3558: a fleeing mercenary uses no discipline (mob.h `IsFeared`). Before, only a fear spell
    /// stopped it.
    #[test]
    fn a_fleeing_merc_uses_no_discipline() {
        let (mut s, _, id) = crate::spell_effects::tests::zone_fixture();
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(900, 254, 0, 0, false));
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.merc = Some(Default::default());
        n.mob.endurance = 100;
        assert!(s.merc_use_discipline(id, 900, id));
        s.entity.npcs.get_mut(&id).unwrap().ai.flee_mode = true;
        assert!(!s.merc_use_discipline(id, 900, id));
    }
}
