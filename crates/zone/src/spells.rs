//! Client spell gems, cast timers, channeling and ordinary spell target selection.

use std::collections::HashMap;
use std::sync::Arc;

use eq_formulas::{Mob, rng::EqRandom};
use eq_rof2::{
    ops::*,
    pod,
    structs::emu::{BeginCast_Struct, CastSpell_Struct},
};

use crate::Server;
use crate::combat::{Body, FormulaRandom};
use crate::inventory_profile::{INV_WHERE_PERSONAL, INV_WHERE_WORN};
use crate::spell_data::SpellData;
use crate::spell_targets::direct_finish_finds_no_target;
use crate::timer::Timer;

/// `InterruptSpell()` with no message: the spell picks it ("Your song ends abruptly." for a bard song)
pub(crate) const INTERRUPTED: u32 = 0;
/// TARGET_NO_MANA: "Your target has no mana to affect"
const TARGET_NO_MANA: u32 = 191;
const INSUFFICIENT_MANA: u32 = 199;
/// `CastingSlot::Ability` (Lay on Hands, Harm Touch)
const ABILITY_SLOT: u32 = 20;
/// `CastingSlot::Discipline`, `CastingSlot::MaxGems`
const DISCIPLINE_SLOT: u32 = 23;
const MAX_GEMS: u32 = 12;

/// Mob::StopCasting's `casting_slot`: the gem, -1 for any other casting slot (an item, an AA).
fn stop_casting_slot(slot: u32) -> i32 {
    if slot < MAX_GEMS { slot as i32 } else { -1 }
}
/// `pTimerDisciplineReuseStart`
const DISCIPLINE_REUSE_START: u32 = 14;
pub(crate) const SPELL_LAY_ON_HANDS: u16 = 87;
pub(crate) const SPELL_HARM_TOUCH: u16 = 88;
pub(crate) const SPELL_HARM_TOUCH2: u16 = 2821;
/// `HarmTouchReuseTime` and `LayOnHandsReuseTime`
pub(crate) const KNIGHT_REUSE_SECONDS: i32 = 4300;
const FIZZLE: u32 = 173;

#[derive(Default)]
pub struct CastingState {
    pub(crate) active: Option<Cast>,
    recovery: Option<Timer>,
    pub(crate) recast: HashMap<u16, Timer>,
    /// SE 511 `focusproclimit_timer`: the focus spell (an AA rank as its negative id) -> its running lockout
    pub(crate) focus_timers: HashMap<i32, Timer>,
    /// the pulsing song a bard is singing (bard.rs)
    pub(crate) song: Option<crate::bard::Song>,
    /// the inventory slot of the item click whose cast is finishing (`casting_spell_inventory_slot`)
    pub(crate) item_cast_slot: Option<i16>,
    /// the spell whose cast is finishing: upstream's `casting_spell_id` stays set until `ZeroCastingVars` at the end
    /// of `CastedSpellFinished` (the mana the cast costs is taken, and reported, while it is)
    pub(crate) finishing_spell: u16,
    /// the AA rank of the cast being finished (`casting_spell_aa_id`)
    pub(crate) finishing_aa: i32,
    /// `m_TargetRing`: the ground location the client sent with its last `OP_CastSpell` (a ring spell
    /// lands there); an NPC keeps the zero vector
    pub(crate) target_ring: [f32; 3],
}

/// `CastingSlot::Item`: the slot a script's or a focus's `SpellFinished` names (no mana, no gem).
pub(crate) const ITEM_CAST_SLOT: i32 = 22;

/// A cast in progress, a client's or an NPC's (`ai_index` / `resist_adjust` are the NPC spell list entry).
pub(crate) struct Cast {
    pub(crate) spell: Arc<SpellData>,
    pub(crate) target: Option<u16>,
    pub(crate) slot: u32,
    pub(crate) origin: [f32; 4],
    pub(crate) attacks: u8,
    pub(crate) mana: u32,
    pub(crate) timer: Timer,
    pub(crate) ai_index: usize,
    pub(crate) resist_adjust: i32,
    /// the inventory slot an item click cast from (a charge is used when the cast lands), else -1
    pub(crate) item_slot: i16,
    /// the clicked item paid a charge when the cast began, so what is there when it lands must too
    pub(crate) item_pays: bool,
    /// the AA rank a cast activates (casting_spell_aa_id), 0 for none
    pub(crate) aa_rank: i32,
    /// the persistent timer a finished cast starts (casting_spell_timer, duration in seconds)
    pub(crate) recast: Option<(u32, u32)>,
    /// the target id EVENT_CAST reports: the one the cast was given, the caster's own for a spell that needs no target when it
    /// was 0 (`casting_spell_targetid`, spells.cpp:362-374, :409); `target` is what the cast lands on
    pub(crate) event_target: Option<u16>,
    /// the cast ends in a direct `SpellFinished`, which raises no EVENT_CAST: a bard's instant item click (spells.cpp:7305-7308)
    pub(crate) no_cast_event: bool,
}

/// Whether a click of `spell` with this item costs a charge (or the item): Mob::GetItemSlotToConsumeCharge.
fn click_pays(i: &crate::item_instance::ItemInstance, spell: u16) -> bool {
    i.charges != 0 && i.item.Click.Effect == i32::from(spell) && { i.item.MaxCharges } > -1
}

/// The target types a cast needs no target for, and `DoCastSpell` gives the caster as the target id when it is 0 (group spells,
/// AEClientV1, Self, AECaster, Ring and Beam: spells.cpp:362-374, spdat.cpp:828-832).
pub(crate) fn targetless_cast_type(entry: &SpellData) -> bool {
    use crate::spell_targets::st;
    matches!(
        entry.formula.target_type,
        st::AE_CLIENT_V1
            | st::AE_CASTER
            | st::RING
            | st::BEAM
            | st::GROUP
            | st::AE_BARD
            | st::GROUP_TELEPORT
            | st::SELF
    )
}

impl Cast {
    /// `GetCastedSpellInvSlot()`: the inventory slot an item click cast from, -1 for none
    pub(crate) fn inv_slot(&self) -> i16 {
        self.item_slot
    }

    /// an NPC's cast of its spell list entry `index`
    pub(crate) fn npc(
        spell: Arc<SpellData>,
        target: u16,
        ms: u32,
        index: usize,
        resist_adjust: i32,
    ) -> Self {
        Cast {
            spell,
            target: Some(target),
            slot: 0,
            origin: [0.0; 4],
            attacks: 0,
            mana: 0,
            timer: Timer::new(ms),
            ai_index: index,
            resist_adjust,
            item_slot: -1,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        }
    }
}

impl crate::client::Client {
    /// `GetPTimers().Start(pTimerSpellStart + spell, seconds)`: the spell cannot be cast for `ms`. The
    /// zone's own timer holds the milliseconds; `persist` also starts the persistent timer, which follows
    /// the character through a zone change and a camp (upstream: a reuse time over one second of a spell
    /// that is no discipline).
    pub(crate) fn start_spell_recast(&mut self, spell: u16, ms: u32, persist: bool) {
        self.casting.start_recast(spell, ms);
        if persist && ms >= 1000 {
            let now = crate::unix_now() as u32;
            self.ptimers.start(
                crate::ptimer::SPELL_START + u32::from(spell),
                ms / 1000,
                now,
            );
        }
    }

    /// `GetPTimers().Clear(pTimerSpellStart + spell)`: the spell can be cast again.
    pub(crate) fn clear_spell_recast(&mut self, spell: u16) {
        self.casting.clear_recast(spell);
        self.ptimers
            .clear(crate::ptimer::SPELL_START + u32::from(spell));
    }

    /// The zone-in (`Handle_Connect_OP_ZoneEntry`, "Load Spell Slot Refresh from Currently Memoried
    /// Spells"): the profile's gems show the reuse time that is left, and the spell reuse timers the
    /// character came with hold in this zone too.
    pub(crate) fn restore_spell_recasts(&mut self, now: u32) {
        use crate::ptimer::SPELL_START;
        let mem = self.pp.mem_spells;
        let mut refresh = self.pp.spellSlotRefresh;
        for (slot, &spell) in refresh.iter_mut().zip(mem.iter()) {
            // IsValidSpell
            if spell > 1 && spell < 65536 {
                *slot = self
                    .ptimers
                    .remaining(SPELL_START + spell, now)
                    .wrapping_mul(1000);
            }
        }
        self.pp.spellSlotRefresh = refresh;
        // "Ability slot refresh send SK/PAL": what is left of Harm Touch or Lay on Hands
        if matches!(self.pp.class_, 3 | 5) {
            let timer = if self.pp.class_ == 5 {
                crate::ptimer::HARM_TOUCH
            } else {
                crate::ptimer::LAY_HANDS
            };
            let left = self.ptimers.remaining(timer, now);
            self.pp.abilitySlotRefresh = if left > 0 && left < 15300 {
                left * 1000
            } else {
                0
            };
        }
        for (ty, _) in self.ptimers.range(SPELL_START, SPELL_START + 65535) {
            let left = self.ptimers.remaining(ty, now);
            if left != 0 && left != u32::MAX {
                self.casting
                    .start_recast((ty - SPELL_START) as u16, left.saturating_mul(1000));
            }
        }
    }
}

#[cfg(test)]
impl Cast {
    /// A cast of `spell` with nothing else set
    pub(crate) fn for_test(spell: Arc<SpellData>) -> Cast {
        Cast {
            spell,
            target: None,
            slot: 0,
            origin: [0.0; 4],
            attacks: 0,
            mana: 0,
            timer: Timer::new(3000),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: -1,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        }
    }
}

impl CastingState {
    /// the zone's part of `GetPTimers().Clear(pTimerSpellStart + spell)` (see `clear_spell_recast`)
    pub(crate) fn clear_recast(&mut self, spell: u16) {
        self.recast.remove(&spell);
    }

    /// the zone's part of `GetPTimers().Start(pTimerSpellStart + spell, ms)` (see `start_spell_recast`)
    pub(crate) fn start_recast(&mut self, spell: u16, ms: u32) {
        self.recast.insert(spell, Timer::new(ms));
    }

    pub(crate) fn casting_spell_id(&self) -> Option<u16> {
        self.active.as_ref().map(|c| c.spell.id)
    }

    pub fn is_casting(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn hit(&mut self) {
        if let Some(cast) = &mut self.active {
            cast.attacks = cast.attacks.saturating_add(1).min(15);
        }
    }

    pub(crate) fn detach_target(&mut self, id: u16) {
        if self.song.as_ref().is_some_and(|s| s.target == id) {
            self.song = None;
        }
        if let Some(cast) = &mut self.active
            && cast.target == Some(id)
        {
            cast.target = None;
        }
    }
}

pub(crate) fn distance(a: Body, b: Body) -> f32 {
    (a.pos[0] - b.pos[0]).powi(2) + (a.pos[1] - b.pos[1]).powi(2) + (a.pos[2] - b.pos[2]).powi(2)
}

/// Client::CheckFizzle: the fizzle roll (Mob::CheckFizzle, for an NPC, is always true)
fn passes_fizzle(
    mob: &Mob,
    entry: &SpellData,
    rules: &crate::rules::Rules,
    rng: &mut impl EqRandom,
    no_fizzle_level: u8,
    casting_mastery: i64,
) -> bool {
    if mob.gm != 0 {
        return true;
    }
    let spell = &entry.formula;
    // `spells[spell_id].classes[GetClass() - 1]`; a class id that is no player class (0, or over 16 as
    // `#set class_permanent` allows) has no level in the spell: 255, as for a class that never gets it
    let level = usize::from(mob.class)
        .checked_sub(1)
        .and_then(|i| spell.classes.get(i))
        .map_or(255, |&l| i32::from(l));
    // Mastery of the Past: spells of a lower class level never fizzle
    if level < i32::from(no_fizzle_level) {
        return true;
    }
    let skill = usize::try_from(spell.skill)
        .ok()
        .and_then(|i| mob.skill.get(i))
        .copied()
        .unwrap_or(0);
    // SE_CastingLevel (112), `adjusted_casting_skill` of the item, spell and AA bonuses
    let casting = mob.itembonuses.more.adjusted_casting_skill
        + mob.spellbonuses.more.adjusted_casting_skill
        + mob.aabonuses.more.adjusted_casting_skill;
    // Spell Casting Mastery (AA 83): ranks 1 to 3 make the specialization skill count 5 / 15 / 30 % more
    let spec = (f64::from(rules.f().specialize_skill_value(mob, spell))
        * match casting_mastery {
            1 => 1.05,
            2 => 1.15,
            3 => 1.3,
            _ => 1.0,
        }) as f32;
    let int = rules.f().is_intelligence_caster_class(mob, &rules.formula);
    let wis = rules.f().is_wisdom_caster_class(mob, &rules.formula);
    let chance = if rules.b("Spells:UseLegacyFizzleCode") {
        let difficulty =
            (i32::from(spell.classes.iter().copied().min().unwrap_or(255)) * 5).min(255);
        let stat = if mob.class == 8 {
            mob.cha + mob.dex - 150
        } else if int {
            mob.int - 75
        } else if wis {
            mob.wis - 75
        } else {
            0
        };
        let adjustment = (entry.difficulty as f32 - (spec - 50.0).max(0.0) / 10.0).max(0.0);
        (difficulty as f32 + adjustment
            - (i32::from(skill) + casting * 5).min(255) as f32
            - stat as f32 / 10.0)
            .clamp(2.0, 95.0)
    } else {
        let spec = if spec > 0.0 && f64::from(spec / 6.0 + 15.0) < rng.real(0.0, 100.0) {
            spec * (11.0 / 200.0)
        } else {
            0.0
        };
        let stat = if mob.class == 8 {
            mob.cha - 110
        } else if int {
            mob.int - 125
        } else if wis {
            mob.wis - 125
        } else {
            0
        };
        let diff = (level * 5 - 10).min(235) + level + entry.difficulty
            - i32::from(skill)
            - i32::from(mob.level)
            - casting;
        (10.0 - spec + (diff as f32 - stat as f32 / 20.0) / 5.0).clamp(1.0, 95.0)
    };
    rng.real(0.0, 100.0) > f64::from(chance)
}

/// `Client::CheckSpecializeIncrease`: the specialization skill of a casting skill (Abjuration 4,
/// Alteration 5, Conjuration 14, Divination 18, Evocation 24); `None` for any other skill, which
/// is also what `IsCastingSkill` says.
pub(crate) fn casting_specialize_skill(skill: i32) -> Option<usize> {
    match skill {
        4 => Some(43),
        5 => Some(44),
        14 => Some(45),
        18 => Some(46),
        24 => Some(47),
        _ => None,
    }
}

impl Server {
    /// `Client::CheckSpecializeIncrease`: the specialization skill of the spell's casting skill may go up
    pub(crate) fn check_specialize_increase(&mut self, id: u16, casting_skill: i32) {
        if let Some(spec) = casting_specialize_skill(casting_skill) {
            self.check_increase_skill(id, spec, None, 0);
        }
    }
}

fn interrupt_chance(
    from: [f32; 4],
    to: [f32; 4],
    skill: u32,
    attacks: u8,
    channel_bonus: i32,
) -> Option<f32> {
    let mut chance = 30.0 + skill as f32 / 400.0 * 100.0 - f32::from(attacks) * 2.0;
    chance += chance * channel_bonus as f32 / 100.0;
    if from[..2] != to[..2] {
        // Preserve CastedSpellFinished's difference-of-absolute-coordinates calculation.
        let dx = (to[0].abs() - from[0].abs()).abs();
        let dy = (to[1].abs() - from[1].abs()).abs();
        if dx >= 5.0 || dy >= 5.0 {
            return Some(0.0);
        }
        chance -= (dx * dx + dy * dy) * 25.0;
    } else if attacks == 0 {
        return None;
    }
    Some(chance)
}

/// `TARGET_OUT_OF_RANGE`, `CANT_SEE_TARGET`, `TARGET_TOO_CLOSE` (string_ids.h)
const TARGET_OUT_OF_RANGE: u32 = 100;
const CANT_SEE_TARGET: u32 = 108;
/// NO_CAST_ON_PET: "You cannot cast this spell on your pet."
const NO_CAST_ON_PET: u32 = 4045;
const TARGET_TOO_CLOSE: u32 = 4602;

impl Server {
    /// `Mob::TrySympatheticProc(target, spell)`: a beneficial proc of a beneficial spell lands on the target, a
    /// detrimental one on the caster (a cursed item); the other way round for a detrimental spell.
    pub(crate) async fn try_sympathetic_proc(&mut self, id: u16, target: u16, entry: &SpellData) {
        if let Some(proc) = self.sympathetic_proc(id, entry)
            && let Some(ps) = self.spells.get(proc).cloned()
        {
            let on = if ps.is_beneficial() == entry.is_beneficial() {
                target
            } else {
                id
            };
            self.focus_spell_finished(id, on, &ps).await;
        }
    }

    /// `IsResurrectionEffects`: the two spells that give resurrection sickness (spdat.cpp:1203-1218).
    pub(crate) fn is_resurrection_effects(&self, spell_id: u16) -> bool {
        let id = i32::from(spell_id);
        id == self.rules.i("Character:ResurrectionSicknessSpellID")
            || id == self.rules.i("Character:OldResurrectionSicknessSpellID")
    }

    /// `SpellFinished(spell, target)` of a focus (a sympathetic proc, a twincast, a trigger on cast): `isproc` is false, so the
    /// spell's own endurance cost is taken and the requirement triggers run, unless it was refused (spells.cpp:2772-2778)
    async fn focus_spell_finished(&mut self, caster: u16, target: u16, entry: &Arc<SpellData>) {
        self.spell_finished(caster, target, entry).await;
        if !self.spell_finished_false {
            self.script_spell_costs(caster, entry, ITEM_CAST_SLOT, 0, false)
                .await;
        }
    }

    /// `TryTwincast` and `TryTriggerOnCastFocusEffect` after a cast landed (out of line: the cast future is big).
    async fn after_cast_foci(&mut self, id: u16, entry: &SpellData) {
        // CastedSpellFinished reads the caster's own target (`Mob::target`, spells.cpp:1753-1757), not the one the cast was aimed
        // at: a cast that was given none (a script's self cast with 0) still has one when the caster does
        // (a corpse is a target too: `SpellFinished` goes on with it, and a detrimental spell says SPELL_NO_HOLD there)
        let aim = self
            .mob_target(id)
            .filter(|t| self.entity.mob_ref(*t).is_some() || self.entity.corpses.contains_key(t));
        if let Some(t) = aim {
            self.try_sympathetic_proc(id, t, entry).await;
        }
        // Mob::TryTwincast
        // TryTwincast: the focus is the chance of casting it once more for free
        let twin = self.focus_effect(id, crate::spell_mods::FocusKind::Twincast, entry);
        if twin > 0 && self.roll_percent(i64::from(twin)) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(264, &format!("You twincast {}!", entry.name));
            }
            // `SpellFinished(spell_id, target, Item, 0, -1, resist_difficulty)` with `Mob::target` (mob.cpp:5932-5941)
            if let Some(e) = self.spells.get(entry.id).cloned() {
                self.focus_spell_finished(id, aim.unwrap_or(0), &e).await;
            }
        }
        // Mob::TryTriggerOnCastProc: each spell lands on the caster's target
        // TryTriggerOnCastFocusEffect: the focus spells fire at the caster's target
        // (`TryTriggerOnCastProc`: `SpellFinished` at the caster's target; with none, a spell that needs no target lands on the
        // caster)
        for proc in self.trigger_on_cast_spells(id, entry) {
            let Some(ps) = self.spells.get(proc).cloned() else {
                continue;
            };
            if let Some(t) = aim {
                self.focus_spell_finished(id, t, &ps).await;
            } else if !crate::quest_spell_preds::target_required(&ps) {
                self.focus_spell_finished(id, id, &ps).await;
            }
        }
    }
    /// The `Mob` of a spell's caster or target: a client that has not died, or an NPC that is not leaving. An NPC at 0 hit points is one
    /// (an EVENT_DEATH that kept it, one resumed from a zone suspend, or its own death before it goes): spells and bonuses have no hit
    /// point check.
    pub(crate) fn spell_mob(&self, id: u16) -> Option<Mob> {
        let dead = self.entity.clients.get(&id).is_some_and(|c| c.combat.dead);
        if dead {
            // an NPC cannot share a client's id
            return None;
        }
        self.buff_caster_mob(id)
    }

    /// `spell_mob(id).is_some()` without the bonus pass.
    pub(crate) fn has_spell_mob(&self, id: u16) -> bool {
        match self.entity.clients.get(&id) {
            Some(c) => !c.combat.dead,
            None => self.entity.npcs.get(&id).is_some_and(|n| !n.p_depop),
        }
    }

    /// `spell_mob` for the caster of a buff: `GetMob` still finds a dead client.
    pub(crate) fn buff_caster_mob(&self, id: u16) -> Option<Mob> {
        let mut m = if let Some(c) = self.entity.clients.get(&id) {
            Some(crate::combat::client_mob(c, &self.combat_data, &self.rules))
        } else {
            self.entity
                .npcs
                .get(&id)
                .filter(|n| !n.p_depop)
                .map(|n| crate::combat::npc_mob(n, &self.combat_data, &self.rules))
        };
        // the formulas read `GetCasterLevel(spell)` from this field (CalcBuffDuration, spells.cpp:2968); it was left at 1
        if let Some(m) = m.as_mut() {
            m.caster_level = m.caster_level();
            m.is_bot = self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        }
        m
    }

    /// Mob::SpellFinished(spell_id, target) with no mana: the spell lands on whoever it touches.
    pub(crate) async fn spell_finished(
        &mut self,
        caster: u16,
        target: u16,
        entry: &Arc<SpellData>,
    ) {
        crate::client_packet::heap(|| self.spell_finished_ex(caster, target, entry, false)).await;
    }

    /// `Mob::SpellFinished` with its `isproc` argument: a proc (`ExecWeaponProc`, the defensive procs) lands the spell
    /// at once with `SpellOnTarget`, where a normal cast of a target optional spell sends a projectile.
    /// A direct call (`from_casted_spell` false) runs DoCastingChecksOnTarget, which refuses a spell that
    /// DetermineSpellTargets left without a target, without a word (spells.cpp:2453-2462).
    pub(crate) async fn spell_finished_ex(
        &mut self,
        caster: u16,
        target: u16,
        entry: &Arc<SpellData>,
        is_proc: bool,
    ) {
        if direct_finish_finds_no_target(entry)
            && !(is_proc && self.is_innate_proc_override(caster, entry.id))
        {
            self.spell_finished_false = true;
            return;
        }
        self.spell_finished_unchecked(caster, target, entry, is_proc)
            .await;
    }

    /// `SpellFinished` without the checks of a direct call: what an NPC's instant cast reaches
    /// (CastedSpellFinished passes `from_casted_spell` true).
    pub(crate) async fn spell_finished_unchecked(
        &mut self,
        caster: u16,
        target: u16,
        entry: &Arc<SpellData>,
        is_proc: bool,
    ) {
        // `SpellFinished` begins with the Cazic Touch redirect to a tanking pet's owner, whoever casts it (spells.cpp:2407-2422)
        let target = self.cazic_touch_target(target, entry.id);
        // `DetermineSpellTargets`: an NPC's innate proc is a single target spell whatever its own target type says
        // (spells.cpp:1899-1904)
        let single;
        let original = (entry.id, entry.formula.target_type);
        let before_original = self.cast_proc_original_target;
        let entry = if is_proc
            && entry.formula.target_type != crate::spell_targets::st::TARGET
            && self.is_innate_proc_override(caster, entry.id)
        {
            self.cast_proc_original_target = Some(original);
            let mut e = (**entry).clone();
            e.formula.target_type = crate::spell_targets::st::TARGET;
            single = Arc::new(e);
            &single
        } else {
            entry
        };
        let before = std::mem::replace(&mut self.cast_is_proc, is_proc);
        // (true again only where a path gives up: the caller of a direct SpellFinished reads it)
        self.spell_finished_false = false;
        crate::client_packet::heap(|| self.spell_finished_body(caster, target, entry, is_proc))
            .await;
        self.cast_is_proc = before;
        self.cast_proc_original_target = before_original;
    }

    /// The mana and endurance `Mob::SpellFinished` takes after the spell lands (spells.cpp:2753-2780): `mana_used`
    /// through the cost foci (twice for an MGB, never more than there is, not for an item or potion belt slot)
    /// and, for a client, the spell's endurance cost unless it is a proc. shortcut: no endurance for an NPC and no
    /// recast timers (spells.cpp:2789-2840).
    pub(crate) async fn script_spell_costs(
        &mut self,
        caster: u16,
        entry: &Arc<SpellData>,
        slot: i32,
        mana_used: i32,
        is_proc: bool,
    ) {
        const POTION_BELT: i32 = 21;
        const ITEM: i32 = ITEM_CAST_SLOT;
        let is_client = self.entity.clients.contains_key(&caster);
        if !is_client && !self.entity.npcs.contains_key(&caster) {
            return;
        }
        let Some(mob) = self.spell_mob_for(caster, entry) else {
            return;
        };
        let have = if is_client {
            self.entity.clients[&caster].mana
        } else {
            self.entity.npcs[&caster].mob.mana
        };
        let mgb = is_client && entry.can_mgb && self.entity.clients[&caster].combat.mgb;
        let mut cost = 0;
        if slot != ITEM && slot != POTION_BELT && mana_used > 0 {
            cost = i64::from(self.rules.f().act_spell_cost(
                &mob,
                entry.id,
                &entry.formula,
                mana_used,
                false,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            ));
            if mgb {
                cost *= 2;
            }
            cost = cost.min(have).max(0);
        }
        let paid_in_hp = cost > 0 && self.do_hp_to_mana_convert(caster, cost);
        if !is_client {
            if cost > 0 && !paid_in_hp {
                let n = self.entity.npcs.get_mut(&caster).unwrap();
                n.mob.mana = (n.mob.mana - cost).max(0);
            }
            return;
        }
        let end_cost = if is_proc {
            0
        } else {
            i64::from(entry.formula.endurance_cost) * if mgb { 2 } else { 1 }
        };
        if mgb {
            self.entity.clients.get_mut(&caster).unwrap().combat.mgb = false;
        }
        let c = self.entity.clients.get_mut(&caster).unwrap();
        if cost > 0 && !paid_in_hp {
            c.mana -= cost;
        }
        if end_cost != 0 {
            c.pay_spell_endurance(end_cost);
        }
        if (cost > 0 && !paid_in_hp) || end_cost != 0 {
            crate::client_packet::heap(|| self.try_trigger_on_cast_requirement(caster)).await;
        }
    }

    /// What `Mob::SpellFinished` does once the spell has landed on every target: `ApplyHealthTransferDamage`, then
    /// (for a client caster) BindSight and a spell with hit numbers send the caster's own buff of the spell again
    /// (`Client::SendBuffNumHitPacket`: the hit count shows in the buff window).
    pub(crate) async fn spell_finished_tail(&mut self, caster: u16, entry: &SpellData) {
        self.apply_health_transfer_damage(caster, entry).await;
        if !self.entity.clients.contains_key(&caster) {
            return;
        }
        let slots: Vec<usize> = self.entity.clients[&caster]
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter(|(_, b)| b.as_ref().is_some_and(|b| b.row.spell_id == entry.id))
            .map(|(i, _)| i)
            .collect();
        if entry.formula.effect_id.contains(&73) {
            for &i in &slots {
                self.send_buff_num_hit_packet(caster, i);
            }
        }
        if entry.numhits != 0
            && let Some(&i) = slots.iter().find(|&&i| {
                self.entity.clients[&caster].buffs.slots[i]
                    .as_ref()
                    .is_some_and(|b| b.row.numhits > 0)
            })
        {
            self.send_buff_num_hit_packet(caster, i);
        }
    }

    async fn spell_finished_body(
        &mut self,
        caster: u16,
        target: u16,
        entry: &Arc<SpellData>,
        is_proc: bool,
    ) {
        let Some(mut mob) = self.spell_mob_for(caster, entry) else {
            return;
        };
        // SpellProcs[].level_override: a buff's proc casts at the level of the buff's caster
        if is_proc && self.proc_level_override > 0 {
            mob.level = self.proc_level_override.min(255) as u8;
            mob.itembonuses.more.effective_casting_level = 0;
            mob.aabonuses.more.effective_casting_level = 0;
            mob.spellbonuses.more.effective_casting_level = 0;
        }
        // DetermineSpellTargets tells the caster why it has no target (spells.cpp:1936-2262); a target id that no longer names
        // anything (`GetMob` gives null) is no target for the single target types
        let st = entry.formula.target_type;
        let gone = matches!(
            st,
            crate::spell_targets::st::TARGET
                | crate::spell_targets::st::TAP
                | crate::spell_targets::st::LDON_CHEST_CURSED
        ) && self.target_unresolved(target);
        let aimed = if gone {
            None
        } else {
            self.spell_aim(caster, target, entry)
        };
        let refusal = match aimed {
            Some(a) => self.aim_refusal(caster, a, entry),
            None if entry.formula.target_type == crate::spell_targets::st::GROUP_NO_PETS
                && self.pet_owner_of(target).is_some() =>
            {
                Some(NO_CAST_ON_PET)
            }
            None => self
                .body_target_refusal(caster, target, entry)
                .or(Some(self.no_target_string(target, entry))),
        };
        if let Some(m) = refusal {
            self.tell_cast_refused(caster, m);
            self.spell_finished_false = true;
            return;
        }
        let Some(center) = aimed else {
            self.spell_finished_false = true;
            return;
        };
        if entry.formula.detrimental && caster != target {
            self.pvp_guard_assist(caster, target);
        }
        // spells.cpp:2489-2552, after the guards are called: out of sight, out of range or too close ends SpellFinished
        // before the cost (a cast checked these at its start and again here)
        if let Err(m) = self.aim_range_check(caster, center, entry, &mob) {
            self.tell_cast_refused(caster, m);
            self.spell_finished_false = true;
            return;
        }
        // SpellFinished: a target optional spell (the mage bolts) flies at its target and lands when it arrives
        if !is_proc && entry.formula.target_type == crate::spell_targets::st::TARGET_OPTIONAL {
            // `if (!TrySpellProjectile(..)) return false` (spells.cpp:2585-2587): no bolt left, the cast is over
            let flying = crate::client_packet::heap(|| {
                self.try_spell_projectile(caster, center, entry, 1.5)
            })
            .await;
            self.spell_finished_false = !flying;
            return;
        }
        let mut targets = self.spell_target_list(caster, center, entry);
        // SpellOnTarget at a corpse (a single target spell reaches it as it does a mob): a detrimental spell is refused there with
        // SPELL_NO_HOLD (spells.cpp:3916-3923)
        // shortcut: only the corpse the caster has targeted. The one an NPC just left by its death has the id of the NPC a trigger
        // or a twincast names, and C++ lands such a spell on the dying NPC object (it re-enters `NPC::Death`, spell_effects.cpp:2950,
        // attack.cpp:5724), silent here; a script's `SpellFinished` at a corpse the caster did not target says nothing here where C++
        // says SPELL_NO_HOLD
        if targets.is_empty()
            && entry.formula.detrimental
            && self.entity.corpses.contains_key(&center)
            && self.mob_target(caster) == Some(center)
            && crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
                == crate::spell_targets::CastAction::Single
        {
            targets.push(center);
        }
        let single_by_client = targets.is_empty()
            && center != caster
            && crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
                == crate::spell_targets::CastAction::Single
            && self
                .entity
                .clients
                .get(&caster)
                .is_some_and(|c| c.pp.gm == 0)
            && self.entity.mob_ref(center).is_some()
            && self.pcnpc_refusal(center, entry).is_none();
        // SpellOnTarget (spells.cpp:3915): a detrimental single target the list dropped still goes to it, which lands it or
        // says SPELL_NO_HOLD
        if single_by_client && entry.formula.detrimental && self.attackable_target(center) {
            targets.push(center);
        }
        // SpellOnTarget (spells.cpp:4165-4262): a beneficial spell a client casts at a target it may not help (an enemy
        // NPC) still sends its cast action, then says "Your spell did not take hold." and lands nothing
        if single_by_client && !entry.formula.detrimental {
            let imod = self.instrument_mod(caster, entry);
            self.send_spell_action(caster, center, &mob, entry, imod);
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                // Chat::SpellFailure, SPELL_NO_HOLD
                c.message_string(289, 263);
            }
            // SpellFinished gives up only for a beneficial buff (spells.cpp:2590); any other goes on to its tail
            if entry.formula.buff_duration != 0 {
                self.spell_finished_false = true;
                return;
            }
        }
        self.note_distance_mods(caster, center, entry, &targets);
        // SpellOnTarget(.., use_resist_adjust = true, ..) for a single target or an area: the callers (procs,
        // triggers, traps) pass the spell's resist_difficulty. shortcut: a script's SpellFinished without a
        // resist_adjust lands with 0 upstream, here with resist_difficulty; pass the script's value when it matters
        let script_resist = self.script_resist_adjust.take();
        let resist = match crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
        {
            crate::spell_targets::CastAction::Group
            | crate::spell_targets::CastAction::HateList => None,
            // a script's `SpellFinished` lands with the adjust it gave (0 by default)
            _ => Some(script_resist.unwrap_or_else(|| i32::from(entry.formula.resist_difficulty))),
        };
        // a grouped bot's single target spell goes through `DoFinishedSpellSingleTarget` (spells.cpp:2570-2575): it gives up before
        // anything lands for its failed "GroupBuffing" check, and otherwise leaves past the refusal of a buff that did not take hold
        let (bot_spread, spread_failed) =
            if crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
                == crate::spell_targets::CastAction::Single
            {
                self.bot_single_spread(caster, center, entry)
            } else {
                (false, false)
            };
        let mut landed = Vec::with_capacity(targets.len());
        for t in targets {
            landed.push(
                crate::client_packet::heap(|| self.land_spell_with(caster, t, &mob, entry, resist))
                    .await,
            );
        }
        // spells.cpp:2590: a single target beneficial buff that `SpellOnTarget` refused (it did not stack, a restriction,
        // an immunity) ends `SpellFinished` with false, before the tail, the nimbus and the mana and endurance it takes.
        // Set last: a nested call left its own.
        let refused = if bot_spread {
            spread_failed
        } else {
            !is_proc && self.single_buff_refused(entry, &landed)
        };
        self.spell_finished_false = refused;
        if self.spell_finished_false {
            return;
        }
        crate::client_packet::heap(|| self.spell_finished_tail(caster, entry)).await;
        // SpellFinished ends with the nimbus of the spell (spells.cpp:2745), whoever called it (a cast does the same in
        // `finish_client_spell`)
        self.send_spell_nimbus(caster, entry.id);
        // a single target Project Illusion cast uses the flag up (the C++ does not for the group form)
        if self.is_illusion_spell(entry.id)
            && crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
                == crate::spell_targets::CastAction::Single
            && let Some(c) = self.entity.clients.get_mut(&caster)
        {
            c.combat.project_illusion = false;
        }
    }

    /// `Mob::CheckItemRaceClassDietyRestrictionsOnCast` (a RoF2 client): the item in `item_slot` refuses its click
    /// effect to a class its class mask leaves out ("Your race, class, or deity cannot use this item." for
    /// ItemEffectClick2, MUST_EQUIP_ITEM for ItemEffectEquipClick), and an equip-click item works only worn.
    /// Only the class is checked, as upstream.
    fn item_click_allowed(&mut self, caster: u16, item_slot: i16) -> bool {
        const EQUIP_CLICK: u8 = 4;
        const CLICK2: u8 = 5;
        const MUST_EQUIP_ITEM: u32 = 179;
        if item_slot == -1 {
            return true;
        }
        let Some(c) = self.entity.clients.get_mut(&caster) else {
            return true;
        };
        let Some((classes, kind)) = c
            .items
            .inv
            .get(item_slot)
            .map(|i| (i.item.Classes, i.item.Click.Type))
        else {
            return true;
        };
        let class_ok = classes == 65535
            || c.class_ == 0
            || classes & crate::item_scroll::class_bit(c.class_) != 0;
        if !class_ok && kind == CLICK2 {
            // eqstr_us.txt line 181 changed in RoF+: the text is sent instead
            c.message(
                crate::inventory::chat_color::YELLOW,
                "Your race, class, or deity cannot use this item.",
            );
            return false;
        }
        let worn = (crate::inventory_profile::invslot::EQUIPMENT_BEGIN
            ..=crate::inventory_profile::invslot::EQUIPMENT_END)
            .contains(&item_slot);
        if kind == EQUIP_CLICK && (!class_ok || !worn) {
            c.message_string(crate::inventory::chat_color::RED, MUST_EQUIP_ITEM);
            return false;
        }
        true
    }

    /// Mob::CastSpell(spell_id, target, CastingSlot::Item, cast_time): the client's cast starts and
    /// runs for `cast_time` ms (the item's, for a click) without a gem, mana or components; an
    /// instant one lands at once.
    pub(crate) async fn cast_spell_from_item_slot(
        &mut self,
        caster: u16,
        target: u16,
        entry: &Arc<SpellData>,
        item_slot: i16,
        cast_time: u32,
    ) {
        self.cast_item_slot(caster, target, entry, item_slot, cast_time, false)
            .await;
    }

    /// `Mob::CastSpell` (spells.cpp:153): `if (casting_spell_id == spell_id) ZeroCastingVars()`, before the is-casting
    /// return. The cast is also the `spellend_timer`, so dropping it disables that too.
    pub(crate) fn zero_casting_if_same(&mut self, id: u16, spell_id: u16) {
        let casting = match self.entity.clients.get_mut(&id) {
            Some(c) => &mut c.casting,
            None => match self.entity.npcs.get_mut(&id) {
                Some(n) => &mut n.mob.casting,
                None => return,
            },
        };
        if casting
            .active
            .as_ref()
            .is_some_and(|a| a.spell.id == spell_id)
        {
            casting.active = None;
        }
    }

    /// `cast_spell_from_item_slot` of a click: `bard_path` says a bard clicked (`DoBardCastingFromItemClick`,
    /// client_packet.cpp:9653), whose instant click does not call `CastSpell` (spells.cpp:7305): no implied target pass-through.
    pub(crate) async fn cast_item_slot(
        &mut self,
        caster: u16,
        target: u16,
        entry: &Arc<SpellData>,
        item_slot: i16,
        cast_time: u32,
        bard_path: bool,
    ) {
        let mut target = target;
        // CastSpell's refusals call `StopCastSpell(spell_id, send_spellbar_enable)` (spells.cpp:159-171, :198-204): the spell bar is
        // enabled again unless an item click is instant (a bard's instant click does not call CastSpell: nothing is sent)
        let enable_on_refusal =
            !(item_slot != -1 && cast_time == 0) && !(bard_path && cast_time == 0);
        // CastSpell zeroes a cast of the same spell first (:153); a bard's instant click does not call it
        if !(bard_path && cast_time == 0) {
            self.zero_casting_if_same(caster, entry.id);
        }
        let Some(c) = self.entity.clients.get_mut(&caster) else {
            return;
        };
        if c.casting.is_casting() {
            if enable_on_refusal {
                self.send_spell_bar_enable(caster, i32::from(entry.id));
            }
            return;
        }
        // CastSpell's Spells:UseSpellImpliedTargeting pass-through (spells.cpp:173-192): every click goes through CastSpell
        // except a bard's instant one. No spell bar enable when an item click is instant (spells.cpp:159-161)
        if !(bard_path && cast_time == 0) && self.rules.b("Spells:UseSpellImpliedTargeting") {
            match self.implied_target(caster, target, entry) {
                Some(t) => target = t,
                None => {
                    // StopCastSpell: no enable only for an instant item click (`item_slot != -1 && cast_time == 0`)
                    if enable_on_refusal {
                        self.send_spell_bar_enable(caster, i32::from(entry.id));
                    }
                    return;
                }
            }
        }
        // EVENT_CAST reports the id CastSpell was given, the caster's own for a spell needing no target when it was 0
        // (`DoCastSpell`, spells.cpp:362-374)
        let event_target = if target == 0 && targetless_cast_type(entry) {
            caster
        } else {
            target
        };
        // DoBardCastingFromItemClick asks the item first, then DoCastingChecksOnCaster (spells.cpp:7302)
        let bard_instant = bard_path && cast_time == 0;
        if bard_instant && !self.item_click_allowed(caster, item_slot) {
            self.send_spell_bar_enable(caster, i32::from(entry.id));
            return;
        }
        // DoCastingChecksOnCaster for the item slot, then DoCastingChecksOnTarget: the cast restriction, the level restriction,
        // charm and the like, and last the invisibility group check (spells.cpp:196-198, :888)
        if self.caster_requirement_fails(caster, entry)
            || self.target_restriction_fails(caster, target, entry)
            || self.invis_requires_group_fails(caster, target, entry)
        {
            if enable_on_refusal {
                self.send_spell_bar_enable(caster, i32::from(entry.id));
            }
            return;
        }
        // then the fades and the mana tap block (spells.cpp:207-228), the item's restriction after them (:238-246) and
        // EVENT_CAST_BEGIN (:248); a bard's instant click never reaches CastSpell (spells.cpp:7298): only the item
        // restriction and the checks above
        if !bard_instant && self.cast_start_fades_and_mana_tap_blocks(caster, entry) {
            self.send_cast_interrupt(caster, entry.id, 22, TARGET_NO_MANA);
            return;
        }
        if !bard_instant && !self.item_click_allowed(caster, item_slot) {
            if cast_time != 0
                && let Some(c) = self.entity.clients.get_mut(&caster)
            {
                // CastSpell zeroes the pulsing song before this check
                c.casting.song = None;
            }
            self.send_spell_bar_enable(caster, i32::from(entry.id));
            return;
        }
        // (a bard's instant click calls SpellFinished directly: no EVENT_CAST_BEGIN, no OP_BeginCast, spells.cpp:7305-7308)
        if !bard_instant && self.cast_begin_cancels(caster, target, entry.id) {
            return;
        }
        // CastSpell: a click's cast time goes through GetActSpellCasttime (spells.cpp:385); BeginCast says the item's
        let run_time = if cast_time != 0 && item_slot != -1 {
            // the focus limits ask which item is clicked (SE 415)
            let mut clicked = |slot| {
                let c = self.entity.clients.get_mut(&caster)?;
                Some(std::mem::replace(&mut c.casting.item_cast_slot, slot))
            };
            let before = clicked(Some(item_slot)).flatten();
            let mob = crate::spell_mods::with_focus_reads(
                true,
                crate::spell_mods::CAST_TIME_FOCI,
                || self.spell_mob_for(caster, entry),
            );
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.casting.item_cast_slot = before;
            }
            mob.map_or(cast_time, |mob| {
                self.rules
                    .f()
                    .act_spell_casttime(&mob, &self.rules.formula, &entry.formula, cast_time as i32)
                    .max(0) as u32
            })
        } else {
            cast_time
        };
        let Some(c) = self.entity.clients.get_mut(&caster) else {
            return;
        };
        // an item click stops the bard's pulsing song (ZeroBardPulseVars; the client is not told)
        c.casting.song = None;
        let cast = Cast {
            spell: entry.clone(),
            target: Some(target),
            slot: 22,
            origin: c.position,
            attacks: 0,
            mana: 0,
            timer: Timer::new(run_time),
            ai_index: 0,
            resist_adjust: 0,
            item_slot,
            item_pays: self
                .entity
                .clients
                .get(&caster)
                .and_then(|c| c.items.inv.get(item_slot))
                .is_some_and(|i| click_pays(i, entry.id)),
            aa_rank: 0,
            recast: None,
            event_target: Some(event_target),
            no_cast_event: bard_path && cast_time == 0,
        };
        if !bard_instant {
            let begin = BeginCast_Struct {
                caster_id: caster,
                spell_id: entry.id,
                cast_time,
            };
            self.entity.queue_close_clients(
                caster,
                false,
                self.rules.i("Range:BeginCast") as f32,
                OP_BeginCast,
                pod::bytes(&begin),
            );
        }
        // Spells:UseItemCastMessage: "Your %1 begins to glow." (BEGINS_TO_GLOW, Chat::FocusEffect)
        // only a timed cast says it: an instant one finishes before the message (spells.cpp:452, :473-478)
        if run_time != 0 && item_slot != -1 && self.rules.b("Spells:UseItemCastMessage") {
            let name = self
                .entity
                .clients
                .get(&caster)
                .and_then(|c| c.items.inv.get(item_slot))
                .map(|i| crate::item_data::ItemDataExt::name(&*i.item));
            if let (Some(name), Some(c)) = (name, self.entity.clients.get_mut(&caster)) {
                c.message_string_args(333, 422, &[name.as_bytes()]);
            }
        }
        if run_time == 0 {
            self.finish_client_spell(caster, cast).await;
        } else if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.casting.active = Some(cast);
        }
    }

    /// Spells:CazicTouchTargetsPetOwner: Cazic Touch and Touch of Vinitras aimed at a pet go to its owner
    /// (and with Bots:CazicTouchBotsOwner those aimed at a bot go to its owner)
    /// (`SPELL_CAZIC_TOUCH` 982, `SPELL_TOUCH_OF_VINITRAS` 2859)
    pub(crate) fn cazic_touch_target(&self, target: u16, spell_id: u16) -> u16 {
        let is_bot = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.bot.is_some());
        if matches!(spell_id, 982 | 2859)
            && !is_bot
            && self.rules.b("Spells:CazicTouchTargetsPetOwner")
        {
            return self.pet_owner_of(target).unwrap_or(target);
        }
        // Bots:CazicTouchBotsOwner (spells.cpp:2416): the same for a bot, whose owner takes the spell
        if matches!(spell_id, 982 | 2859)
            && self.rules.b("Bots:CazicTouchBotsOwner")
            && let Some(owner) = self
                .entity
                .npcs
                .get(&target)
                .and_then(|n| n.bot.as_deref())
                .and_then(|b| b.owner)
        {
            return owner;
        }
        target
    }

    /// `Client::UseDiscipline(spell, target)` from a script: the cast of the Discipline slot, as the client's own.
    pub(crate) fn quest_use_discipline(
        &mut self,
        id: u16,
        spell: u32,
        target: u32,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.quest_use_discipline_body(id, spell, target))
    }

    async fn quest_use_discipline_body(&mut self, id: u16, spell: u32, target: u32) {
        let p = CastSpell_Struct {
            slot: DISCIPLINE_SLOT,
            spell_id: spell,
            inventoryslot: 0xFFFF_FFFF,
            target_id: target,
            cs_unknown1: 0,
            cs_unknown2: 0,
            y_pos: 0.0,
            x_pos: 0.0,
            z_pos: 0.0,
        };
        Box::pin(self.handle_cast_spell(id, pod::bytes(&p))).await;
    }

    pub(crate) async fn handle_cast_spell(&mut self, id: u16, packet: &[u8]) {
        if self.client_ai_controlled(id) {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(13, crate::client_fear::NOT_IN_CONTROL);
            }
            return;
        }
        crate::client_packet::heap(|| self.cast_spell_request(id, packet)).await;
    }

    /// The part of `Mob::CastSpell` after its checks (spells.cpp:207-228): a negate-if-combat buff ends with a cast, Sanctuary
    /// (SPA 312) ends with a cast on anyone but oneself or a detrimental cast (kept: the C++ precedence
    /// `(sanctuary && other target) || detrimental` fades it for any detrimental cast), and a mana tap needs a target that may
    /// be tapped. True when the mana tap is blocked (TARGET_NO_MANA, 191: the caller interrupts the cast).
    pub(crate) fn cast_start_fades_and_mana_tap_blocks(
        &mut self,
        id: u16,
        entry: &SpellData,
    ) -> bool {
        let f = &entry.formula;
        let target_self = f.target_type == 6
            || self
                .entity
                .clients
                .get(&id)
                .map(|c| c.combat.target)
                .or_else(|| self.entity.npcs.get(&id).map(|n| n.combat.target))
                .flatten()
                == Some(id);
        if f.detrimental
            || (self
                .entity
                .mob_ref(id)
                .is_some_and(|m| m.buffs.stats.more.sanctuary)
                && !target_self)
        {
            self.buff_fade_by_effect(id, 312, None);
        }
        if self
            .entity
            .mob_ref(id)
            .is_some_and(|m| m.buffs.stats.negate_if_combat)
        {
            self.buff_fade_by_effect(id, 94, None);
        }
        self.mana_tap_blocked(id, entry)
    }

    /// `Client::CastSpell` of a gem, the Ability or the Discipline slot (`CastSpell_Struct`), for the client
    /// itself or for the AI that controls it (`Client::AI_SpellCast`).
    pub(crate) async fn cast_spell_request(&mut self, id: u16, packet: &[u8]) {
        let Ok(request) = pod::read::<CastSpell_Struct>(packet) else {
            return;
        };
        if packet.len() != size_of::<CastSpell_Struct>() {
            return;
        }
        // Handle_OP_CastSpell: m_TargetRing, kept before anything is checked
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.casting.target_ring = [request.x_pos, request.y_pos, request.z_pos];
        }
        let Ok(mut spell_id) = u16::try_from(request.spell_id) else {
            return;
        };
        // ResetAFKTimer, except for a bard song in a zone without combat
        if let Some(sp) = self.spells.get(spell_id) {
            let non_combat = self
                .zone
                .as_ref()
                .is_some_and(|z| !z.can_combat || z.newzone_data.suspend_buffs != 0);
            if !(non_combat && crate::bard::is_bard_song(sp)) {
                self.reset_afk_timer(id);
            }
        }
        // the Ability slot casts Lay on Hands and Harm Touch (no gem, their own 4300 s timers)
        let ability = request.slot == ABILITY_SLOT;
        if ability {
            match self.ability_spell(id, spell_id) {
                Ok(Some(spell)) => spell_id = spell,
                Ok(None) => return,
                Err(()) => {
                    self.send_cast_interrupt(id, spell_id, request.slot, INTERRUPTED);
                    return;
                }
            }
        }
        // the Discipline slot: Client::UseDiscipline, then the cast with the reuse timer it found
        let discipline = request.slot == DISCIPLINE_SLOT;
        let mut disc_reuse = None;
        if discipline {
            match self.use_discipline(id, spell_id) {
                Ok(reuse) => disc_reuse = reuse,
                Err(()) => {
                    self.send_cast_interrupt(id, spell_id, request.slot, INTERRUPTED);
                    return;
                }
            }
        }
        // Handle_OP_CastSpell (client_packet.cpp:4396): after BreakInvisibleSpells, a gem that does not hold the spell
        // falls through every branch: nothing at all is sent, whatever else the caster's state would have said
        // (a gem 9 to 12 of a server that asks for Mnemonic Retention says so first, client_packet.cpp:4388: later)
        let mnemonic = { request.slot }.clamp(8, 11) == { request.slot }
            && self.rules.b("Spells:RequireMnemonicRetention");
        if !ability
            && !discipline
            && !mnemonic
            && self.entity.clients.get(&id).is_none_or(|c| {
                let gems = c.pp.mem_spells;
                gems.get(request.slot as usize) != Some(&u32::from(spell_id))
            })
        {
            self.break_invisible_spells(id);
            return;
        }
        let Some(entry) = self.spells.get(spell_id).cloned() else {
            return;
        };
        let requested_target = u16::try_from(request.target_id).unwrap_or(0);
        let entry = self.project_illusion_spell(id, requested_target, entry);
        // no focus is read yet: a cast the checks below refuse says nothing of one and costs it no hit
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // Client::UseDiscipline: a bard's discipline without a cast time in the middle of a song is finished
        // beside the song, which goes on (`DoCastingChecksOnCaster`, then `SpellFinished`). The client is sent
        // the reuse time whether the checks pass or not, as in the C++.
        if discipline
            && c.class_ == crate::bard::BARD
            && c.casting.is_casting()
            && entry.formula.cast_time == 0
        {
            let may = !(((c.combat.stun.active() || c.buffs.mezzed) && !entry.cast_not_standing)
                || c.buffs.feared
                || c.combat.dead);
            let origin = c.position;
            let target = if self.entity.mob_ref(requested_target).is_some() {
                requested_target
            } else {
                id
            };
            let cast = Cast {
                mana: 0,
                spell: entry,
                target: Some(target),
                slot: DISCIPLINE_SLOT,
                origin,
                attacks: 0,
                timer: Timer::new(0),
                ai_index: 0,
                resist_adjust: 0,
                item_slot: -1,
                item_pays: false,
                aa_rank: 0,
                recast: disc_reuse.map(|(_, timer, seconds)| (timer, seconds)),
                event_target: None,
                no_cast_event: false,
            };
            if may
                && crate::client_packet::heap(|| self.finish_client_spell_inner(id, &cast, false))
                    .await
                && let Some((timer, seconds)) = cast.recast
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.ptimers.start(timer, seconds, crate::unix_now() as u32);
            }
            if let Some((timer_id, _, seconds)) = disc_reuse {
                self.send_discipline_timer(id, timer_id, seconds);
            }
            return;
        }
        let gems = c.pp.mem_spells;
        let slot = request.slot;
        c.casting.recast.retain(|_, timer| !timer.check());
        // Mob::CastSpell (spells.cpp:153): asking for the spell that is being cast starts it over (ZeroCastingVars)
        if c.casting
            .active
            .as_ref()
            .is_some_and(|a| a.spell.id == spell_id)
        {
            c.casting.active = None;
        }
        let recovering = c
            .casting
            .recovery
            .as_mut()
            .is_some_and(|timer| !timer.check());
        if !c.in_zone() || c.zoning || c.combat_hp() < 0 || c.casting.is_casting() || recovering {
            // CastSpell: "not able to cast now" is StopCastSpell, which frees the client's gem
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        // DoCastingChecksOnCaster: no cast while stunned or mezzed (a spell that needs no standing aside)
        // or feared. StopCastSpell frees the client's spell bar.
        // (and Divine Aura, spells.cpp:566)
        if ((c.combat.stun.active() || c.buffs.mezzed || c.buffs.divine_aura)
            && !entry.cast_not_standing)
            || c.buffs.feared
        {
            self.divine_aura_ends_song(id);
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        // (the spell's reuse timer is read when the cast finishes, CastedSpellFinished: spells.cpp:1417)
        // CheckCastingReq: a linked reuse timer (spells that share a timer id) that is not ready
        let linked = entry.extra.ints.endur_timer_index as u32;
        if linked > 0
            && slot < crate::linked_reuse::MAX_GEMS
            && !self.linked_spell_reuse_ready(id, linked)
        {
            // Mob::StopCastSpell
            // StopCastSpell: the cast bar is free again
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        // Handle_OP_CastSpell: BreakInvisibleSpells
        self.break_invisible_spells(id);
        self.refresh_worn_fx(id);
        let f = &entry.formula;
        // silenced: no spells (disciplines are not spells); SILENCED_STRING. The mute focus (SE 357,
        // `focusFcMute`) is a chance to be silenced for this one cast.
        let muted = self.entity.clients.contains_key(&id)
            && !self.rules.f().is_discipline(entry.id, &entry.formula)
            && {
                let chance = self.focus_effect(id, crate::spell_mods::FocusKind::Mute, &entry);
                chance != 0 && self.roll_percent(i64::from(chance))
            };
        if (muted
            || self
                .entity
                .clients
                .get(&id)
                .is_some_and(|c| c.buffs.silenced))
            && !self.rules.f().is_discipline(entry.id, &entry.formula)
        {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(13, 207);
            }
            // StopCastSpell (spells.cpp:196-199, 550-553): the spell bar, no interrupt
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        let gem = !ability && !discipline;
        // Handle_OP_CastSpell (client_packet.cpp:4388): gems 9 to 12 need that many ranks of Mnemonic Retention (AA 1071)
        if gem
            && (8..=11).contains(&slot)
            && self.rules.b("Spells:RequireMnemonicRetention")
            && self.aa_ranks_of(id, 1071) < i64::from(slot) - 7
        {
            self.send_cast_interrupt(id, spell_id, slot, INTERRUPTED);
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    13,
                    "You do not have the required AA to use this spell slot.",
                );
            }
            return;
        }
        // Handle_OP_CastSpell (client_packet.cpp:4396): a gem that does not hold the spell is answered with nothing
        if gem && gems.get(slot as usize) != Some(&u32::from(spell_id)) {
            return;
        }
        let mut requested = u16::try_from(request.target_id).ok().unwrap_or(0);
        // Spells:UseSpellImpliedTargeting: a spell passes through a target that does not suit it to the target's
        // target (CastSpell, before the casting checks)
        if self.rules.b("Spells:UseSpellImpliedTargeting") {
            match self.implied_target(id, requested, &entry) {
                Some(t) => requested = t,
                None => {
                    // StopCastSpell (spells.cpp:186)
                    self.send_spell_bar_enable(id, i32::from(spell_id));
                    return;
                }
            }
        }
        // EVENT_CAST reports the id the cast was given (the caster's own for a spell needing no target, :362-374), not the
        // Cazic Touch owner SpellFinished lands on
        let event_target = if requested == 0 && targetless_cast_type(&entry) {
            id
        } else {
            requested
        };
        requested = self.cazic_touch_target(requested, entry.id);
        if self.invis_requires_group_fails(id, requested, &entry) {
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        // CastSpell: DoCastingChecksOnTarget (spells.cpp:741) stops a cast whose target is nowhere in the zone and says
        // nothing (the spell bar is freed; a spell aimed at oneself by its type has its target anyway); the target's range, sight and kind are DetermineSpellTargets' and SpellFinished's,
        // when the cast finishes
        let target = match self.spell_aim_slot(id, requested, &entry, false) {
            Some(t) => t,
            None if self.entity.mob_ref(requested).is_none()
                && !self.entity.corpses.contains_key(&requested) =>
            {
                self.send_spell_bar_enable(id, i32::from(spell_id));
                return;
            }
            None => requested,
        };
        // the caster must pass the spell's requirement (before the mana, as DoCastingChecksOnCaster)
        // (a refused check is `StopCastSpell(spell_id, true)`, which only frees the spell bar: no interrupt, no "Your spell is
        // interrupted"; the check says what is wrong itself)
        if self.caster_requirement_fails(id, &entry) {
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        let mana = f.mana.max(0) as u32;
        // the target must pass the spell's restriction
        if self.target_restriction_fails(id, target, &entry) {
            self.send_spell_bar_enable(id, i32::from(spell_id));
            return;
        }
        // after DoCastingChecksOnCaster, the zone and the target (spells.cpp:196-228): the fades and the mana tap block
        if self.cast_start_fades_and_mana_tap_blocks(id, &entry) {
            self.send_cast_interrupt(id, spell_id, slot, TARGET_NO_MANA);
            return;
        }
        if self.cast_begin_cancels(id, requested, spell_id) {
            return;
        }
        let no_fizzle = self.bonus_max(id, 265) as u8;
        let casting_mastery = self.entity.clients[&id]
            .aa
            .ranks
            .get(&83)
            .map_or(0, |r| i64::from(r.0));
        let c = &self.entity.clients[&id];
        let origin = c.position;
        let Some(zone) = self.zone.as_mut() else {
            return;
        };
        let mut rng = FormulaRandom(zone.spawns.random.as_mut());
        // Mob::DoCastSpell
        // DoCastSpell: only a spell cast from a gem can fizzle (`slot < CastingSlot::MaxGems`); a GM is told why not
        if slot < MAX_GEMS && mob.gm != 0 {
            let c = self.entity.clients.get_mut(&id).unwrap();
            c.message(0, "Your GM flag prevents you from fizzling.");
        }
        if slot < MAX_GEMS
            && !passes_fizzle(
                &mob,
                &entry,
                &self.rules,
                &mut rng,
                no_fizzle,
                casting_mastery,
            )
        {
            let c = self.entity.clients.get_mut(&id).unwrap();
            c.mana = (c.mana - i64::from(f.mana.max(0) / 4)).max(0);
            let msg = if crate::bard::is_bard_song(&entry) {
                crate::bard::MISS_NOTE
            } else {
                FIZZLE
            };
            self.send_cast_fizzle(id, spell_id, slot, msg);
            // DoCastSpell: TryTriggerOnCastRequirement
            crate::client_packet::heap(|| self.try_trigger_on_cast_requirement(id)).await;
            return;
        }
        // the cast time's focus says so here (DoCastSpell: after the refusals and the fizzle, before the mana,
        // spells.cpp:381, :423); the others when their number is used, as the cast finishes
        let Some(mob) = crate::spell_mods::with_focus_reads(
            true,
            crate::spell_mods::cast_time_foci(f.cast_time),
            || self.spell_mob_for(id, &entry),
        ) else {
            return;
        };
        // DoCastSpell, after the fizzle roll: too little mana is INSUFFICIENT_MANA, then the interrupt
        // (Mob::DoSpellInterrupt)
        if i64::from(mana) > self.entity.clients[&id].mana {
            let c = self.entity.clients.get_mut(&id).unwrap();
            c.message_string(13, INSUFFICIENT_MANA);
            self.send_cast_interrupt(id, spell_id, slot, INTERRUPTED);
            return;
        }
        let duration = self
            .rules
            .f()
            .act_spell_casttime(&mob, &self.rules.formula, f, f.cast_time as i32)
            .max(0) as u32;
        let begin = BeginCast_Struct {
            caster_id: id,
            spell_id,
            cast_time: f.cast_time,
        };
        // Mob::SendBeginCast
        // DoCastSpell: everybody near sees the cast begin, a discipline aside
        if !discipline {
            self.entity.queue_close_clients(
                id,
                false,
                self.rules.i("Range:BeginCast") as f32,
                OP_BeginCast,
                pod::bytes(&begin),
            );
        }
        // CastSpell (spells.cpp:232): a new song stops the old one now and starts when the cast finishes; any
        // other gem cast leaves it pulsing
        if crate::bard::is_bard_song(&entry)
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.casting.song = None;
        }
        let cast = Cast {
            spell: entry,
            target: Some(target),
            slot,
            origin,
            attacks: 0,
            mana,
            timer: Timer::new(duration),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: -1,
            item_pays: false,
            aa_rank: 0,
            recast: disc_reuse.map(|(_, timer, seconds)| (timer, seconds)),
            event_target: Some(event_target),
            no_cast_event: false,
        };
        if duration == 0 {
            crate::client_packet::heap(|| self.finish_client_spell(id, cast)).await;
        } else {
            self.entity.clients.get_mut(&id).unwrap().casting.active = Some(cast);
        }
        // UseDiscipline: the cast began, so the client shows the reuse time
        if let Some((timer_id, _, seconds)) = disc_reuse {
            self.send_discipline_timer(id, timer_id, seconds);
        }
    }

    /// `Client::UseDiscipline` up to its `CastSpell`: may the client use the discipline now? Err: it may
    /// not (the caller interrupts the cast). Ok: the reuse timer the finished cast starts, as (discipline
    /// timer id, persistent timer, seconds), or None for a discipline without a reuse time.
    /// (A bard's instant discipline in the middle of a song is finished beside the song by the caller.)
    pub(crate) fn use_discipline(
        &mut self,
        id: u16,
        spell_id: u16,
    ) -> Result<Option<(u32, u32, u32)>, ()> {
        const MELEE_SILENCE: u32 = 5806;
        const SNEAK_RESTRICT: u32 = 9240;
        const DISC_LEVEL_USE_ERROR: u32 = 13004;
        const CHAT_SPELL_FAILURE: u32 = 289;
        const ST_SELF: i32 = 6;
        let entry = self.spells.get(spell_id).cloned();
        let now_ms = crate::timer::current_time();
        let now = crate::unix_now() as u32;
        // Mob::HasDiscBuff
        // HasDiscBuff: a discipline that is a buff on oneself (`IsDisciplineBuff`) runs already
        let has_disc_buff = self.entity.clients.get(&id).is_some_and(|c| {
            c.buffs
                .slots
                .get(crate::buffs::DISC_SLOT)
                .is_some_and(Option::is_some)
        });
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return Err(());
        };
        let not_standing = entry.as_ref().is_some_and(|e| e.cast_not_standing);
        // don't let the client waste a reuse timer when it cannot use the discipline
        if ((c.combat.stun.active() || c.buffs.mezzed) && !not_standing)
            || c.buffs.feared
            || c.buffs.amnesiac
        {
            if c.buffs.amnesiac {
                c.message_string(13, MELEE_SILENCE);
            }
            return Err(());
        }
        let learned = c.pp.disciplines.values;
        if spell_id == 0 || !learned.contains(&u32::from(spell_id)) {
            return Err(());
        }
        let Some(entry) = entry else {
            c.message(13, "This tome Contains invalid knowledge.");
            return Err(());
        };
        if c.buffs.divine_aura && !entry.cast_not_standing {
            return Err(());
        }
        let level_to_use = usize::from(c.class_)
            .checked_sub(1)
            .and_then(|i| entry.formula.classes.get(i))
            .copied()
            .unwrap_or(255);
        if level_to_use == 255 {
            c.message(13, "Your class cannot learn from this tome.");
            return Err(());
        }
        if level_to_use > c.level {
            c.message_string(13, DISC_LEVEL_USE_ERROR);
            return Err(());
        }
        if c.endurance < i64::from(entry.formula.endurance_cost) {
            c.message(11, "You are too fatigued to use this skill right now.");
            return Err(());
        }
        // a sneak attack discipline needs four seconds of hiding first
        if entry.sneak && (!c.combat.hidden || now_ms.wrapping_sub(c.combat.tm_hidden) < 4000) {
            c.message_string(CHAT_SPELL_FAILURE, SNEAK_RESTRICT);
            return Err(());
        }
        if entry.formula.buff_duration_formula != 0
            && entry.formula.target_type == ST_SELF
            && has_disc_buff
        {
            return Err(());
        }
        let timer_id = entry.extra.ints.endur_timer_index as u32;
        let timer = DISCIPLINE_REUSE_START.wrapping_add(timer_id);
        if !c.ptimers.expired(timer, false, now) {
            let left = c.ptimers.remaining(timer, now);
            c.message(
                0,
                &format!(
                    "You can use this discipline in {}.",
                    crate::strings::seconds_to_time(i64::from(left))
                ),
            );
            return Err(());
        }
        if entry.formula.recast_time == 0 {
            return Ok(None);
        }
        // the reuse time less the focus (SE 310), compared the way upstream does (unsigned): a focus
        // past it leaves none and clears the timer
        let reuse = entry.formula.recast_time / 1000;
        let focus =
            self.focus_effect(id, crate::spell_mods::FocusKind::ReduceRecast, &entry) as u32;
        if focus > reuse {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.ptimers.clear(timer);
            }
            return Ok(None);
        }
        let reuse = reuse - focus;
        Ok((reuse > 0).then_some((timer_id, timer, reuse)))
    }

    /// The `CastingSlot::Ability` branch of `Handle_OP_CastSpell`: Lay on Hands for a Paladin, Harm Touch (the
    /// version the level has) for a Shadow Knight, each on its timer. Ok(None): not the class's ability.
    /// Err: the timer holds ("Ability recovery time not yet met.").
    fn ability_spell(&mut self, id: u16, spell: u16) -> Result<Option<u16>, ()> {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return Ok(None);
        };
        let level = c.level;
        // persistent timers: a zone change or a camp does not make the ability ready
        let (timer, pick) = if spell == SPELL_LAY_ON_HANDS && c.has_class(3) {
            (crate::ptimer::LAY_HANDS, SPELL_LAY_ON_HANDS)
        } else if matches!(spell, SPELL_HARM_TOUCH | SPELL_HARM_TOUCH2) && c.has_class(5) {
            (
                crate::ptimer::HARM_TOUCH,
                if level < 40 {
                    SPELL_HARM_TOUCH
                } else {
                    SPELL_HARM_TOUCH2
                },
            )
        } else {
            return Ok(None);
        };
        let now = crate::unix_now() as u32;
        if !c.ptimers.expired(timer, false, now) {
            c.message(13, "Ability recovery time not yet met.");
            return Err(());
        }
        c.ptimers.start(timer, KNIGHT_REUSE_SECONDS as u32, now);
        Ok(Some(pick))
    }

    /// `IsIllusionSpell`: an illusion effect on a self spell
    pub(crate) fn is_illusion_spell(&self, spell: u16) -> bool {
        self.spells
            .get(spell)
            .is_some_and(|s| s.formula.effect_id.contains(&58) && s.formula.target_type == 6)
    }

    /// `CastSpell` with Project Illusion on: an illusion spell aimed at a player (not an NPC) of a group or
    /// raid goes to the whole group and pets instead (target type 43), with a range of 100.
    pub(crate) fn project_illusion_spell(
        &self,
        id: u16,
        requested: u16,
        entry: Arc<SpellData>,
    ) -> Arc<SpellData> {
        let on = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.combat.project_illusion);
        if !on
            || !self.is_illusion_spell(entry.id)
            || self.entity.npcs.contains_key(&requested)
            || (self.group_id_of_client(id).is_none() && self.raid_of_client(id).is_none())
        {
            return entry;
        }
        let mut e = (*entry).clone();
        e.formula.target_type = crate::spell_targets::st::GROUP_CLIENT_AND_PET;
        e.range = 100.0;
        Arc::new(e)
    }

    /// `DetermineSpellTargets` for a cast's target, with the string SpellFinished tells the caster when the target is refused (0: none):
    /// CANT_SEE_TARGET for a detrimental spell out of sight (unless npc_no_los, a harmony or a target optional
    /// spell), TARGET_OUT_OF_RANGE past the spell's range plus the size mod (GetRangeDistTargetSizeMod),
    /// TARGET_TOO_CLOSE inside its min_range.
    pub(crate) fn cast_center_why(
        &self,
        caster: u16,
        requested: u16,
        spell: &SpellData,
        mob: &Mob,
        item: bool,
    ) -> Result<u16, u32> {
        // DetermineSpellTargets: ST_GroupNoPets aimed at a pet (/tgb on a pet) says NO_CAST_ON_PET
        let aim = self.spell_aim_slot(caster, requested, spell, item).ok_or(
            if spell.formula.target_type == crate::spell_targets::st::GROUP_NO_PETS
                && self.pet_owner_of(requested).is_some()
            {
                NO_CAST_ON_PET
            } else {
                // DetermineSpellTargets: the corpse and pet strings, else the body type ones (CANNOT_AFFECT_NPC,
                // SPELL_NEED_TAR); 0 says nothing
                match self.no_target_string(requested, spell) {
                    0 => self
                        .body_target_refusal(caster, requested, spell)
                        .unwrap_or(0),
                    string => string,
                }
            },
        )?;
        if let Some(m) = self.aim_refusal(caster, aim, spell) {
            return Err(m);
        }
        self.aim_range_check(caster, aim, spell, mob)
    }

    /// What `Mob::SpellFinished` does with an aimed spell before it takes anything (spells.cpp:2489-2552): CANT_SEE_TARGET for a
    /// detrimental spell out of sight, TARGET_OUT_OF_RANGE / TARGET_TOO_CLOSE for a target outside the spell's range band (a
    /// revive spell: the corpse within range), and for a group spell aimed at another's group the AE range.
    pub(crate) fn aim_range_check(
        &self,
        caster: u16,
        aim: u16,
        spell: &SpellData,
        mob: &Mob,
    ) -> Result<u16, u32> {
        use crate::spell_targets::{CastAction, cast_action};
        let rez = self.rez_target(aim, spell);
        let action = cast_action(spell.formula.target_type, spell.range);
        // an AE duration spell is aimed on a beacon (spells.cpp:2467): no sight check, no size modifier
        let beacon = crate::beacons::is_ae_duration_spell(spell);
        if aim == caster {
            return Ok(aim);
        }
        let single = matches!(action, CastAction::Single | CastAction::AeTarget);
        let group = matches!(action, CastAction::Group);
        if !(rez || beacon || single || group) {
            return Ok(aim);
        }
        let (a, b) = self
            .combat_body(caster)
            .zip(self.combat_body_or_corpse(aim))
            .ok_or(0u32)?;
        let mut range = if rez || (single && !beacon) {
            // targeted: in sight for a detrimental spell, then within the range band
            if !rez
                && !spell.npc_no_los
                && spell.formula.detrimental
                && !crate::spell_hate::is_harmony_spell(spell)
                && spell.formula.target_type != crate::spell_targets::st::TARGET_OPTIONAL
                && (!self.melee_los(a, b) || !self.check_water_los(a, b))
            {
                return Err(CANT_SEE_TARGET);
            }
            spell.range + crate::special_attacks::range_size_mod(a.size, b.size)
        } else if beacon {
            spell.range
        } else {
            // a group spell aimed at another's group (/tgb): that target must be within the spell's AE range
            // (spells.cpp:2508)
            spell.aoe_range
        };
        range = self.rules.f().act_spell_range(mob, range);
        // spells.cpp:2513: Project Illusion reaches only 100
        if self.is_illusion_spell(spell.id)
            && self
                .entity
                .clients
                .get(&caster)
                .is_some_and(|c| c.combat.project_illusion)
        {
            range = 100.0;
        }
        let d = distance(a, b);
        if d > range * range {
            Err(TARGET_OUT_OF_RANGE)
        } else if d < spell.min_range * spell.min_range {
            Err(TARGET_TOO_CLOSE)
        } else {
            Ok(aim)
        }
    }

    /// SpellFinished's refusal of the target: the string to the caster, red
    pub(crate) fn tell_cast_refused(&mut self, id: u16, string_id: u32) {
        if string_id != 0
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.message_string(crate::inventory::chat_color::RED, string_id);
        }
    }

    /// Mob::SpellProcess for clients: a cast whose timer ran out is finished
    pub(crate) async fn process_client_spells(&mut self) {
        let ids: Vec<_> = self.entity.clients.keys().copied().collect();
        for id in ids {
            // a cast that ended earlier in this pass may have taken the client out of the list: it left
            // the zone, or it died and its corpse keeps the id (the client has a new one)
            self.sync_stun_state(id);
            let Some(c) = self.entity.clients.get_mut(&id) else {
                continue;
            };
            if c.casting
                .active
                .as_mut()
                .is_some_and(|cast| cast.timer.check())
                && let Some(cast) = c.casting.active.take()
            {
                // boxed here, where a cast ends: the pass itself stays a small future
                crate::client_packet::heap(|| self.finish_client_spell(id, cast)).await;
            }
        }
    }

    async fn finish_client_spell(&mut self, id: u16, cast: Cast) {
        if cast.item_slot >= 0
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.casting.item_cast_slot = Some(cast.item_slot);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.casting.finishing_spell = cast.spell.id;
            c.casting.finishing_aa = cast.aa_rank;
        }
        // CastedSpellFinished's spell target is taken when the cast finishes, before the spell lands (spells.cpp:1468)
        let event_id = cast.event_target.or(cast.target).unwrap_or(0);
        let event_ref = self.mob_entref(event_id);
        let ok = self.finish_client_spell_inner(id, &cast, true).await;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.casting.finishing_spell = 0;
            c.casting.finishing_aa = 0;
            c.casting.item_cast_slot = None;
            // SpellFinished: "handles AA and Discipline recast timers" (the AA one is below)
            if ok
                && cast.slot == DISCIPLINE_SLOT
                && let Some((timer, seconds)) = cast.recast
            {
                c.ptimers.start(timer, seconds, crate::unix_now() as u32);
            }
        }
        if cast.aa_rank != 0 {
            if ok {
                self.aa_cast_finished(id, cast.aa_rank, cast.recast).await;
            } else {
                self.aa_cast_failed(id, cast.aa_rank);
            }
        }
        // EVENT_CAST of CastedSpellFinished, once SpellFinished answered true and handled the AA timer (spells.cpp:1744-1790): for
        // every cast that ran its time, a client's gem, item click, AA and discipline and a script's CastSpell; not for a bard's
        // instant item click, which calls SpellFinished directly (:7305-7308)
        if ok && !cast.no_cast_event {
            self.cast_event(id, cast.spell.id, event_id, event_ref);
        }
    }

    /// CastedSpellFinished + SpellFinished; `casted` false is SpellFinished alone (an instant AA):
    /// no interruption, mana or reagent checks and no interrupt packet when the target fails.
    /// `Mob::CastedSpellFinished`, "Check for consumables and Reagent focus items". False when the cast was
    /// interrupted for a missing component or instrument.
    ///
    /// A bard's song from a gem needs an instrument type, not an item: `NoexpendReagent1` names the Hand
    /// Drum (13000), Wooden Flute (13001), Lute (13011) or Horn (13012), and the bard needs a percussion,
    /// wind, stringed or brass modifier from an item (SONG_NEEDS_DRUM 405 .. SONG_NEEDS_BRASS 408).
    /// Any other cast needs each component in the worn and personal slots (the count may be spread over
    /// stacks) and reads MISSING_SPELL_COMP (272) and MISSING_SPELL_COMP_ITEM (433) per missing item;
    /// the components whose `NoexpendReagent` differs are then deleted one at a time. Nothing is asked
    /// of an instant click item, after a lucky reagent focus roll (SE 131), of a pet summon with
    /// Character:PetsUseReagents off, or of a bard song from an item. A GM finishes the cast anyway.
    async fn spell_components(&mut self, id: u16, cast: &Cast, mob: &Mob) -> bool {
        const WORN_PERSONAL: u8 = INV_WHERE_WORN | INV_WHERE_PERSONAL;
        let entry = &cast.spell;
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let instant_click = cast.item_slot >= 0
            && c.items
                .inv
                .get(cast.item_slot)
                .is_some_and(|i| i.item.CastTime == 0);
        if instant_click {
            return true;
        }
        let keep = self.focus_effect(id, crate::spell_mods::FocusKind::ReagentCost, entry);
        // `zone->random.Roll(reg_focus)` (spells.cpp:1583) draws whatever the focus is, none at all included
        if self.roll_percent(i64::from(keep)) {
            return true;
        }
        let gm = mob.gm != 0;
        let is_song = crate::bard::is_bard_song(entry);
        let song_mode = mob.class == crate::bard::BARD
            && is_song
            && cast.slot < MAX_GEMS
            && entry.formula.buff_duration != 0xFFFF;
        let no_pet_reagents = !self.rules.b("Character:PetsUseReagents")
            && entry.formula.effect_id.iter().any(|&e| e == 33 || e == 71);
        let components: Vec<(i32, i32, i32)> = (0..4)
            .map(|i| {
                (
                    entry.components[i],
                    entry.component_counts[i],
                    entry.no_expend[i],
                )
            })
            .filter(|&(item, count, _)| item > 0 && count > 0)
            .collect();
        if song_mode {
            let b = &mob.itembonuses;
            let (modifier, string) = match entry.no_expend[0] {
                13000 => (b.percussion_mod, 405),
                13001 => (b.wind_mod, 406),
                13011 => (b.stringed_mod, 407),
                13012 => (b.brass_mod, 408),
                _ => return true,
            };
            if modifier != 0 {
                return true;
            }
            // upstream says it once for each component of the song
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return false;
            };
            for _ in &components {
                c.message_string(13, string);
                if gm {
                    c.message(
                        0,
                        "Your GM flag allows you to finish casting even though you're missing a required instrument.",
                    );
                } else {
                    self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
                    return false;
                }
            }
            return true;
        }
        if no_pet_reagents || (is_song && cast.item_slot >= 0) {
            return true;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let missing: Vec<u32> = components
            .iter()
            .filter(|&&(item, count, _)| {
                c.items
                    .inv
                    .has_item(item as u32, count.min(255) as u8, WORN_PERSONAL)
                    < 0
            })
            .map(|&(item, _, _)| item as u32)
            .collect();
        if !missing.is_empty() {
            self.load_items(missing.clone()).await;
            let names: Vec<_> = missing.iter().map(|&i| self.get_item(i)).collect();
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return false;
            };
            c.message_string(13, 272);
            for item in names.iter().flatten() {
                c.message_string_args(
                    13,
                    433,
                    &[crate::item_data::ItemDataExt::name(&**item).as_bytes()],
                );
            }
            if !gm {
                self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
                return false;
            }
            c.message(
                0,
                "Your GM flag allows you to finish casting even though you're missing required components.",
            );
            return true;
        }
        for (item, count, no_expend) in components {
            if no_expend == item {
                continue;
            }
            for _ in 0..count {
                let slot = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(-1, |c| c.items.inv.has_item(item as u32, 1, WORN_PERSONAL));
                if slot < 0 {
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.message(13, "ERROR: reagent item disappeared while processing?");
                    }
                    continue;
                }
                self.delete_item_in_inventory(id, slot, 1, true, true).await;
            }
        }
        true
    }

    /// `MessageCloseString(this, true, Range:SpellMessages, Chat::Spells, OTHER_REGAIN_CAST, GetCleanName())`: "<name> regains
    /// concentration and continues casting." to the clients near, whatever the caster.
    pub(crate) fn tell_others_regain_cast(&mut self, id: u16) {
        const OTHER_REGAIN_CAST: u32 = 1033;
        const CHAT_SPELLS: u32 = 264;
        let name = self.clean_name(id);
        if let Some(from) = self.combat_body(id) {
            let range = self.rules.i("Range:SpellMessages") as f32;
            for c in self.entity.clients.values_mut() {
                if c.id != id && crate::combat::dist_squared((&*c).into(), from) <= range * range {
                    c.message_string_args(CHAT_SPELLS, OTHER_REGAIN_CAST, &[&name]);
                }
            }
        }
    }

    async fn finish_client_spell_inner(&mut self, id: u16, cast: &Cast, casted: bool) -> bool {
        // ChannelChanceItems (SE 344) for an item click, ChannelChanceSpells (SE 235) otherwise
        let channel_bonus =
            self.bonus_sum_limit(id, if cast.item_slot >= 0 { 344 } else { 235 }, None);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let entry = &cast.spell;
        if c.combat.dead || !c.in_zone() || c.zoning {
            return false;
        }
        // CastedSpellFinished (spells.cpp:1417): a gem's spell whose reuse timer still runs says SPELL_RECAST and stops,
        // after the cast time
        if casted
            && cast.slot < MAX_GEMS
            && cast.item_slot < 0
            && cast.aa_rank == 0
            && entry.formula.recast_time > 1000
        {
            c.casting.recast.retain(|_, timer| !timer.check());
            // the check is the persistent timer's (`GetPTimers().Expired`, whole seconds from a start in whole seconds, the
            // recast time cut to whole seconds): a recast of 4.5 s is over 4 s after the finish of the cast before; the zone's
            // millisecond timer answers for what has no persistent one
            let now = crate::unix_now() as u32;
            let ty = crate::ptimer::SPELL_START + u32::from(entry.id);
            let running = if c.ptimers.has(ty) {
                let over = c.ptimers.expired(ty, false, now);
                if over {
                    c.casting.recast.remove(&entry.id);
                }
                !over
            } else {
                c.casting.recast.contains_key(&entry.id)
            };
            if running {
                c.message_string(13, 236);
                self.send_spell_mana(id, entry.id, cast.slot as i32, false);
                return false;
            }
        }
        // the regain concentration check (a bard moves and is hit freely)
        let regain = if casted && c.class_ != crate::bard::BARD {
            interrupt_chance(
                cast.origin,
                c.position,
                // GetSkill: with the skill modifier of the worn items
                crate::bonuses::ItemBonuses::calc(c, &self.rules).modded_skill(
                    eq_formulas::mob::skill::CHANNELING,
                    c.pp.skills[eq_formulas::mob::skill::CHANNELING],
                ) as _,
                cast.attacks,
                channel_bonus,
            )
        } else {
            None
        };
        let interrupted = casted
            // (no mana check: SpellFinished takes what is left when the cost is more)
            // (a stun interrupted the cast when it landed, Mob::Stun; CastedSpellFinished does not look at it)
            && (c.buffs.mezzed
                || (!entry.uninterruptible
                    && regain.is_some_and(|chance| {
                        self.zone.as_mut().unwrap().spawns.random.real(0.0, 100.0)
                            > f64::from(chance)
                    })));
        if interrupted {
            self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
            return false;
        }
        // CastedSpellFinished (spells.cpp:1478): a gem song starts here: its pulses, and its skill ups
        if casted
            && cast.slot < MAX_GEMS
            && cast.item_slot < 0
            && cast.aa_rank == 0
            && entry.formula.buff_duration != 0xFFFF
        {
            self.start_song(id, &cast.spell, cast.slot, cast.target.unwrap_or(id));
        }
        // "You regain your concentration and continue your casting." and the others' line
        let regain_conc = regain.is_some();
        if regain_conc {
            const REGAIN_AND_CONTINUE: u32 = 270;
            const CHAT_SPELLS: u32 = 264;
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(CHAT_SPELLS, REGAIN_AND_CONTINUE);
            }
            self.tell_others_regain_cast(id);
        }
        // (the cast time's focus spoke when the cast began)
        let Some(mob) =
            crate::spell_mods::with_focus_reads(false, crate::spell_mods::CAST_TIME_FOCI, || {
                self.spell_mob_for(id, entry)
            })
        else {
            return false;
        };
        // CastedSpellFinished: the components go before SpellFinished's range, sight and target checks
        if casted && !self.spell_components(id, cast, &mob).await {
            return false;
        }
        // GetItemSlotToConsumeCharge (spells.cpp:1734, 7399): the item of a click is gone from its slot. The C++
        // says so, interrupts and still lands the spell; here the cast stops, or the clicky would cost no charge
        // (a guard kept beyond the C++). Nor does another item moved there stand in for it: it, or an augment
        // of it, has this click effect, and it pays a charge if the one clicked did.
        if cast.item_slot >= 0 {
            let clicks =
                |i: &crate::item_instance::ItemInstance| i.item.Click.Effect == i32::from(entry.id);
            let present = self.entity.clients.get(&id).is_some_and(|c| {
                c.items.inv.get(cast.item_slot).is_some_and(|i| {
                    if cast.item_pays {
                        click_pays(i, entry.id)
                    } else {
                        clicks(i) || (0..6u8).filter_map(|r| i.augment(r)).any(clicks)
                    }
                })
            });
            if !present {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(
                        13,
                        &format!(
                            "Casting Error: Active casting item not found in inventory slot {}",
                            cast.item_slot
                        ),
                    );
                }
                self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
                return false;
            }
        }
        let center = match cast
            .target
            .map(|target| self.cast_center_why(id, target, entry, &mob, cast.slot == 22))
        {
            Some(Ok(t)) => Some(t),
            Some(Err(why)) => {
                // DetermineSpellTargets: a target that is gone is SPELL_NEED_TAR (214)
                let gone = why == 0 && cast.target.is_some_and(|t| self.combat_body(t).is_none());
                self.tell_cast_refused(id, if gone { 214 } else { why });
                None
            }
            None => None,
        };
        let Some(center) = center else {
            // SpellFinished false: CastedSpellFinished's StopCasting (OP_ManaChange only, no interrupt)
            if casted {
                self.send_spell_mana(id, entry.id, stop_casting_slot(cast.slot), false);
            }
            return false;
        };
        // an instant AA or discipline is a direct SpellFinished (aa.cpp:1342, effects.cpp:952)
        if !casted && direct_finish_finds_no_target(entry) {
            return false;
        }
        let ae = !matches!(
            crate::spell_targets::cast_action(entry.formula.target_type, entry.range),
            crate::spell_targets::CastAction::Single
        );
        // a Mass Group Buff turns a group buff into one that hits everyone in range
        let mgb = entry.can_mgb
            && self.entity.clients.get(&id).is_some_and(|c| c.combat.mgb)
            && crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
                == crate::spell_targets::CastAction::Group;
        // an AE duration spell is aimed at a beacon that casts the waves (`beacons.rs`)
        let ae_duration = crate::beacons::is_ae_duration_spell(entry);
        let mut targets = if mgb {
            self.mass_group_buff_targets(id, entry)
        } else if ae_duration {
            Vec::new()
        } else {
            self.spell_target_list(id, center, entry)
        };
        // SpellFinished hands a single target to SpellOnTarget as it is (spells.cpp:2574): a beneficial spell a player
        // aims at an NPC it may not help stays, and SpellOnTarget sends the cast action and SPELL_NO_HOLD
        // (spells.cpp:4166-4262) and the cast goes on to take its mana. Before, the cast ended with a spell bar enable.
        if targets.is_empty()
            && !ae
            && center != id
            && self.entity.clients.contains_key(&id)
            && self.entity.mob_ref(center).is_some()
            && (!entry.formula.detrimental || self.attackable_target(center))
        {
            targets.push(center);
        }
        if targets.is_empty() && !ae {
            if casted {
                self.send_spell_mana(id, entry.id, stop_casting_slot(cast.slot), false);
            }
            return false;
        }
        // SE_ReduceReuseTimer: a long recast of a spell (not an item click, whose focus needs SE 415) is shorter
        let recast_ms = if entry.formula.recast_time > 1000
            && cast.item_slot < 0
            && !self.rules.f().is_discipline(entry.id, &entry.formula)
        {
            let reduction =
                i64::from(self.focus_effect(id, crate::spell_mods::FocusKind::ReduceRecast, entry));
            (i64::from(entry.formula.recast_time) - reduction * 1000).max(0) as u32
        } else {
            entry.formula.recast_time
        };
        let cost = self
            .rules
            .f()
            .act_spell_cost(
                &mob,
                entry.id,
                &entry.formula,
                cast.mana as i32,
                false,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            )
            .max(0) as u32;
        self.note_distance_mods(id, center, entry, &targets);
        // SpellOnTarget(.., use_resist_adjust = true, resist_adjust): a single target, an area, a beam or a cone
        // lands with the cast's resist adjust (CastSpell: the spell's resist_difficulty unless given); a group,
        // an MGB and a hate list cast land without one
        let resist = match crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
        {
            crate::spell_targets::CastAction::Group
            | crate::spell_targets::CastAction::HateList => None,
            _ if mgb => None,
            _ => Some(if cast.resist_adjust != 0 {
                cast.resist_adjust
            } else {
                i32::from(entry.formula.resist_difficulty)
            }),
        };
        // SpellFinished: a target optional spell (the mage bolts) is sent as a projectile that lands when it arrives; with no
        // bolt left the cast is over (spells.cpp:2582-2587)
        let bolt = entry.formula.target_type == crate::spell_targets::st::TARGET_OPTIONAL;
        let mut landed = Vec::with_capacity(targets.len());
        if bolt {
            if !crate::client_packet::heap(|| self.try_spell_projectile(id, center, entry, 1.5))
                .await
            {
                if casted {
                    self.send_spell_mana(id, entry.id, stop_casting_slot(cast.slot), false);
                }
                return false;
            }
        } else {
            for &target in &targets {
                landed.push(
                    crate::client_packet::heap(|| {
                        self.land_spell_with(id, target, &mob, entry, resist)
                    })
                    .await,
                );
            }
        }
        // SpellFinished: a single target beneficial buff that `SpellOnTarget` does not land (invulnerable, immune, stacking,
        // restrictions) ends the cast with no mana, timer or charge taken (spells.cpp:2590)
        if !bolt && self.single_buff_refused(entry, &landed) {
            if casted {
                self.send_spell_mana(id, entry.id, stop_casting_slot(cast.slot), false);
            }
            return false;
        }
        // the landing may have killed the caster (a damage shield, a reflect): nothing more to take from it
        if !self.entity.clients.contains_key(&id) {
            return false;
        }
        // an MGB costs twice the mana (never more than there is) and is used up
        let mgb_cost = entry.can_mgb && self.entity.clients[&id].combat.mgb;
        let cost = if mgb_cost { cost * 2 } else { cost };
        if mgb_cost {
            self.entity.clients.get_mut(&id).unwrap().combat.mgb = false;
        }
        // DoHPToManaCovert: an SE_HPToMana buff pays the cost in hit points and keeps the mana
        let paid_in_hp = cost > 0 && self.do_hp_to_mana_convert(id, i64::from(cost));
        let c = self.entity.clients.get_mut(&id).unwrap();
        if !paid_in_hp && cost > 0 {
            // SetMana(GetMana() - mana_used), for a `mana_used > 0`: in `Mob::SpellFinished` that is `Mob::SetMana` (mob.h:671
            // is not virtual), which reports nothing. The OP_ManaChange comes with the next `mana_timer` tick, after
            // StopCasting's own OP_ManaChange (found by the differential `spells` scenario: the C++ order is
            // StopCasting's, then the report with no spell)
            c.set_mana_raw(c.mana - i64::from(cost));
        }
        // SpellFinished: the endurance cost, a discipline's or not (twice for an MGB), never more
        // than there is; a negative cost gives endurance back
        let end_cost = i64::from(entry.formula.endurance_cost) * if mgb_cost { 2 } else { 1 };
        if end_cost != 0 {
            c.pay_spell_endurance(end_cost);
        }
        // CastedSpellFinished: the rapid recast timer, `delaytimer` with a 10 ms `spellend_timer` (spells.cpp:1847).
        // The spell's own recovery_time is not read here: upstream never enforces it as a lockout.
        c.casting.recovery = Some(Timer::new(10));
        // a discipline's reuse is its persistent timer, not the gem's
        // (`recast_time > 1000`: a spell with a shorter recast starts no timer, spells.cpp:2812)
        if recast_ms != 0 && entry.formula.recast_time > 1000 && cast.slot != DISCIPLINE_SLOT {
            // SpellFinished: "Setting long reuse timer", kept through a zone change
            let persist = entry.formula.recast_time > 1000 && entry.extra.ints.is_discipline == 0;
            c.start_spell_recast(entry.id, recast_ms, persist);
        }
        // a gem cast starts the linked reuse timer: the recast time less what the focus took off
        let linked = entry.extra.ints.endur_timer_index as u32;
        if linked > 0 && cast.slot < crate::linked_reuse::MAX_GEMS {
            let adjust = entry.formula.recast_time.saturating_sub(recast_ms);
            let secs = (entry.formula.recast_time / 1000).wrapping_sub(adjust / 1000);
            self.set_linked_spell_reuse_timer(id, linked, secs);
        }
        if (cost > 0 && !paid_in_hp) || end_cost != 0 {
            crate::client_packet::heap(|| self.try_trigger_on_cast_requirement(id)).await;
        }
        if ae_duration {
            // the beacon sits at the target (a point blank spell: at the caster); the heading
            // stays north unless Spells:FixBeaconHeading, which nothing reads here
            let at = if entry.formula.target_type == crate::spell_targets::st::AE_CASTER {
                None
            } else {
                cast.target
            };
            // a ring spell: the beacon sits at the ring location
            let ring = (entry.formula.target_type == crate::spell_targets::st::RING)
                .then(|| self.target_ring_pos(id));
            if let Some(mut pos) = ring.or_else(|| {
                at.and_then(|t| self.mob_pos(t))
                    .or_else(|| self.mob_pos(id))
            }) {
                pos[3] = 0.0;
                self.add_beacon(pos, id, &cast.spell, cast.resist_adjust);
            }
        }
        // SpellFinished: the caster shows the spell's nimbus unless it already wears it
        self.send_spell_nimbus(id, entry.id);
        // CastedSpellFinished's foci (spells.cpp:1753-1757): not for the casts that call SpellFinished directly, an instant AA, an
        // instant discipline and a bard's instant item click
        if casted && !cast.no_cast_event {
            crate::client_packet::heap(|| self.after_cast_foci(id, entry)).await;
        }
        // CastedSpellFinished, a cast from a gem: after the linked reuse timer above (OP_LinkedReuse "comes
        // before the OP_Memorize") the gem's own refresh with what a focus took off the reuse time
        // (MemorizeSpell, memSpellSpellbar = 3). A bard's song gets the gem refresh only with
        // Character:EnableBardMelody (upstream writes `RuleB(Spells, EnableBardMelody)`; the macro ignores
        // the category).
        // (Client::MemorizeSpell takes any slot inside the spellbook, 720 in RoF2: an item's or an ability's too;
        // a bard song from a gem is the one case that skips it)
        let bard_song_mode = mob.class == crate::bard::BARD
            && crate::bard::is_bard_song(entry)
            && cast.slot < MAX_GEMS
            && entry.formula.buff_duration != 0xFFFF;
        // Set Recast Timer on item clicks, including augments
        if cast.item_slot >= 0 {
            self.set_item_recast_timer(id, entry.id, cast.item_slot)
                .await;
        }
        // the end of SpellFinished: ApplyHealthTransferDamage, then the caster's buff resent with its hit numbers
        crate::client_packet::heap(|| self.spell_finished_tail(id, entry)).await;
        // CastedSpellFinished: the spell bar is enabled first (not for a bard song, which is not a cast that ends), then the
        // gem's own refresh
        if !bard_song_mode {
            self.send_spell_bar_enable(id, i32::from(entry.id));
        }
        let refresh_gem = casted
            && cast.slot < 720
            && (!bard_song_mode || self.rules.b("Character:EnableBardMelody"));
        if refresh_gem && let Some(c) = self.entity.clients.get_mut(&id) {
            let mut p = cast.slot.to_le_bytes().to_vec();
            p.extend(u32::from(entry.id).to_le_bytes());
            p.extend(3u32.to_le_bytes());
            p.extend(
                entry
                    .formula
                    .recast_time
                    .saturating_sub(recast_ms)
                    .to_le_bytes(),
            );
            c.queue(eq_rof2::ops::OP_MemorizeSpell, p);
        }
        // Mob::GetItemSlotToConsumeCharge
        // DeleteChargeFromSlot: an item click that landed uses a charge (or the item, when it has
        // none left) unless the item has unlimited charges (MaxCharges -1)
        if cast.item_slot >= 0 {
            let slot = cast.item_slot;
            let used = self.entity.clients.get(&id).is_some_and(|c| {
                c.items
                    .inv
                    .get(slot)
                    .is_some_and(|i| click_pays(i, entry.id))
            });
            if used {
                self.delete_item_in_inventory(id, slot, 1, true, true).await;
            }
        }
        // CastedSpellFinished: a casting skill trains, and Channeling with it; an item click only with
        // Character:SkillUpFromItems
        if casted
            && !crate::bard::is_bard_song(entry)
            && casting_specialize_skill(entry.formula.skill).is_some()
            && (cast.item_slot < 0 || self.rules.b("Character:SkillUpFromItems"))
        {
            self.check_increase_skill(id, entry.formula.skill as usize, None, 0);
            // a regained concentration makes the Channeling skill up more likely
            self.check_increase_skill(
                id,
                eq_formulas::mob::skill::CHANNELING,
                None,
                if regain_conc { 5 } else { 0 },
            );
            self.check_specialize_increase(id, entry.formula.skill);
        }
        true
    }

    /// Mob::DoCastingChecksOnCaster for an AA's spell: stun, mez, Divine Aura, fear, silence (and the mute
    /// focus), amnesia, the caster requirement. The caster hears why.
    pub(crate) fn aa_caster_checks_fail(&mut self, id: u16, entry: &Arc<SpellData>) -> bool {
        // Mob::DoCastingChecksOnCaster
        let disc = self.rules.f().is_discipline(entry.id, &entry.formula);
        let muted = !disc && {
            let chance = self.focus_effect(id, crate::spell_mods::FocusKind::Mute, entry);
            chance != 0 && self.roll_percent(i64::from(chance))
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return true;
        };
        if ((c.combat.stun.active() || c.buffs.mezzed || c.buffs.divine_aura)
            && !entry.cast_not_standing)
            || c.buffs.feared
        {
            self.divine_aura_ends_song(id);
            return true;
        }
        // SILENCED_STRING (also the mute focus, SE 357), MELEE_SILENCE
        if (c.buffs.silenced || muted) && !disc {
            c.message_string(13, 207);
            return true;
        }
        if c.buffs.amnesiac && disc {
            c.message_string(13, 5806);
            return true;
        }
        // the caster requirement and the in/out of combat fields (the linked timers are the gems' only)
        self.caster_requirement_stops(id, entry)
    }

    /// `SpellFinished` returns false for a single target beneficial buff that `SpellOnTarget` did not land (spells.cpp:2580-2594): a
    /// refused, stacked, resisted or immune landing. `results` are what `SpellOnTarget` answered for each target the spell was landed
    /// on (a blocked buff answers true there, spells.cpp:4067).
    pub(crate) fn single_buff_refused(&self, entry: &SpellData, results: &[bool]) -> bool {
        if results.len() > 1
            || crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
                != crate::spell_targets::CastAction::Single
            || !entry.is_beneficial()
            || !self.is_buff_spell(entry.id)
        {
            return false;
        }
        // (the target list dropped it: a bot's failed GroupBuffing check, `Bot::DoFinishedSpellSingleTarget` returning false)
        results.first().is_none_or(|landed| !landed)
    }

    /// `DoCastingChecksOnTarget(check_on_casting)` (spells.cpp:767-782): the target id names no mob nor corpse and the spell's
    /// target type is one that needs a target.
    pub(crate) fn cast_target_unresolved(&self, requested: u16, entry: &SpellData) -> bool {
        self.entity.mob_ref(requested).is_none()
            && !self.entity.corpses.contains_key(&requested)
            && !targetless_cast_type(entry)
    }

    /// The instant AA of Client::ActivateAlternateAdvancementAbility (a bard's 0 cast time AA while
    /// casting, or any AA the `aa_instant_cast` hook names): DoCastingChecksOnCaster, then
    /// SpellFinished(.., CastingSlot::AltAbility, mana, .., timer, duration, false, rank) at once:
    /// no begin-cast packet and the current cast goes on. A failure resets nothing; the caster hears what
    /// DoCastingChecksOnCaster says (silenced, amnesia, the caster requirement, the combat state).
    pub(crate) async fn instant_aa_cast(
        &mut self,
        id: u16,
        entry: Arc<SpellData>,
        target: u16,
        rank: i32,
        timer: (u32, u32),
    ) -> bool {
        if self.aa_caster_checks_fail(id, &entry) {
            return false;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let cast = Cast {
            mana: entry.formula.mana.max(0) as u32,
            spell: entry,
            target: Some(target),
            slot: 0xFF,
            origin: c.position,
            attacks: 0,
            timer: Timer::new(0),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: -1,
            item_pays: false,
            aa_rank: rank,
            recast: Some(timer),
            event_target: None,
            no_cast_event: false,
        };
        // (an instant AA of a bard goes to SpellFinished directly: casting_spell_aa_id is not set, no SPELL_NO_HOLD)
        if !self.finish_client_spell_inner(id, &cast, false).await {
            return false;
        }
        self.aa_cast_finished(id, rank, cast.recast).await;
        true
    }

    /// Mob::CastSpell(spell, target, CastingSlot::AltAbility, -1, -1, 0, -1, timer, duration, nullptr,
    /// rank): an AA's spell. No gem, no fizzle; the persistent timer starts when it lands.
    /// No song starts here: CastedSpellFinished's bard song mode is for a gem slot only (`slot < MaxGems`).
    pub(crate) async fn begin_aa_cast(
        &mut self,
        id: u16,
        entry: Arc<SpellData>,
        requested: u16,
        rank: i32,
        timer: (u32, u32),
    ) -> bool {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let recovering = c.casting.recovery.as_mut().is_some_and(|t| !t.check());
        if !c.in_zone()
            || c.zoning
            || c.combat_hp() < 0
            || c.casting.is_casting()
            || recovering
            || ((c.combat.stun.active() || c.buffs.mezzed) && !entry.cast_not_standing)
        {
            return false;
        }
        if self.aa_caster_checks_fail(id, &entry) {
            return false;
        }
        let f = &entry.formula;
        let slot = 0xFF;
        // Mob::CastSpell's DoCastingChecksOnTarget(check_on_casting): no target for a spell that needs one cancels
        // the cast without a word (no cast bar, no message, an AA's timer untouched)
        if self.cast_target_unresolved(requested, &entry) {
            return false;
        }
        // no range, sight or kind here (spells.cpp:196-228): those are SpellFinished's, with the focused range
        let target = self
            .spell_aim_slot(id, requested, &entry, false)
            .unwrap_or(requested);
        // DoCastingChecksOnTarget
        if self.target_restriction_fails(id, target, &entry) {
            return false;
        }
        // CastSpell: the fades and the mana tap block come after the checks, for an AA as for a gem
        if self.cast_start_fades_and_mana_tap_blocks(id, &entry) {
            self.send_cast_interrupt(id, entry.id, slot, TARGET_NO_MANA);
            return false;
        }
        // EVENT_CAST_BEGIN (spells.cpp:248): a client's script that answers non-zero cancels the cast
        if self.cast_begin_cancels(id, target, entry.id) {
            return false;
        }
        // DoCastSpell: the cast time's focus, before the mana
        let Some(mob) = crate::spell_mods::with_focus_reads(
            true,
            crate::spell_mods::cast_time_foci(f.cast_time),
            || self.spell_mob_for(id, &entry),
        ) else {
            return false;
        };
        let mana = f.mana.max(0) as u32;
        let c = &self.entity.clients[&id];
        if i64::from(mana) > c.mana {
            // Mob::DoSpellInterrupt: too little mana
            self.send_cast_interrupt(id, entry.id, slot, INSUFFICIENT_MANA);
            return false;
        }
        let origin = c.position;
        let duration = self
            .rules
            .f()
            .act_spell_casttime(&mob, &self.rules.formula, f, f.cast_time as i32)
            .max(0) as u32;
        let begin = BeginCast_Struct {
            caster_id: id,
            spell_id: entry.id,
            cast_time: f.cast_time,
        };
        self.entity.queue_close_clients(
            id,
            false,
            self.rules.i("Range:BeginCast") as f32,
            OP_BeginCast,
            pod::bytes(&begin),
        );
        let event_target = if requested == 0 && targetless_cast_type(&entry) {
            id
        } else {
            requested
        };
        let cast = Cast {
            spell: entry,
            target: Some(target),
            slot,
            origin,
            attacks: 0,
            mana,
            timer: Timer::new(duration),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: -1,
            item_pays: false,
            aa_rank: rank,
            recast: Some(timer),
            // the id the AA was given, the caster's own for a spell needing no target when it was 0 (spells.cpp:362-374)
            event_target: Some(event_target),
            no_cast_event: false,
        };
        if duration == 0 {
            self.finish_client_spell(id, cast).await;
        } else {
            self.entity.clients.get_mut(&id).unwrap().casting.active = Some(cast);
        }
        true
    }

    /// Spells:UseSpellImpliedTargeting (`Mob::CastSpell`): a client casting a beneficial spell at something that is no
    /// player (or player's pet), or a detrimental one at a player or pet, tries the target's target instead; the
    /// target's target must pass the target checks, else the cast fails (None).
    pub(crate) fn implied_target(
        &mut self,
        caster: u16,
        requested: u16,
        spell: &SpellData,
    ) -> Option<u16> {
        let targets_of = |id: u16| {
            self.entity
                .clients
                .get(&id)
                .map(|c| c.combat.target)
                .or_else(|| self.entity.npcs.get(&id).map(|n| n.combat.target))
        };
        let Some(Some(next)) = targets_of(requested) else {
            return Some(requested);
        };
        // IsOfClientBot, or one's pet or mercenary (`HasOwner`: a swarm pet has no owner id there)
        let player_side = self.is_of_client_bot(requested)
            || self.entity.npcs.get(&requested).is_some_and(|n| {
                n.merc.is_some()
                    || n.pet.as_ref().is_some_and(|p| {
                        p.pet_type != crate::pets::pet_type::SWARM && self.is_of_client_bot(p.owner)
                    })
            });
        let beneficial = spell.is_beneficial();
        if (beneficial && !player_side) || (!beneficial && player_side) {
            // no range, sight or kind: those are the finished cast's
            (!self.target_restriction_fails(caster, next, spell)).then_some(next)
        } else {
            Some(requested)
        }
    }

    /// `CastSpell`'s mana tap check: with the caster's target and a mana tap spell (SE_CurrentMana on a tap target),
    /// the cast is blocked unless `Spells:ManaTapsOnAnyClass`, or (a caster class target) when
    /// `Spells:ManaTapsRequireNPCMana` and the target has none.
    fn mana_tap_blocked(&self, id: u16, spell: &SpellData) -> bool {
        const ST_TAP: i32 = 13;
        let f = &spell.formula;
        if f.target_type != ST_TAP || !f.effect_id.contains(&15) {
            return false;
        }
        let Some(target) = self
            .entity
            .clients
            .get(&id)
            .map(|c| c.combat.target)
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.combat.target))
            .flatten()
            .filter(|t| self.entity.mob_ref(*t).is_some())
        else {
            return false;
        };
        let melee_block = !self.rules.b("Spells:ManaTapsOnAnyClass");
        // Mob::IsPureMeleeClass: warrior, monk, rogue, berserker
        let (class, mana) = match self.entity.clients.get(&target) {
            Some(c) => (c.class_, c.mana),
            None => self
                .entity
                .mob_ref(target)
                .map_or((0, 0), |m| (m.class_, m.mana)),
        };
        let caster_block = !matches!(class, 1 | 7 | 9 | 16)
            && self.rules.b("Spells:ManaTapsRequireNPCMana")
            && mana == 0;
        melee_block || caster_block
    }

    /// (`_slot`: InterruptSpell ends with SendSpellBarEnable, which looks the gem up by the spell, not by the casting slot)
    pub(crate) fn send_cast_interrupt(&mut self, id: u16, spell_id: u16, _slot: u32, message: u32) {
        // an interrupted cast ends the song it started (ZeroBardPulseVars)
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.casting.song = None;
        }
        let message = match message {
            INTERRUPTED
                if self
                    .spells
                    .get(spell_id)
                    .is_some_and(|s| crate::bard::is_bard_song(s)) =>
            {
                12686 // SONG_ENDS_ABRUPTLY
            }
            INTERRUPTED => 439, // INTERRUPT_SPELL
            m => m,
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut packet = u32::from(id).to_le_bytes().to_vec();
        packet.extend(message.to_le_bytes());
        c.queue(OP_InterruptCast, packet.clone());
        packet.truncate(4);
        // what the others see: SONG_ENDS_OTHER, SONG_ENDS_ABRUPTLY_OTHER, MISSED_NOTE_OTHER, SPELL_FIZZLE_OTHER,
        // else INTERRUPT_SPELL_OTHER
        let other: u32 = match message {
            12687 => 12688,
            12686 => 12689,
            crate::bard::MISS_NOTE => 1219,
            FIZZLE => 1218,
            _ => 12478,
        };
        packet.extend(other.to_le_bytes());
        packet.extend_from_slice(&c.name);
        packet.push(0);
        self.queue_close_filtered(
            id,
            OP_InterruptCast,
            &packet,
            true,
            self.rules.i("Range:SongMessages") as f32,
            None,
            crate::filtered_msgs::F_PC_SPELLS,
        );
        self.send_spell_bar_enable(id, i32::from(spell_id));
    }

    /// The fizzle of `Mob::CastSpell` (zone/spells.cpp:321-352): the fizzle line to the caster, the "fizzles" line to
    /// those near (`FilteredMessageCloseString`, spell filter), then `StopCasting` frees the spell bar with an
    /// `OP_ManaChange`. Unlike `InterruptSpell` it sends no `OP_InterruptCast`.
    pub(crate) fn send_cast_fizzle(&mut self, id: u16, spell_id: u16, slot: u32, message: u32) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // a fizzle is no InterruptSpell: only a song that fails ends the song (CastSpell, spells.cpp:232)
        if self
            .spells
            .get(spell_id)
            .is_some_and(|s| crate::bard::is_bard_song(s))
        {
            c.casting.song = None;
        }
        c.message_string(289, message); // Chat::SpellFailure
        let name = c.name.clone();
        let other = if message == crate::bard::MISS_NOTE {
            1219
        } else {
            1218
        };
        let range = self.rules.i("Range:SpellMessages") as f32;
        self.filtered_message_close_string(
            id,
            true,
            range,
            289,
            crate::filtered_msgs::F_PC_SPELLS,
            other,
            None,
            &[&name],
        );
        self.send_spell_mana(id, spell_id, slot as i32, false);
    }

    pub(crate) fn interrupt_active_spell(&mut self, id: u16) {
        self.interrupt_active_spell_msg(id, INTERRUPTED);
    }

    /// `Mob::InterruptSpell(spellid)` of a script: the cast stops whatever it is; a valid `spell` names the
    /// spell the message and the spell bar go by ("Your song ends abruptly." for a bard song)
    pub(crate) fn interrupt_spell_as(&mut self, id: u16, spell: u16) {
        let Some(s) = self.spells.get(spell).cloned() else {
            self.interrupt_active_spell(id);
            return;
        };
        let Some(cast) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.casting.active.take())
        else {
            self.interrupt_active_spell(id);
            return;
        };
        self.send_cast_interrupt(id, s.id, cast.slot, INTERRUPTED);
        if cast.aa_rank != 0 {
            self.aa_cast_failed(id, cast.aa_rank);
        }
    }

    /// The "X's casting is interrupted!" line of `Mob::InterruptSpell` for an NPC, to those near
    pub(crate) fn send_npc_interrupt_line(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        // GetCleanName (spells.cpp:1339-1343)
        let mut packet = u32::from(id).to_le_bytes().to_vec();
        packet.extend(12478u32.to_le_bytes());
        packet.extend(crate::chat::clean_mob_name(&n.name));
        packet.push(0);
        self.queue_close_filtered(
            id,
            OP_InterruptCast,
            &packet,
            true,
            self.rules.i("Range:SongMessages") as f32,
            None,
            crate::filtered_msgs::F_NPC_SPELLS,
        );
    }

    /// Mob::InterruptSpell(message, color): the interrupt text of the caller's own client
    pub(crate) fn interrupt_active_spell_msg(&mut self, id: u16, message: u32) {
        // Mob::InterruptSpell of an NPC: AI_Event_SpellCastFinished(false) and the message to those near
        if self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.mob.casting.is_casting())
        {
            self.npc_cast_finished(id, false);
            self.send_npc_interrupt_line(id);
            return;
        }
        if let Some(cast) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.casting.active.take())
        {
            self.send_cast_interrupt(id, cast.spell.id, cast.slot, message);
            if cast.aa_rank != 0 {
                self.aa_cast_failed(id, cast.aa_rank);
            }
        }
    }

    /// Mob::StopCasting: OP_ManaChange with keepcasting 0 ends the client's cast quietly
    pub(crate) fn send_spell_mana(&mut self, id: u16, spell: u16, slot: i32, keep_casting: bool) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // StopCasting: only a gem is named; an AA, an item, a discipline or a potion belt cast says -1
        let slot = if (0..MAX_GEMS as i32).contains(&slot) {
            slot
        } else {
            -1
        };
        let mut packet = (c.mana as u32).to_le_bytes().to_vec();
        packet.extend((c.endurance as u32).to_le_bytes());
        packet.extend(u32::from(spell).to_le_bytes());
        packet.extend([u8::from(keep_casting), 0, 0, 0]);
        packet.extend(slot.to_le_bytes());
        c.queue(OP_ManaChange, packet);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod knight_tests;

#[cfg(test)]
mod cast_check_tests;
