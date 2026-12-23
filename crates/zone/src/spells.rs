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
        let mut m = if let Some(c) = self.entity.clients.get(&id).filter(|c| !c.combat.dead) {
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
    pub(crate) async fn spell_finished_ex(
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
        let class_ok =
            classes == 65535 || c.class_ == 0 || classes & (1 << (u32::from(c.class_) - 1)) != 0;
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
                    self.interrupt_cast(id, entry.id, cast.slot, INTERRUPTED);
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
                self.interrupt_cast(id, entry.id, cast.slot, INTERRUPTED);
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
            self.interrupt_cast(id, entry.id, cast.slot, INTERRUPTED);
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
                self.interrupt_cast(id, entry.id, cast.slot, INTERRUPTED);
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
    fn send_cast_fizzle(&mut self, id: u16, spell_id: u16, slot: u32, message: u32) {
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

    /// `Mob::InterruptSpell()` without a spell id, of a cast that is no song: with a song pulsing it takes the
    /// song's id, ends the song and returns before anything is sent (spells.cpp:1264, :1291)
    fn interrupt_cast(&mut self, id: u16, spell_id: u16, slot: u32, message: u32) {
        let song_cast = self
            .spells
            .get(spell_id)
            .is_some_and(|s| crate::bard::is_bard_song(s));
        let silent = !song_cast
            && self
                .entity
                .clients
                .get_mut(&id)
                .is_some_and(|c| c.casting.song.take().is_some());
        if !silent {
            self.send_cast_interrupt(id, spell_id, slot, message);
        }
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
            self.interrupt_cast(id, cast.spell.id, cast.slot, message);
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
mod tests {
    use super::*;

    /// The roll that decides whether a hit or a step breaks a cast reads Channeling (13), as spells.cpp does;
    /// it read slot 18, which is Divination.
    /// An instant AA (a bard's 0 cast time AA): DoCastingChecksOnCaster stops it when silenced (a spell),
    /// under amnesia (a discipline) or feared, and the caster is told.
    #[tokio::test]
    async fn an_instant_aa_runs_the_caster_checks() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let entry = Arc::new(crate::spell_effects::tests::spell(4400, 0, 0, 0, false));
        let told = |s: &mut Server, id: u32| {
            let c = s.entity.clients.get_mut(&client).unwrap();
            let hit = c.outbox.iter().any(|(_, b)| {
                b.len() >= 8 && (b[0..4] == id.to_le_bytes() || b[4..8] == id.to_le_bytes())
            });
            c.outbox.clear();
            hit
        };
        s.entity.clients.get_mut(&client).unwrap().buffs.silenced = true;
        assert!(
            !s.instant_aa_cast(client, entry.clone(), npc, 1, (0, 0))
                .await
        );
        assert!(told(&mut s, 207), "SILENCED_STRING");
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.buffs.silenced = false;
        c.buffs.feared = true;
        assert!(
            !s.instant_aa_cast(client, entry.clone(), npc, 1, (0, 0))
                .await
        );
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.buffs.feared = false;
        c.buffs.amnesiac = true;
        let mut disc = crate::spell_effects::tests::spell(4401, 0, 0, 0, false);
        disc.extra.ints.is_discipline = 1;
        let disc = Arc::new(disc);
        s.spells.insert_for_test((*disc).clone());
        if s.rules.f().is_discipline(disc.id, &disc.formula) {
            assert!(!s.instant_aa_cast(client, disc, npc, 1, (0, 0)).await);
            assert!(told(&mut s, 5806), "MELEE_SILENCE");
        }
    }

    #[test]
    fn the_interrupt_roll_reads_the_channeling_skill() {
        assert_eq!(eq_formulas::mob::skill::CHANNELING, 13);
        assert_eq!(eq_formulas::mob::skill::DEFENSE, 15);
    }

    /// Mastery of the Past (SE 265): a spell of a lower class level than the bonus never fizzles.
    #[test]
    fn a_casting_level_bonus_lowers_the_fizzle_chance() {
        use crate::random::Scripted;
        let rules = crate::rules::Rules::default();
        let mut mob = Mob {
            class: 6,
            level: 1,
            ..Default::default()
        };
        let mut entry = SpellData::from_row(Default::default(), 1);
        entry.formula.classes = [60; 16];
        entry.difficulty = 255;
        // the chance to fizzle is 95 % (a roll of 50 fizzles) until SE_CastingLevel (112) takes it to 1 %
        let roll = |mob: &Mob| {
            passes_fizzle(
                mob,
                &entry,
                &rules,
                &mut FormulaRandom(&mut Scripted::new(&[50.0])),
                0,
                0,
            )
        };
        assert!(!roll(&mob));
        mob.spellbonuses.more.adjusted_casting_skill = 1000;
        assert!(roll(&mob));
    }

    /// Client::CheckFizzle: Spell Casting Mastery (AA 83) makes the specialization skill count 5 / 15 / 30 %
    /// more. Here a specialization of 100 gives a fizzle chance of 14.9 %, rank 3 (130) 13.25 %: a roll of 14
    /// fizzles without the AA and passes with it. Before, the AA changed nothing.
    #[test]
    fn spell_casting_mastery_raises_the_specialization_in_the_fizzle_check() {
        use crate::random::Scripted;
        let rules = crate::rules::Rules::default();
        let mut mob = Mob {
            class: 1,
            level: 1,
            ..Default::default()
        };
        mob.skill[43] = 100;
        let mut entry = SpellData::from_row(Default::default(), 1);
        entry.formula.classes = [60; 16];
        entry.formula.skill = 4;
        entry.difficulty = -242;
        let roll = |mastery| {
            passes_fizzle(
                &mob,
                &entry,
                &rules,
                &mut FormulaRandom(&mut Scripted::new(&[90.0, 14.0])),
                0,
                mastery,
            )
        };
        assert!(!roll(0));
        assert!(roll(3));
    }

    #[test]
    fn mastery_of_the_past_stops_fizzles() {
        use crate::random::Scripted;
        let rules = crate::rules::Rules::default();
        let mob = Mob {
            class: 6,
            level: 1,
            ..Default::default()
        };
        let mut entry = SpellData::from_row(Default::default(), 1);
        entry.formula.classes = [60; 16];
        entry.difficulty = 255;
        // a roll of 0 fizzles (the chance is at least 1 %); the mastery level 61 beats the spell's level 60
        let roll = |lvl| {
            passes_fizzle(
                &mob,
                &entry,
                &rules,
                &mut FormulaRandom(&mut Scripted::new(&[0.0, 0.0])),
                lvl,
                0,
            )
        };
        assert!(!roll(0));
        assert!(!roll(60));
        assert!(roll(61));
        // a class id that is no player class has no level in the spell: the check runs with 255
        for class in [0u8, 17, 41, 255] {
            let odd = Mob {
                class,
                level: 1,
                ..Default::default()
            };
            assert!(!passes_fizzle(
                &odd,
                &entry,
                &rules,
                &mut FormulaRandom(&mut Scripted::new(&[0.0, 0.0])),
                61,
                0,
            ));
        }
    }

    #[test]
    fn moving_and_taking_hits_reduce_concentration() {
        assert_eq!(interrupt_chance([0.0; 4], [0.0; 4], 200, 0, 0), None);
        // ChannelChance bonuses scale the chance before the distance penalty: (80 - 2) * 150 %
        assert_eq!(
            interrupt_chance([0.0; 4], [0.0; 4], 200, 1, 50),
            Some(78.0 * 1.5)
        );
        assert_eq!(
            interrupt_chance([0.0; 4], [1.0, 0.0, 0.0, 0.0], 200, 2, 0),
            Some(51.0)
        );
        assert_eq!(
            interrupt_chance([0.0; 4], [5.0, 0.0, 0.0, 0.0], 200, 0, 0),
            Some(0.0)
        );
        assert_eq!(
            interrupt_chance([-2.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0], 200, 0, 0),
            Some(80.0)
        );
    }
}

#[cfg(test)]
mod knight_tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    const ABILITY_SLOT: u32 = 20;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn spell(id: u16, damage: i32, target_type: i32, detrimental: bool) -> SpellData {
        let mut n = SpellData::from_row(SpellsNew::default(), id);
        n.formula.effect_id = [254; 12];
        // SE_CurrentHPOnce
        n.formula.effect_id[0] = 79;
        n.formula.formula[0] = 100;
        n.formula.base_value[0] = damage;
        n.formula.target_type = target_type;
        n.formula.detrimental = detrimental;
        n.formula.classes = [1; 16];
        n.range = 100.0;
        n
    }

    fn world(class: u8) -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = class;
        c.level = 45;
        // a GM never fizzles: the casts here are deterministic
        c.pp.gm = 1;
        c.max_hp = 1000;
        c.set_combat_hp(1000);
        let client = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 10_000,
                current_hp: 10_000,
                level: 45,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        s.entity.clients.get_mut(&client).unwrap().combat.target = Some(npc);
        (s, client, npc)
    }

    fn ability_cast(s: &mut Server, spell: u16, target: u16) -> Vec<u8> {
        let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        r.slot = ABILITY_SLOT;
        r.spell_id = u32::from(spell);
        r.inventoryslot = 0xFFFF;
        r.target_id = u32::from(target);
        let _ = s;
        eq_rof2::pod::to_vec(&r)
    }

    /// A Bind Sight cast at the caster's pet takes hold on the caster, and the cast counts as taken: the mana is spent
    /// (`SpellFinished`, spells.cpp:2590; the buff is looked for on the caster, not on the target).
    #[tokio::test]
    async fn a_bind_sight_cast_from_a_gem_takes_the_mana() {
        let (mut s, client, _npc) = world(5);
        let mut pet = Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0, 6.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(
            client,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let pet = s.add_npc(pet);
        let mut sp = spell(704, 1, 5, false);
        sp.formula.effect_id[0] = 73;
        sp.formula.good_effect = 1;
        sp.formula.mana = 20;
        sp.formula.buff_duration = 50;
        sp.formula.buff_duration_formula = 3;
        s.spells.insert_for_test(sp);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.position = [1.0, 6.0, 0.0, 0.0];
            c.pp.mem_spells[0] = 704;
            c.pp.mana = 500;
            c.mana = 500;
            c.max_mana = 500;
            c.buffs.slots.resize_with(25, || None);
        }
        let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        p.slot = 0;
        p.spell_id = 704;
        p.target_id = u32::from(pet);
        p.inventoryslot = 0xFFFF;
        s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
        crate::timer::set_for_test(crate::timer::current_time() + 10_000);
        s.process_client_spells().await;
        let c = &s.entity.clients[&client];
        assert!(
            c.buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 704),
            "the caster holds it"
        );
        assert!(c.mana < 500, "and the cast took its mana: {}", c.mana);
    }

    /// A bard's instant item click never calls `CastSpell` (`DoBardCastingFromItemClick`, spells.cpp:7298-7302: only the item
    /// restriction and `DoCastingChecksOnCaster`), so the cast-start fades (spells.cpp:207-213) do not run: the Sanctuary and
    /// negate-if-combat buffs stay. Any other click, a bard's timed one too, goes through `CastSpell` and fades them.
    #[tokio::test]
    async fn a_bards_instant_item_click_keeps_the_sanctuary_and_negate_if_combat_buffs() {
        for (bard_path, cast_time, kept) in
            [(true, 0, true), (false, 0, false), (true, 3000, false)]
        {
            let (mut s, client, npc) = world(8);
            let sp = Arc::new(spell(703, -50, 5, true));
            s.spells.insert_for_test((*sp).clone());
            {
                let c = s.entity.clients.get_mut(&client).unwrap();
                c.buffs.slots.resize_with(25, || None);
                for (slot, id) in [(0, 700), (1, 701)] {
                    c.buffs.slots[slot] = Some(crate::buffs::Buff {
                        row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                            spell_id: id,
                            caster_level: 10,
                            ticsremaining: 50,
                            ..Default::default()
                        },
                        caster: 0,
                    });
                }
                c.buffs.stats.negate_if_combat = true;
                c.buffs.stats.more.sanctuary = true;
            }
            for (id, effect) in [(700, 94), (701, 312)] {
                let mut b = spell(id, 0, 6, false);
                b.formula.effect_id[0] = effect;
                b.formula.buff_duration = 50;
                b.formula.buff_duration_formula = 3;
                s.spells.insert_for_test(b);
            }
            s.cast_item_slot(client, npc, &sp, -1, cast_time, bard_path)
                .await;
            let held = |slot: usize| s.entity.clients[&client].buffs.slots[slot].is_some();
            assert_eq!(
                (held(0), held(1)),
                (kept, kept),
                "bard {bard_path}, cast time {cast_time}: negate-if-combat and Sanctuary"
            );
        }
    }

    /// A bard's instant item click asks the item first and `DoCastingChecksOnCaster` after it (spells.cpp:7302): with both failing the
    /// item's message is the one said. Any other click runs the caster's checks first and says nothing of the item.
    #[tokio::test]
    async fn a_bards_instant_click_asks_the_item_before_the_caster_requirement() {
        for (bard_path, item_said) in [(true, true), (false, false)] {
            let (mut s, client, npc) = world(8);
            let mut sp = spell(703, -50, 5, true);
            // the caster requirement fails: the spell asks for combat and the caster is at peace
            sp.extra.ints.in_combat = 1;
            s.spells.insert_for_test(sp.clone());
            // an item of warriors only, in the hands of a bard
            let item = crate::item_instance::test_item(4100, |d| {
                d.Classes = 1;
                d.Races = 0xffff;
                d.Slots = 0x7f_ffff;
                d.Click.Type = 5;
            });
            let inst = crate::item_instance::ItemInstance::new(
                item,
                1,
                &mut crate::item_instance::Serials::default(),
            );
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.gm = 0;
            c.items.inv.put_item(23, inst);
            c.outbox.clear();
            s.cast_item_slot(client, npc, &Arc::new(sp), 23, 0, bard_path)
                .await;
            let said = s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(20).any(|w| w == b"cannot use this item"));
            assert_eq!(said, item_said, "bard path {bard_path}");
        }
    }

    /// The item's own restriction is asked after the fades (spells.cpp:207-246): a click an item refuses has ended the buff already.
    #[tokio::test]
    async fn an_item_click_the_item_refuses_has_ended_the_negate_if_combat_buff() {
        let (mut s, client, _npc) = world(5);
        let mut sp = spell(703, 50, 6, false);
        sp.formula.target_type = 6;
        s.spells.insert_for_test(sp.clone());
        let mut sanct = spell(702, 0, 6, false);
        sanct.formula.effect_id[0] = 94;
        sanct.formula.buff_duration = 50;
        sanct.formula.buff_duration_formula = 3;
        s.spells.insert_for_test(sanct);
        // a click item of warriors only, in the hands of a shadow knight
        let item = crate::item_instance::test_item(4100, |d| {
            d.Classes = 1;
            d.Races = 0xffff;
            d.Slots = 0x7f_ffff;
            d.Click.Type = 5;
        });
        let inst = crate::item_instance::ItemInstance::new(
            item,
            1,
            &mut crate::item_instance::Serials::default(),
        );
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.items.inv.put_item(23, inst);
            c.buffs.slots.resize_with(25, || None);
            c.buffs.slots[0] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 702,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
            c.buffs.stats.negate_if_combat = true;
        }
        s.cast_spell_from_item_slot(client, 0, &Arc::new(sp), 23, 1000)
            .await;
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_none(),
            "the buff ended before the item said no"
        );
        assert!(
            s.entity.clients[&client].casting.active.is_none(),
            "and the click did not start"
        );
    }

    /// `CastSpell` runs the caster, zone and target checks first and only then fades the negate-if-combat buffs (spells.cpp:196-211):
    /// a spell refused by its requirement keeps them.
    #[tokio::test]
    async fn a_refused_cast_keeps_the_negate_if_combat_buff() {
        for (refused, kept) in [(true, true), (false, false)] {
            let (mut s, client, _npc) = world(5);
            let mut heal = spell(701, 50, 6, false);
            heal.extra.ints.in_combat = i32::from(refused);
            s.spells.insert_for_test(heal);
            let mut negate = spell(700, 0, 6, false);
            negate.formula.effect_id[0] = 94;
            negate.formula.buff_duration = 50;
            negate.formula.buff_duration_formula = 3;
            s.spells.insert_for_test(negate);
            {
                let c = s.entity.clients.get_mut(&client).unwrap();
                c.pp.mem_spells[0] = 701;
                c.pp.mana = 500;
                c.mana = 500;
                c.buffs.slots.resize_with(25, || None);
                c.buffs.slots[0] = Some(crate::buffs::Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: 700,
                        caster_level: 10,
                        ticsremaining: 50,
                        ..Default::default()
                    },
                    caster: 0,
                });
                c.buffs.stats.negate_if_combat = true;
            }
            let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            p.slot = 0;
            p.spell_id = 701;
            p.target_id = u32::from(client);
            p.inventoryslot = 0xFFFF;
            s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
            let has = s.entity.clients[&client].buffs.slots[0].is_some();
            assert_eq!(has, kept, "refused {refused}");
        }
    }

    /// A Shadow Knight casts the Harm Touch the level asks for through the Ability slot, once per 4300 s; a
    /// Paladin cannot.
    #[tokio::test]
    async fn harm_touch_goes_through_the_ability_slot_and_its_timer() {
        // level 45: the better one, whichever of the two the client names
        let (mut s, client, npc) = world(5);
        s.spells.insert_for_test(spell(88, -100, 5, true));
        s.spells.insert_for_test(spell(2821, -300, 5, true));
        let p = ability_cast(&mut s, 88, npc);
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 300);
        // the timer: "Ability recovery time not yet met."
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 300);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("recovery time"))
        );
        // below level 40: the first one
        let (mut s, client, npc) = world(5);
        s.spells.insert_for_test(spell(88, -100, 5, true));
        s.spells.insert_for_test(spell(2821, -300, 5, true));
        s.entity.clients.get_mut(&client).unwrap().level = 30;
        let p = ability_cast(&mut s, 2821, npc);
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        // after 4300 s it works again
        let now = crate::unix_now() as u32;
        let c = s.entity.clients.get_mut(&client).unwrap();
        // the cast read the clock first: a second may have passed since
        assert!((4299..=4300).contains(&c.ptimers.remaining(crate::ptimer::HARM_TOUCH, now)));
        // the next zone shows the ability with the time that is left
        c.pp.class_ = 5;
        c.restore_spell_recasts(now + 300);
        assert!((3_999_000..=4_000_000).contains(&{ c.pp.abilitySlotRefresh }));
        c.ptimers.start(crate::ptimer::HARM_TOUCH, 4300, now - 4301);
        // past the 10 ms rapid recast delay of the first cast
        crate::timer::set_for_test(11_000);
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 200);
        // not the class's ability
        let (mut s, client, npc) = world(3);
        s.spells.insert_for_test(spell(88, -100, 5, true));
        let p = ability_cast(&mut s, 88, npc);
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    }

    fn gem_cast(gem: u32, spell: u16, target: u16) -> Vec<u8> {
        let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        r.slot = gem;
        r.spell_id = u32::from(spell);
        r.inventoryslot = 0xFFFF;
        r.target_id = u32::from(target);
        eq_rof2::pod::to_vec(&r)
    }

    /// StopCastSpell (spells.cpp:196-199) answers a silenced caster (550-553) and an invisibility spell outside the
    /// group with the spell bar, not OP_InterruptCast; CastSpell has no level refusal (memorizing has it).
    #[tokio::test]
    async fn refusals_before_a_cast_send_no_interrupt() {
        let sent =
            |s: &Server, id: u16, op| s.entity.clients[&id].outbox.iter().any(|(o, _)| *o == op);
        for invis in [false, true] {
            let (mut s, client, npc) = world(2);
            let mut sp = spell(712, -10, 5, !invis);
            if invis {
                s.rules.set("Spells:InvisRequiresGroup", "true");
                sp.formula.effect_id[0] = 12;
            }
            s.spells.insert_for_test(sp);
            let other =
                s.entity
                    .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.mem_spells[0] = 712;
            c.buffs.silenced = !invis;
            c.outbox.clear();
            let target = if invis { other } else { npc };
            s.handle_cast_spell(client, &gem_cast(0, 712, target)).await;
            assert!(
                !sent(&s, client, eq_rof2::ops::OP_InterruptCast),
                "invis={invis}"
            );
            assert!(
                sent(&s, client, eq_rof2::ops::OP_ManaChange),
                "invis={invis}"
            );
        }

        let (mut s, client, npc) = world(2);
        let mut high = spell(712, -10, 5, true);
        high.formula.classes = [60; 16];
        s.spells.insert_for_test(high);
        s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 712;
        s.handle_cast_spell(client, &gem_cast(0, 712, npc)).await;
        assert!(!sent(&s, client, eq_rof2::ops::OP_InterruptCast));
        assert!(
            sent(&s, client, eq_rof2::ops::OP_BeginCast),
            "the cast begins"
        );
    }

    /// Client::CheckManaEndUpdate (zone/client.cpp:2433): the OP_ManaChange carries `casting_spell_id`, which is still
    /// set while the cast that costs the mana finishes.
    #[tokio::test]
    async fn the_mana_report_names_the_spell_being_finished() {
        let (mut s, client, _npc) = world(5);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.outbox.clear();
        c.casting.finishing_spell = 702;
        c.mana -= 3;
        c.check_mana_end_update();
        let (_, mc) = c
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
            .expect("a mana change");
        assert_eq!(mc[8..12], 702u32.to_le_bytes());
        c.casting.finishing_spell = 0;
        c.outbox.clear();
        c.mana -= 1;
        c.check_mana_end_update();
        let (_, mc) = c
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
            .unwrap();
        assert_eq!(mc[8..12], 0u32.to_le_bytes());
    }

    /// CalcBuffDuration (zone/spells.cpp:2968) goes by the caster's level, not by 1: formula 11 (30 * (level + 3), capped
    /// by the spell's duration) of a level 30 caster is the cap.
    #[tokio::test]
    async fn a_buff_lasts_by_the_level_of_its_caster() {
        let (mut s, client, _npc) = world(5);
        s.entity.clients.get_mut(&client).unwrap().level = 30;
        let m = s.spell_mob(client).unwrap();
        assert_eq!(m.caster_level, 30);
        let mut sp = spell(703, -100, 5, false);
        sp.formula.buff_duration_formula = 11;
        sp.formula.buff_duration = 270;
        let d = s
            .rules
            .f()
            .calc_buff_duration(&s.rules.formula, 703, &sp.formula, &m, &m, 0);
        assert_eq!(d, 270);
    }

    /// Mob::CastSpell's fizzle (zone/spells.cpp:321-352): the fizzle line and an OP_ManaChange for the caster, the
    /// "fizzles" line for those near, and no OP_InterruptCast.
    #[tokio::test]
    async fn a_fizzle_says_so_and_frees_the_spell_bar_without_an_interrupt() {
        let (mut s, client, _npc) = world(5);
        let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let other = s.entity.add_client(c);
        s.send_cast_fizzle(client, 702, 0, FIZZLE);
        let ops_of = |s: &Server, id: u16| -> Vec<(eq_rof2::EmuOp, Vec<u8>)> {
            s.entity.clients[&id].outbox.clone()
        };
        let mine = ops_of(&s, client);
        assert!(
            mine.iter().any(
                |(o, b)| *o == eq_rof2::ops::OP_SimpleMessage && b[..4] == 173u32.to_le_bytes()
            )
        );
        assert!(mine.iter().any(|(o, _)| *o == eq_rof2::ops::OP_ManaChange));
        assert!(
            !mine
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast)
        );
        assert!(
            !ops_of(&s, other)
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast)
        );
    }

    /// CastedSpellFinished (spells.cpp:1478): a bard's pulsing song starts when its cast finishes, not when it begins.
    #[tokio::test]
    async fn a_pulsing_song_starts_at_the_finish_of_its_cast() {
        let (mut s, client, npc) = world(8);
        let mut song = spell(704, -100, 5, true);
        song.formula.cast_time = 3000;
        s.spells.insert_for_test(song);
        s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 704;
        s.handle_cast_spell(client, &gem_cast(0, 704, npc)).await;
        let c = &s.entity.clients[&client];
        assert!(c.casting.active.is_some(), "the cast runs");
        assert!(c.casting.song.is_none(), "no pulses yet");
        let cast = s
            .entity
            .clients
            .get_mut(&client)
            .unwrap()
            .casting
            .active
            .take()
            .unwrap();
        s.finish_client_spell(client, cast).await;
        assert!(s.entity.clients[&client].casting.song.is_some());
    }

    /// Client::ActivateAlternateAdvancementAbility -> CastSpell (aa.cpp:1348): a spell AA with a cast time runs
    /// DoCastingChecksOnCaster, so a silenced caster cannot start it.
    #[tokio::test]
    async fn a_silenced_caster_cannot_start_a_spell_aa() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(705, -100, 5, true);
        sp.formula.cast_time = 3000;
        let entry = Arc::new(sp);
        s.spells.insert_for_test((*entry).clone());
        s.entity.clients.get_mut(&client).unwrap().buffs.silenced = true;
        assert!(!s.begin_aa_cast(client, entry.clone(), npc, 1, (0, 0)).await);
        assert!(s.entity.clients[&client].casting.active.is_none());
        s.entity.clients.get_mut(&client).unwrap().buffs.silenced = false;
        assert!(s.begin_aa_cast(client, entry, npc, 1, (0, 0)).await);
    }

    /// DetermineSpellTargets: a pet spell with no pet says NO_PET (255); a corpse spell aimed at a living mob says
    /// ONLY_ON_CORPSES (221) and at nothing SPELL_NEED_TAR (214) (spells.cpp:2048, 2076).
    #[tokio::test]
    async fn a_pet_or_corpse_spell_without_its_target_says_why() {
        let (s, client, npc) = world(5);
        let mob = s.spell_mob(client).unwrap();
        let pet = spell(706, -100, 14, false);
        assert_eq!(s.cast_center_why(client, 0, &pet, &mob, false), Err(255));
        let corpse = spell(707, -100, 15, false);
        assert_eq!(
            s.cast_center_why(client, npc, &corpse, &mob, false),
            Err(221)
        );
        assert_eq!(s.cast_center_why(client, 0, &corpse, &mob, false), Err(214));
    }

    /// SpellFinished (spells.cpp:2508): a group buff aimed with /tgb at a player past its AE range is refused.
    #[tokio::test]
    async fn a_group_buff_with_tgb_on_a_distant_player_is_out_of_range() {
        let (mut s, client, _npc) = world(5);
        s.rules.set("Character:EnableTGB", "true");
        s.entity.clients.get_mut(&client).unwrap().tgb = true;
        let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [500.0, 0.0, 0.0, 0.0];
        let far = s.entity.add_client(c);
        let mut buff = spell(708, 4, 41, false);
        buff.formula.good_effect = 1;
        buff.formula.buff_duration = 100;
        buff.formula.buff_duration_formula = 3;
        buff.aoe_range = 40.0;
        buff.formula.classes[7] = 255;
        let mob = s.spell_mob(client).unwrap();
        assert_eq!(
            s.cast_center_why(client, far, &buff, &mob, false),
            Err(TARGET_OUT_OF_RANGE)
        );
    }

    /// An item click whose item left its slot while the cast ran says so and stops: the C++ (spells.cpp:1734 with
    /// GetItemSlotToConsumeCharge, 7399) interrupts but still lands the spell, which would give a clicky for free;
    /// the cast stops here instead (a guard kept beyond the C++).
    #[tokio::test]
    async fn a_click_whose_item_is_gone_does_not_land() {
        let (mut s, client, npc) = world(5);
        let sp = Arc::new(spell(709, -100, 5, true));
        s.spells.insert_for_test((*sp).clone());
        let cast = Cast {
            spell: sp,
            target: Some(npc),
            slot: 22,
            origin: s.entity.clients[&client].position,
            attacks: 0,
            mana: 0,
            timer: Timer::new(0),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: 23,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        };
        assert!(!s.finish_client_spell_inner(client, &cast, true).await);
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("Active casting item not found"))
        );
    }

    /// Another item moved into the slot while the cast ran is not the one that was clicked: the click lands
    /// only when the item there, or an augment of it, has this click effect (no free charge).
    #[tokio::test]
    async fn a_click_lands_only_with_an_item_of_its_effect_in_the_slot() {
        let item = |effect: i32| {
            crate::item_instance::ItemInstance::new(
                crate::item_instance::test_item(4100, |d| d.Click.Effect = effect),
                1,
                &mut crate::item_instance::Serials::default(),
            )
        };
        for (own, augment, lands) in [(0, None, false), (709, None, true), (0, Some(709), true)] {
            let (mut s, client, npc) = world(5);
            let sp = Arc::new(spell(709, -100, 5, true));
            s.spells.insert_for_test((*sp).clone());
            let mut there = item(own);
            if let Some(effect) = augment {
                there.contents.insert(0, item(effect));
            }
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.items.inv.put_item(23, there);
            let cast = Cast {
                spell: sp,
                target: Some(npc),
                slot: 22,
                origin: c.position,
                attacks: 0,
                mana: 0,
                timer: Timer::new(0),
                ai_index: 0,
                resist_adjust: 0,
                item_slot: 23,
                item_pays: false,
                aa_rank: 0,
                recast: None,
                event_target: None,
                no_cast_event: false,
            };
            s.finish_client_spell_inner(client, &cast, true).await;
            assert_eq!(
                s.entity.npcs[&npc].current_hp < 10_000,
                lands,
                "item {own}, augment {augment:?}"
            );
        }
    }

    /// A click that would pay a charge when it began lands only with an item that pays one: not a copy with no
    /// charge left or an augment of the same effect swapped in; another stack or copy with charges does.
    #[tokio::test]
    async fn a_click_that_began_with_a_charge_pays_one() {
        let item = |effect: i32, charges: i16| {
            crate::item_instance::ItemInstance::new(
                crate::item_instance::test_item(4100, |d| {
                    (d.Click.Effect, d.MaxCharges) = (effect, 5);
                    (d.Classes, d.Races, d.Slots) = (0xffff, 0xffff, 0xff_ffff);
                }),
                charges,
                &mut crate::item_instance::Serials::default(),
            )
        };
        for (own, augment, charges, left) in [
            (709, false, 0, None),
            (0, true, 1, None),
            (709, false, 3, Some(2)),
        ] {
            let (mut s, client, npc) = world(5);
            let sp = Arc::new(spell(709, -100, 5, true));
            s.spells.insert_for_test((*sp).clone());
            let inv = &mut s.entity.clients.get_mut(&client).unwrap().items.inv;
            inv.put_item(23, item(709, 5));
            s.cast_spell_from_item_slot(client, npc, &sp, 23, 1000)
                .await;
            let c = s.entity.clients.get_mut(&client).unwrap();
            let cast = c.casting.active.take().expect("casting");
            let mut there = item(own, charges);
            if augment {
                there.contents.insert(0, item(709, 1));
            }
            c.items.inv.put_item(23, there);
            s.finish_client_spell_inner(client, &cast, true).await;
            assert_eq!(
                s.entity.npcs[&npc].current_hp < 10_000,
                left.is_some(),
                "item {own}, augment {augment}, charges {charges}"
            );
            if let Some(left) = left {
                let inv = &s.entity.clients[&client].items.inv;
                assert_eq!(inv.get(23).unwrap().charges, left);
            }
        }
    }

    /// SpellFinished starts a spell reuse timer only for a recast_time over 1000 ms (spells.cpp:2812).
    #[tokio::test]
    async fn a_spell_with_a_short_recast_starts_no_reuse_timer() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(710, -100, 5, true);
        sp.formula.recast_time = 500;
        s.spells.insert_for_test(sp);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 710;
        c.max_mana = 100;
        c.mana = 100;
        s.handle_cast_spell(client, &gem_cast(0, 710, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100, "it landed");
        assert!(!s.entity.clients[&client].casting.recast.contains_key(&710));
    }

    /// CastedSpellFinished: Client::MemorizeSpell takes any slot inside the spellbook (spells.cpp:1824, client.cpp:3346),
    /// so an item click refreshes its slot too.
    #[tokio::test]
    async fn an_item_click_sends_the_memorize_refresh_of_its_slot() {
        let (mut s, client, _npc) = world(5);
        let sp = spell(711, 5, 6, false);
        s.spells.insert_for_test(sp.clone());
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.cast_spell_from_item_slot(client, client, &Arc::new(sp), -1, 0)
            .await;
        let memorized = s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(op, b)| *op == eq_rof2::ops::OP_MemorizeSpell && b[0..4] == 22u32.to_le_bytes());
        assert!(memorized);
    }

    /// Client::CheckFizzle: a GM's gem cast says why it cannot fizzle. InterruptSpell: the players near a bard who
    /// misses a note read MISSED_NOTE_OTHER (1219), not the plain interrupt line.
    #[tokio::test]
    async fn a_gm_hears_why_it_cannot_fizzle_and_a_missed_note_reads_as_one() {
        let (mut s, client, npc) = world(5);
        s.spells.insert_for_test(spell(702, -100, 5, true));
        s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 702;
        s.handle_cast_spell(client, &gem_cast(0, 702, npc)).await;
        assert!(s.entity.clients[&client].outbox.iter().any(|(_, b)| {
            String::from_utf8_lossy(b).contains("GM flag prevents you from fizzling")
        }));
        let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let other = s.entity.add_client(c);
        s.send_cast_interrupt(client, 702, 0, crate::bard::MISS_NOTE);
        let seen: Vec<u32> = s.entity.clients[&other]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast)
            .map(|(_, b)| u32::from_le_bytes(b[4..8].try_into().unwrap()))
            .collect();
        assert_eq!(seen, [1219]);
    }

    /// DoCastSpell: a cast without the mana for it is INSUFFICIENT_MANA (199) and does not land.
    #[tokio::test]
    async fn too_little_mana_says_so() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(703, -100, 5, true);
        sp.formula.mana = 50;
        s.spells.insert_for_test(sp);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 703;
        c.mana = 10;
        s.handle_cast_spell(client, &gem_cast(0, 703, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
        assert!(s.entity.clients[&client].outbox.iter().any(|(o, p)| {
            *o == eq_rof2::ops::OP_SimpleMessage
                && u32::from_le_bytes(p[0..4].try_into().unwrap()) == INSUFFICIENT_MANA
        }));
    }

    /// CastedSpellFinished (spells.cpp:1417): the spell's reuse timer is read when the cast finishes, not when it begins:
    /// a gem spell that still recasts is begun, and when its cast time is over says "Spell recast time not yet
    /// met." (SPELL_RECAST) and frees the gem with no mana taken. Before, the cast was refused at once.
    #[tokio::test]
    async fn a_spell_that_still_recasts_says_so_when_its_cast_finishes() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(710, -100, 5, true);
        sp.formula.recast_time = 60_000;
        sp.formula.mana = 5;
        s.spells.insert_for_test(sp);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 710;
        c.max_mana = 100;
        c.mana = 100;
        s.handle_cast_spell(client, &gem_cast(0, 710, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.casting.recovery = None;
        let mana = c.mana;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 710, npc)).await;
        let c = &s.entity.clients[&client];
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            10_000 - 100,
            "not cast again"
        );
        assert_eq!(c.mana, mana, "no mana taken");
        let has = |op, first: Option<u32>| {
            c.outbox
                .iter()
                .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
        };
        assert!(
            has(eq_rof2::ops::OP_SimpleMessage, Some(236)),
            "SPELL_RECAST"
        );
        assert!(has(eq_rof2::ops::OP_ManaChange, None), "the gem is free");
    }

    /// Handle_OP_CastSpell / CastSpell (client_packet.cpp:4396, spells.cpp:741): a gem that does not hold the spell is
    /// answered with nothing, and a cast with no target at all frees the spell bar and says nothing (the client itself
    /// stops a cast it has no target for): no interrupt and no message. Before, both sent OP_InterruptCast.
    #[tokio::test]
    async fn a_cast_that_cannot_begin_is_answered_with_the_spell_bar_only() {
        let (mut s, client, npc) = world(5);
        s.spells.insert_for_test(spell(712, -10, 5, true));
        s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[0] = 712;
        let quiet = |s: &Server| {
            s.entity.clients[&client]
                .outbox
                .iter()
                .all(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
        };
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.handle_cast_spell(client, &gem_cast(3, 712, npc)).await;
        assert!(
            s.entity.clients[&client].outbox.is_empty(),
            "a gem of another spell"
        );
        s.handle_cast_spell(client, &gem_cast(0, 712, 0)).await;
        let out = &s.entity.clients[&client].outbox;
        assert!(
            !out.is_empty() && quiet(&s),
            "no target: only the spell bar"
        );
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    }

    /// SpellFinished hands a single target to SpellOnTarget as it is (spells.cpp:2574): a heal a player casts at a
    /// hostile NPC plays its cast action, says SPELL_NO_HOLD (263) and takes the mana. Before, the cast ended when the
    /// target list came out empty, with only the spell bar enabled.
    #[tokio::test]
    async fn a_heal_cast_at_an_enemy_does_not_take_hold_and_costs_mana() {
        let (mut s, client, npc) = world(5);
        let mut heal = spell(716, 50, 5, false);
        heal.formula.good_effect = 1;
        heal.formula.buff_duration = 0;
        heal.formula.buff_duration_formula = 0;
        heal.formula.mana = 5;
        s.spells.insert_for_test(heal);
        s.entity.npcs.get_mut(&npc).unwrap().allow_beneficial = false;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.gm = 0;
        c.pp.mem_spells[0] = 716;
        c.max_mana = 100;
        c.mana = 100;
        c.outbox.clear();
        // the fizzle roll of a player who is no GM passes only above the chance: a roll of 100 always does
        s.zone.as_mut().unwrap().spawns.random =
            Box::new(crate::random::Scripted::new(&[100.0; 64]));
        s.handle_cast_spell(client, &gem_cast(0, 716, npc)).await;
        let c = &s.entity.clients[&client];
        let has = |op, first: Option<u32>| {
            c.outbox
                .iter()
                .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
        };
        assert!(has(eq_rof2::ops::OP_Action, None), "the cast action");
        assert!(
            has(eq_rof2::ops::OP_SimpleMessage, Some(263)),
            "SPELL_NO_HOLD"
        );
        assert_eq!(c.mana, 95, "the mana is taken");
    }

    /// SpellOnTarget (spells.cpp:3915-3924): a damage spell a player casts at its own pet is an attack `IsAttackAllowed` refuses
    /// ("can't damage own pet"): it says SPELL_NO_HOLD, sends no cast action, lands nothing and still takes the mana. Before,
    /// the cast ended in silence.
    #[tokio::test]
    async fn a_detrimental_spell_on_the_casters_own_pet_does_not_take_hold() {
        let (mut s, client, npc) = world(5);
        let mut dot = spell(717, -100, 5, true);
        dot.formula.mana = 5;
        s.spells.insert_for_test(dot);
        s.entity.npcs.get_mut(&npc).unwrap().pet =
            Some(crate::pets::PetState::new(client, Vec::new(), 0, 0, 0));
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.gm = 0;
        c.pp.mem_spells[0] = 717;
        c.max_mana = 100;
        c.mana = 100;
        c.outbox.clear();
        // the fizzle roll of a player who is no GM passes only above the chance: a roll of 100 always does
        s.zone.as_mut().unwrap().spawns.random =
            Box::new(crate::random::Scripted::new(&[100.0; 64]));
        s.handle_cast_spell(client, &gem_cast(0, 717, npc)).await;
        let c = &s.entity.clients[&client];
        let has = |op, first: Option<u32>| {
            c.outbox
                .iter()
                .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
        };
        assert!(
            has(eq_rof2::ops::OP_SimpleMessage, Some(263)),
            "SPELL_NO_HOLD"
        );
        assert!(!has(eq_rof2::ops::OP_Action, None), "no cast action");
        assert_eq!(c.mana, 95, "the mana is taken");
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
    }

    /// SpellOnTarget (spells.cpp:3915-3924) asks all of `IsAttackAllowed`: a player's nuke on their own bot (aggro.cpp:766,
    /// `Bot::IsBotAttackAllowed`) or on a mount (:759) says SPELL_NO_HOLD, sends no cast action, lands nothing and still takes
    /// the mana. Before, only the PVP matrix, the damage immunities and the own pet were asked: the nuke hit the bot.
    #[tokio::test]
    async fn a_detrimental_spell_on_an_own_bot_or_a_mount_does_not_take_hold() {
        for mount in [false, true] {
            let (mut s, client, npc) = world(5);
            let mut nuke = spell(717, -100, 0, true);
            nuke.formula.mana = 5;
            s.spells.insert_for_test(nuke);
            let victim = if mount {
                s.entity.npcs.get_mut(&npc).unwrap().is_horse = true;
                npc
            } else {
                let row = eq_db_repos::tables::bot_data::BotData {
                    name: "Ownbot".into(),
                    race: 1,
                    class_: 1,
                    level: 20,
                    hp: 500,
                    ..Default::default()
                };
                let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
                let n = s.entity.npcs.get_mut(&bot).unwrap();
                n.bot.as_mut().unwrap().owner = Some(client);
                n.position = [1.0, 1.0, 0.0, 0.0];
                bot
            };
            let hp = s.entity.npcs[&victim].current_hp;
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.gm = 0;
            c.pp.mem_spells[0] = 717;
            c.max_mana = 100;
            c.mana = 100;
            c.outbox.clear();
            s.zone.as_mut().unwrap().spawns.random =
                Box::new(crate::random::Scripted::new(&[100.0; 64]));
            s.handle_cast_spell(client, &gem_cast(0, 717, victim)).await;
            let c = &s.entity.clients[&client];
            let has = |op, first: Option<u32>| {
                c.outbox
                    .iter()
                    .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
            };
            assert!(
                has(eq_rof2::ops::OP_SimpleMessage, Some(263)),
                "SPELL_NO_HOLD, mount {mount}"
            );
            assert!(
                !has(eq_rof2::ops::OP_Action, None),
                "no cast action, mount {mount}"
            );
            assert_eq!(c.mana, 95, "the mana is taken, mount {mount}");
            assert_eq!(s.entity.npcs[&victim].current_hp, hp, "mount {mount}");
        }
    }

    /// A bot's pet answers through its bot, which is no NPC to `IsAttackAllowed`'s matrix (bot.h:326,
    /// `Bot::IsBotAttackAllowed` bot.cpp:5663): no player, and no bot, may attack it, nor it them, without the PVP flags; an
    /// NPC may. Before, the pet counted as its own owner: a player's nuke and melee hit it, and its spells the player.
    #[test]
    fn a_bots_pet_is_attacked_as_its_bot_is() {
        let (mut s, client, npc) = world(5);
        let row = |name: &str| eq_db_repos::tables::bot_data::BotData {
            name: name.into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let [bot, other] = ["Ownbot", "Otherbot"].map(|name| {
            let id = s.add_bot(crate::bot::spawn::bot_from_data(&row(name), None));
            s.entity
                .npcs
                .get_mut(&id)
                .unwrap()
                .bot
                .as_mut()
                .unwrap()
                .owner = Some(client);
            id
        });
        let pet = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&pet).unwrap().pet =
            Some(crate::pets::PetState::new(bot, Vec::new(), 0, 0, 0));
        assert!(!s.attack_allowed_rules(client, pet), "a player on the pet");
        assert!(!s.attack_allowed_rules(pet, client), "the pet on a player");
        assert!(!s.attack_allowed_rules(other, pet), "a bot on the pet");
        assert!(s.attack_allowed_rules(npc, pet), "an NPC on the pet");
        assert!(s.attack_allowed_rules(pet, npc), "the pet on an NPC");
        s.entity.clients.get_mut(&client).unwrap().pp.pvp = 1;
        assert!(s.attack_allowed_rules(client, pet), "both flagged");
    }

    /// aggro.cpp:730 asks the zone before :739's "you can attack yourself": where no combat is done, a detrimental spell on
    /// oneself does not take hold either, nor does an NPC's on a player (`SpellOnTarget` asks every caster). Before, both
    /// landed.
    #[tokio::test]
    async fn a_detrimental_spell_on_oneself_needs_a_combat_zone() {
        for can_combat in [false, true] {
            let (mut s, client, npc) = world(5);
            s.zone.as_mut().unwrap().can_combat = can_combat;
            s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
            let nuke = spell(719, -100, 0, true);
            s.spells.insert_for_test(nuke.clone());
            let mob = s.spell_mob(client).unwrap();
            assert_eq!(
                s.land_spell(client, client, &mob, &nuke).await,
                can_combat,
                "combat {can_combat}"
            );
            let mob = s.spell_mob(npc).unwrap();
            assert_eq!(
                s.land_spell(npc, client, &mob, &nuke).await,
                can_combat,
                "an NPC, combat {can_combat}"
            );
        }
    }

    /// An implied target that fails the checks is `StopCastSpell` (spells.cpp:186): the spell bar is freed, nothing is
    /// interrupted. Before, the client read that its spell was interrupted.
    #[tokio::test]
    async fn a_refused_implied_target_is_not_an_interrupt() {
        let (mut s, client, _npc) = world(5);
        s.rules.set("Spells:UseSpellImpliedTargeting", "true");
        let mut nuke = spell(720, -100, 0, true);
        nuke.pcnpc_only = 2;
        s.spells.insert_for_test(nuke);
        let mut c = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.combat.target = Some(client);
        let friend = s.entity.add_client(c);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 720;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 720, friend)).await;
        let c = &s.entity.clients[&client];
        assert!(
            !c.outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_InterruptCast),
            "no interrupt"
        );
        assert!(
            c.outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_ManaChange),
            "the spell bar is enabled"
        );
    }

    /// CastSpell (spells.cpp:196-201): a cast the target checks refuse (a charm while the caster has a pet) says why
    /// (ONLY_ONE_PET) and `StopCastSpell(spell_id, true)` frees the spell bar: no OP_InterruptCast and no "Your spell is
    /// interrupted". Before, the interrupt went out too.
    #[tokio::test]
    async fn a_cast_the_target_checks_refuse_is_not_an_interrupt() {
        let (mut s, client, npc) = world(5);
        let mut charm = spell(718, 0, 5, true);
        charm.formula.effect_id[0] = 22;
        charm.formula.mana = 5;
        s.spells.insert_for_test(charm);
        s.entity.npcs.get_mut(&npc).unwrap().pet =
            Some(crate::pets::PetState::new(client, Vec::new(), 0, 0, 0));
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 718;
        c.max_mana = 100;
        c.mana = 100;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 718, npc)).await;
        let c = &s.entity.clients[&client];
        let has = |op, first: Option<u32>| {
            c.outbox
                .iter()
                .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
        };
        assert!(
            has(eq_rof2::ops::OP_SimpleMessage, Some(246)),
            "ONLY_ONE_PET"
        );
        assert!(!has(eq_rof2::ops::OP_InterruptCast, None), "no interrupt");
        assert!(
            has(eq_rof2::ops::OP_ManaChange, None),
            "the spell bar is free"
        );
        assert_eq!(c.mana, 100, "no mana taken");
    }

    /// DetermineSpellTargets (spells.cpp:1936-2002): a body type spell (here an undead one) aimed at a mob of another body
    /// is refused when the cast finishes with CANNOT_AFFECT_NPC (251); a gem of another spell is answered with nothing even
    /// for a silenced caster. Before, the first was refused without a word and the second with the silence line.
    #[tokio::test]
    async fn a_body_type_refusal_is_told_and_a_wrong_gem_stays_silent() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(715, -10, crate::spell_targets::st::UNDEAD, true);
        sp.formula.mana = 5;
        s.spells.insert_for_test(sp);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 715;
        c.max_mana = 100;
        c.mana = 100;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 715, npc)).await;
        let told = |s: &Server, id: u32| {
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(o, b)| *o == eq_rof2::ops::OP_SimpleMessage && b[..4] == id.to_le_bytes())
        };
        assert!(told(&s, 251), "CANNOT_AFFECT_NPC");
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.buffs.silenced = true;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(4, 715, npc)).await;
        assert!(s.entity.clients[&client].outbox.is_empty());
    }

    /// SpellFinished (spells.cpp:2518): the target's range is looked at when the cast finishes, after the cast began and
    /// its time ran: "Your target is out of range" (TARGET_OUT_OF_RANGE) and StopCasting, with no interrupt and no mana
    /// taken. Before, the cast was refused at once with OP_InterruptCast.
    #[tokio::test]
    async fn a_target_out_of_range_is_told_when_the_cast_finishes() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(713, -10, 5, true);
        sp.formula.mana = 5;
        s.spells.insert_for_test(sp);
        s.entity.npcs.get_mut(&npc).unwrap().position = [5000.0, 0.0, 0.0, 0.0];
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 713;
        c.max_mana = 100;
        c.mana = 100;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 713, npc)).await;
        let c = &s.entity.clients[&client];
        let sent = |op, first: Option<u32>| {
            c.outbox
                .iter()
                .any(|(o, b)| *o == op && first.is_none_or(|f| b[..4] == f.to_le_bytes()))
        };
        assert!(sent(eq_rof2::ops::OP_SimpleMessage, Some(100)));
        assert!(!sent(eq_rof2::ops::OP_InterruptCast, None));
        assert!(sent(eq_rof2::ops::OP_ManaChange, None), "StopCasting");
        assert_eq!(c.mana, 100);
    }

    /// `Mob::SpellFinished` takes the mana with `Mob::SetMana` (mob.h:671, not virtual), which reports nothing: the client
    /// gets StopCasting's OP_ManaChange (keepcasting 0, the spell, its gem) first, and the report of `CheckManaEndUpdate`
    /// (keepcasting 1, no spell, slot -1) with the next `mana_timer` tick. Found by the differential `spells` scenario:
    /// the zone reported the new mana at once, with the spell, before StopCasting's packet.
    #[tokio::test]
    async fn the_mana_a_cast_costs_is_reported_by_the_timer_after_stop_casting() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(703, -100, 5, true);
        sp.formula.mana = 50;
        s.spells.insert_for_test(sp);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 703;
        c.mana = 100;
        c.max_mana = 100;
        c.vitals.last_reported_mana = 100;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 703, npc)).await;
        let changes = |s: &Server| -> Vec<Vec<u8>> {
            s.entity.clients[&client]
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
                .map(|(_, b)| b.clone())
                .collect()
        };
        assert_eq!(s.entity.clients[&client].mana, 50);
        let first = changes(&s);
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0][12], 0, "StopCasting's keepcasting");
        assert_eq!(first[0][8..12], 703u32.to_le_bytes());
        // the timer's report
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .check_mana_end_update();
        let second = changes(&s);
        assert_eq!(second.len(), 2);
        assert_eq!(second[1][12], 1);
        assert_eq!(second[1][8..12], 0u32.to_le_bytes());
    }

    /// A spell's reuse time of more than a second is a persistent timer (`pTimerSpellStart + spell`): it
    /// is stored with the character, and the next zone shows the gem with the time that is left and
    /// refuses the cast. (Before: the timer lived in the zone only, so a zone change made the spell ready.)
    /// Spells that share a reuse timer (`EndurTimerIndex`) wait together: the client is told with
    /// OP_LinkedReuse, and the other spell's cast is refused.
    #[tokio::test]
    async fn a_spell_reuse_timer_follows_the_character_and_linked_spells_wait_together() {
        use crate::ptimer::{LINKED_SPELL_REUSE_START, SPELL_START};
        let (mut s, client, npc) = world(5);
        for id in [700, 701] {
            let mut sp = spell(id, -100, 5, true);
            sp.formula.recast_time = 60_000;
            sp.extra.ints.endur_timer_index = 3;
            s.spells.insert_for_test(sp);
        }
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.mem_spells[0] = 700;
            c.pp.mem_spells[1] = 701;
        }
        s.handle_cast_spell(client, &gem_cast(0, 700, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let now = crate::unix_now() as u32;
        let c = s.entity.clients.get_mut(&client).unwrap();
        // 59 when the clock's second ticked between the cast and `now`
        assert!((59..=60).contains(&c.ptimers.remaining(SPELL_START + 700, now)));
        assert!((59..=60).contains(&c.ptimers.remaining(LINKED_SPELL_REUSE_START + 3, now)));
        let start = crate::timer::current_time() / 1000;
        let linked: Vec<_> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_LinkedReuse)
            .map(|(_, b)| b.to_vec())
            .collect();
        assert_eq!(
            linked,
            vec![
                [
                    3u32.to_le_bytes(),
                    (start + 60).to_le_bytes(),
                    start.to_le_bytes()
                ]
                .concat()
            ],
            "timer 3, its end, its start"
        );
        // the gem's refresh: slot 0, the spell, memSpellSpellbar, no reduction
        let bar: Vec<_> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MemorizeSpell)
            .map(|(_, b)| b.to_vec())
            .collect();
        assert_eq!(
            bar,
            vec![
                [
                    0u32.to_le_bytes(),
                    700u32.to_le_bytes(),
                    3u32.to_le_bytes(),
                    0u32.to_le_bytes()
                ]
                .concat()
            ]
        );
        // the spell that shares the timer waits too, and the cast bar is free again (StopCastSpell)
        c.casting.recovery = None;
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(1, 701, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
        );
        // the next zone: the timers came with the character
        let ptimers = s.entity.clients[&client].ptimers.clone();
        let mut next = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        next.pp.mem_spells[0] = 700;
        next.pp.mem_spells[1] = 701;
        next.pp.mem_spells[2] = u32::MAX;
        next.ptimers = ptimers;
        next.restore_spell_recasts(now + 20);
        // a feared caster casts nothing, and its spell bar is freed
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[2] = 702;
        c.buffs.feared = true;
        c.outbox.clear();
        s.spells.insert_for_test(spell(702, -100, 5, true));
        s.handle_cast_spell(client, &gem_cast(2, 702, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
        );
        c.buffs.feared = false;
        // a cast of the spell itself is refused at once, the cast bar freed and nothing said: its linked reuse timer
        // is not ready (DoCastingChecksOnCaster, spells.cpp:574)
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(0, 700, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let out = &s.entity.clients[&client].outbox;
        assert!(out.iter().any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange));
        assert_eq!({ next.pp.spellSlotRefresh }[..3], [40_000, 0, 0]);
        assert_eq!(next.casting.recast[&700].remaining(), 40_000);
        assert!(!next.casting.recast.contains_key(&701));
        // a script's reset of the cast bar clears both and tells the client the linked timer is over
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.outbox.clear();
        s.quest_cooldown_set(client, "ResetAllCastbarCooldowns", [0.0; 4])
            .await;
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert_eq!(c.ptimers.remaining(SPELL_START + 700, now), 0);
        assert!(s.linked_spell_reuse_ready(client, 3));
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_LinkedReuse)
        );
    }

    /// `Mob::StopCasting` (zone/spells.cpp:1364): `casting_slot` of the OP_ManaChange is the gem when the cast came from
    /// one (`casting_spell_slot < MaxGems`) and -1 for everything else (an AA is slot 0xFF, an item 22).
    /// Before, the AA and item casts told the client slot 255 / 22.
    #[tokio::test]
    async fn the_mana_report_of_an_aa_or_item_cast_names_no_gem() {
        let (mut s, client, _npc) = world(5);
        for (slot, wire) in [
            (3, 3i32),
            (11, 11),
            (12, -1),
            (22, -1),
            (0xFF, -1),
            (-1, -1),
        ] {
            s.entity.clients.get_mut(&client).unwrap().outbox.clear();
            s.send_spell_mana(client, 700, slot, false);
            let (_, mc) = s.entity.clients[&client]
                .outbox
                .iter()
                .find(|(o, _)| *o == eq_rof2::ops::OP_ManaChange)
                .expect("a mana change");
            assert_eq!(mc[16..20], wire.to_le_bytes(), "slot {slot}");
        }
    }

    /// `Mob::CastedSpellFinished` (spells.cpp:1419): a gem spell's reuse is the persistent timer's, in whole seconds, and `SpellFinished`
    /// cuts the recast time to whole seconds (spells.cpp:2813: 4500 ms is 4 s). A recast of 4.5 s asked for 4.4 s after the request of
    /// the cast before (3 s of casting and 1.4 s later) lands, where the millisecond timer of the zone said 3.1 s are left.
    /// Before, the millisecond timer answered and every other request of such a spell was refused.
    #[tokio::test]
    async fn a_recast_of_four_and_a_half_seconds_is_over_after_four() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(700, -100, 5, true);
        sp.formula.recast_time = 4500;
        s.spells.insert_for_test(sp);
        s.entity.clients.get_mut(&client).unwrap().pp.mem_spells[2] = 700;
        s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let ty = crate::ptimer::SPELL_START + 700;
        let now = crate::unix_now() as u32;
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert_eq!(c.ptimers.remaining(ty, now), 4, "4500 ms are 4 s");
        // 4 s on the persistent timer's clock: the zone's timer of 4.5 s has 0.4 s to run
        c.ptimers.start(ty, 4, now - 4);
        c.casting.recovery = None;
        s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            10_000 - 200,
            "the second cast lands"
        );
        // a timer that still runs refuses
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.casting.recovery = None;
        s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 200, "refused");
    }

    /// `Mob::CastSpell` refuses a cast while one is going on or the last one is still recovering with
    /// `StopCastSpell`, which sends `SendSpellBarEnable`: OP_ManaChange for the gem the spell is memorised in
    /// (`FindMemmedSpellBySpellID`), keepcasting 0. Before, the refusal was silent, and the client, which
    /// locks the gem when it sends the cast, left it grey for good ("You haven't recovered yet...").
    #[tokio::test]
    async fn a_refused_cast_frees_the_gem_it_came_from() {
        let (mut s, client, npc) = world(5);
        let mut sp = spell(700, -100, 5, true);
        sp.formula.recovery_time = 1500;
        sp.formula.recast_time = 7000;
        s.spells.insert_for_test(sp);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[2] = 700;
        s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(
            c.casting.recovery.is_some(),
            "the cast finished and recovers"
        );

        // the recast timer would answer first: take it away to reach the recovery refusal
        c.casting.recast.clear();
        c.outbox.clear();
        s.handle_cast_spell(client, &gem_cast(2, 700, npc)).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            10_000 - 100,
            "no second landing"
        );
        let freed: Vec<_> = s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
            .map(|(_, b)| (b[8..10].to_vec(), b[12], b[16..20].to_vec()))
            .collect();
        assert_eq!(
            freed,
            vec![(
                700u16.to_le_bytes().to_vec(),
                0,
                2i32.to_le_bytes().to_vec()
            )]
        );
        // it holds for the 10 ms of CastedSpellFinished's delaytimer (spells.cpp:1847), not for the spell's
        // recovery_time of 1500 ms, which upstream never enforces
        crate::timer::set_for_test(10_020);
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(c.casting.recovery.as_mut().unwrap().check());
    }

    fn discipline_cast(spell: u16, target: u16) -> Vec<u8> {
        let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        r.slot = DISCIPLINE_SLOT;
        r.spell_id = u32::from(spell);
        r.inventoryslot = 0xFFFF;
        r.target_id = u32::from(target);
        eq_rof2::pod::to_vec(&r)
    }

    /// `Handle_OP_CastSpell` and `CastSpell` have no endurance check: a gem spell that has an endurance cost is cast like any
    /// other and pays the endurance when it is done ("there are non disc stuff that have end cost", spells.cpp:2770-2776), and one
    /// that has more than the caster has pays what it has (`ClampUpper`). Before, such a cast was interrupted at once.
    #[tokio::test]
    async fn a_gem_spell_with_an_endurance_cost_is_cast_and_pays_it() {
        for (have, left) in [(100, 90), (4, 0)] {
            let (mut s, client, npc) = world(1);
            let mut d = spell(5225, -100, 5, true);
            d.formula.endurance_cost = 10;
            s.spells.insert_for_test(d);
            {
                let c = s.entity.clients.get_mut(&client).unwrap();
                c.position = [1.0, 6.0, 0.0, 0.0];
                c.pp.mem_spells[0] = 5225;
                c.max_end = 200;
                c.endurance = have;
            }
            let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            p.slot = 0;
            p.spell_id = 5225;
            p.target_id = u32::from(npc);
            p.inventoryslot = 0xFFFF;
            s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
            crate::timer::set_for_test(crate::timer::current_time() + 10_000);
            s.process_client_spells().await;
            let c = &s.entity.clients[&client];
            assert!(
                c.outbox
                    .iter()
                    .all(|(op, _)| *op != eq_rof2::ops::OP_InterruptCast),
                "not interrupted"
            );
            assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100, "it landed");
            assert_eq!(c.endurance, left, "endurance {have}");
        }
    }

    /// `Mob::SpellFinished` takes `endurance_cost` as it is (spells.cpp:2772-2776): a negative one gives endurance back, up to
    /// the maximum, in a gem cast and in a scripted one (`CastSpell` from a quest). Before, it was taken as 0.
    #[tokio::test]
    async fn a_negative_endurance_cost_gives_endurance_back() {
        for (have, left) in [(100, 130), (190, 200)] {
            let (mut s, client, npc) = world(1);
            let mut d = spell(5226, -100, 5, true);
            d.formula.endurance_cost = -30;
            s.spells.insert_for_test(d.clone());
            {
                let c = s.entity.clients.get_mut(&client).unwrap();
                c.position = [1.0, 6.0, 0.0, 0.0];
                c.pp.mem_spells[0] = 5226;
                c.max_end = 200;
                c.endurance = have;
            }
            let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            p.slot = 0;
            p.spell_id = 5226;
            p.target_id = u32::from(npc);
            p.inventoryslot = 0xFFFF;
            s.handle_cast_spell(client, &eq_rof2::pod::to_vec(&p)).await;
            crate::timer::set_for_test(crate::timer::current_time() + 10_000);
            s.process_client_spells().await;
            assert_eq!(s.entity.clients[&client].endurance, left, "a gem, {have}");
            s.entity.clients.get_mut(&client).unwrap().endurance = have;
            s.script_spell_costs(client, &Arc::new(d), 0, 0, false)
                .await;
            assert_eq!(
                s.entity.clients[&client].endurance, left,
                "a scripted cast, {have}"
            );
        }
    }

    /// `Client::UseDiscipline`: a discipline the character has learned is cast through the Discipline slot.
    /// It costs its endurance, the client is told the reuse time, and until that time is over a second use
    /// is refused with the time left. One that is not learned is interrupted. (Before: every cast through
    /// this slot was interrupted, and no spell took endurance.)
    #[tokio::test]
    async fn a_learned_discipline_costs_endurance_and_starts_its_reuse_timer() {
        let (mut s, client, npc) = world(1);
        let mut d = spell(4500, -100, 5, true);
        d.formula.endurance_cost = 50;
        d.formula.recast_time = 60_000;
        d.extra.ints.endur_timer_index = 2;
        d.extra.ints.is_discipline = 1;
        s.spells.insert_for_test(d);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.max_end = 200;
            c.endurance = 200;
        }
        let p = discipline_cast(4500, npc);
        // not learned: interrupted, nothing spent
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000);
        assert_eq!(s.entity.clients[&client].endurance, 200);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_InterruptCast)
        );
        // learned
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.disciplines.values[3] = 4500;
            c.outbox.clear();
        }
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let c = &s.entity.clients[&client];
        assert_eq!(c.endurance, 150, "the endurance cost");
        let timer: Vec<_> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_DisciplineTimer)
            .map(|(_, b)| b.to_vec())
            .collect();
        assert_eq!(
            timer,
            vec![[2u32.to_le_bytes(), 60u32.to_le_bytes(), 0u32.to_le_bytes()].concat()],
            "timer 2, 60 seconds: the 12 bytes of Client::SendDisciplineTimer (effects.cpp:1015-1027)"
        );
        let now = crate::unix_now() as u32;
        assert_eq!(c.ptimers.remaining(DISCIPLINE_REUSE_START + 2, now), 60);
        assert!(
            !c.outbox.iter().any(|(op, _)| *op == OP_BeginCast),
            "no cast bar for the others"
        );
        // again while the timer runs: refused with the time left, nothing spent
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        let c = &s.entity.clients[&client];
        assert_eq!(c.endurance, 150);
        assert!(
            c.outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("You can use this discipline in"))
        );
        // too tired
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.ptimers.clear(DISCIPLINE_REUSE_START + 2);
        c.endurance = 49;
        c.outbox.clear();
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("too fatigued"))
        );
    }

    /// Lua `Client:UseDiscipline(spell, target)`: the script's question runs the checks (not learned: false),
    /// and the cast that follows is the Discipline slot's, as the client's own.
    #[tokio::test]
    async fn a_script_uses_a_learned_discipline() {
        let (mut s, client, npc) = world(1);
        let mut d = spell(4501, -100, 5, true);
        d.extra.ints.is_discipline = 1;
        s.spells.insert_for_test(d);
        let q = |spell| eq_quest_lua::MobQuery::UseDiscipline {
            spell,
            target: u32::from(npc),
        };
        assert_eq!(s.quest_mob_query_mut(client, q(4501)), Some(0));
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .pp
            .disciplines
            .values[0] = 4501;
        assert_eq!(s.quest_mob_query_mut(client, q(4501)), Some(1));
        s.quest_use_discipline(client, 4501, u32::from(npc)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000 - 100);
    }

    /// `Client::UseDiscipline`: a bard in the middle of a song uses a discipline without a cast time. It lands
    /// at once, its reuse timer starts and the song goes on. Any other class that is casting uses nothing.
    #[tokio::test]
    async fn a_bard_uses_an_instant_discipline_in_the_middle_of_a_song() {
        for class in [crate::bard::BARD, 1] {
            let (mut s, client, npc) = world(class);
            let mut d = spell(4500, -100, 5, true);
            d.formula.recast_time = 60_000;
            d.extra.ints.endur_timer_index = 2;
            d.extra.ints.is_discipline = 1;
            s.spells.insert_for_test(d);
            let song = std::sync::Arc::new(spell(700, -1, 5, true));
            {
                let c = s.entity.clients.get_mut(&client).unwrap();
                c.pp.disciplines.values[3] = 4500;
                c.casting.active = Some(Cast::npc(song, npc, 3000, 0, 0));
            }
            s.handle_cast_spell(client, &discipline_cast(4500, npc))
                .await;
            let bard = class == crate::bard::BARD;
            assert_eq!(
                s.entity.npcs[&npc].current_hp,
                10_000 - if bard { 100 } else { 0 },
                "class {class}"
            );
            let c = &s.entity.clients[&client];
            assert_eq!(c.casting.active.as_ref().map(|a| a.spell.id), Some(700));
            let now = crate::unix_now() as u32;
            assert_eq!(
                c.ptimers.remaining(DISCIPLINE_REUSE_START + 2, now),
                if bard { 60 } else { 0 }
            );
            assert_eq!(
                c.outbox
                    .iter()
                    .filter(|(op, _)| *op == eq_rof2::ops::OP_DisciplineTimer)
                    .count(),
                usize::from(bard)
            );
        }
    }

    /// The pass over the clients' running casts: a cast that ends kills another player, whose death (it leaves a
    /// corpse, which keeps the entity id) gives it a new id. The pass goes on with the clients that are still
    /// there instead of stopping the zone at the id that is gone.
    #[tokio::test]
    async fn a_cast_that_kills_a_later_client_does_not_stop_the_pass() {
        let (mut s, caster, _npc) = world(5);
        let mut v = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        v.client_state = ClientState::Connected;
        v.conn_state = ConnState::ClientConnectFinished;
        v.name = b"Victim".to_vec();
        v.character_id = 7;
        v.level = 45;
        v.max_hp = 100;
        v.set_combat_hp(100);
        v.position = [1.0, 1.0, 0.0, 0.0];
        v.pp.binds[0].zone_id = 2;
        let victim = s.entity.add_client(v);
        assert!(victim > caster, "the victim comes later in the pass");
        for (me, other) in [(caster, victim), (victim, caster)] {
            let c = s.entity.clients.get_mut(&me).unwrap();
            c.dueling = true;
            c.duel_target = other;
        }
        s.rules.set("Character:LeaveNakedCorpses", "true");
        crate::timer::set_for_test(10_000);
        let nuke = Arc::new(spell(9000, -5_000, 5, true));
        let origin = s.entity.clients[&caster].position;
        s.entity.clients.get_mut(&caster).unwrap().casting.active = Some(Cast {
            spell: nuke,
            target: Some(victim),
            slot: 0,
            origin,
            attacks: 0,
            mana: 0,
            timer: Timer::new(1_000),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: -1,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        });
        crate::timer::set_for_test(12_000);
        s.process_client_spells().await;
        assert!(
            !s.entity.clients.contains_key(&victim) && s.entity.corpses.contains_key(&victim),
            "the corpse has the victim's id"
        );
        let now = s
            .entity
            .clients
            .values()
            .find(|c| c.name == b"Victim")
            .expect("the victim is still a client");
        assert!(now.combat.dead && now.id != victim);
    }

    /// Lay on Hands heals through the same slot with its own timer, which dying clears; the AA heals it all.
    #[tokio::test]
    async fn lay_on_hands_heals_and_death_resets_its_timer() {
        let (mut s, client, _npc) = world(3);
        s.spells.insert_for_test(spell(87, 300, 5, false));
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .set_combat_hp(100);
        let p = ability_cast(&mut s, 87, client);
        s.handle_cast_spell(client, &p).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 400);
        let now = crate::unix_now() as u32;
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(!c.ptimers.expired(crate::ptimer::LAY_HANDS, false, now));
        // the Improved Lay on Hands AA: all the hit points
        c.ptimers.clear(crate::ptimer::LAY_HANDS);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .aa
            .ranks
            .insert(189, (1, 0));
        crate::timer::set_for_test(11_000);
        s.handle_cast_spell(client, &p).await;
        assert!(s.entity.clients[&client].combat_hp() >= 1000, "all of it");
    }

    /// `Character:PetsUseReagents` off: a pet summon needs no reagents; on, a missing one interrupts. A
    /// casting skill trains on a finished cast (and Channeling with it), an item click only with
    /// `Character:SkillUpFromItems`.
    #[tokio::test]
    async fn pet_reagents_and_cast_skill_ups_follow_the_rules() {
        let (mut s, client, _npc) = world(11);
        let mut sp = spell(900, 10, 5, false);
        sp.formula.effect_id[0] = 33;
        sp.components[0] = 5000;
        sp.component_counts[0] = 1;
        sp.no_expend[0] = -1;
        sp.formula.skill = 18;
        let sp = Arc::new(sp);
        let origin = s.entity.clients[&client].position;
        let cast = |item_slot: i16| Cast {
            mana: 0,
            spell: sp.clone(),
            target: Some(client),
            slot: 0,
            origin,
            attacks: 0,
            timer: Timer::new(0),
            ai_index: 0,
            resist_adjust: 0,
            item_slot,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        };
        // the reagent is missing: the rule on interrupts (a GM would finish the cast), off summons anyway
        s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
        let c = cast(-1);
        assert!(!s.finish_client_spell_inner(client, &c, true).await);
        s.rules.set("Character:PetsUseReagents", "false");
        let c = cast(-1);
        assert!(s.finish_client_spell_inner(client, &c, true).await);
    }

    use eq_rof2::structs::emu::ItemData;

    fn reagent_item(id: u32, name: &str, f: impl FnOnce(&mut ItemData)) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        for (to, from) in d.Name.iter_mut().zip(name.bytes()) {
            *to = from as i8;
        }
        d.Slots = 0xff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.ItemClass = 0;
        d.Stackable = 1;
        d.StackSize = 20;
        f(&mut d);
        d
    }

    fn give(s: &mut Server, id: u16, slot: i16, d: &ItemData, charges: i16) {
        let mut inst = crate::item_instance::ItemInstance::create_base(
            Arc::new(*d),
            charges,
            &mut s.items.serials,
        );
        inst.charges = charges;
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn reagent_cast(s: &Server, client: u16, sp: &Arc<SpellData>, item_slot: i16) -> Cast {
        Cast {
            mana: 0,
            spell: sp.clone(),
            target: Some(client),
            slot: if item_slot >= 0 { 22 } else { 0 },
            origin: s.entity.clients[&client].position,
            attacks: 0,
            timer: Timer::new(0),
            ai_index: 0,
            resist_adjust: 0,
            item_slot,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        }
    }

    /// `Mob::CastedSpellFinished` rolls `zone->random.Roll(reg_focus)` (spells.cpp:1583) for every cast that is not an
    /// instant click, whatever the reagent focus is, so the seeded draws of the two stacks stay in step.
    #[tokio::test]
    async fn the_reagent_focus_roll_is_drawn_without_a_focus() {
        let (mut s, client, _npc) = world(11);
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
        let mut sp = spell(912, 10, 6, false);
        sp.formula.classes = [255; 16];
        let sp = Arc::new(sp);
        let c = reagent_cast(&s, client, &sp, -1);
        let _ = s.finish_client_spell_inner(client, &c, true).await;
        assert!(
            log.lock().unwrap().contains(&(0, 99)),
            "{:?}",
            log.lock().unwrap()
        );
    }

    /// `Mob::CastedSpellFinished`, the reagents of a cast: a count that is spread over two stacks is found
    /// and used up one at a time, a component named by `NoexpendReagent` stays. A missing component is
    /// named to the caster ("You are missing some required spell components." 272, "You are missing %1."
    /// 433) and the cast is interrupted; a GM is told and finishes the cast. An instant click item needs
    /// none. (Before: a count over two stacks interrupted the cast, and nothing was said.)
    #[tokio::test]
    async fn reagents_come_from_several_stacks_and_a_missing_one_is_named() {
        use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage};
        let (mut s, client, _npc) = world(11);
        s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
        let chips = reagent_item(5000, "Bone Chips", |_| {});
        let pearl = reagent_item(5001, "Pearl", |_| {});
        let mut src = crate::item_data::DbItems::default();
        src.insert(chips);
        src.insert(pearl);
        s.items.source = Box::new(src);
        let mut sp = spell(910, 10, 6, false);
        sp.formula.classes = [255; 16];
        sp.formula.classes[10] = 1;
        sp.components[..2].copy_from_slice(&[5000, 5001]);
        sp.component_counts[..2].copy_from_slice(&[3, 1]);
        sp.no_expend = [-1, 5001, -1, -1];
        let sp = Arc::new(sp);
        let have = |s: &Server, item: u32, n: u8| {
            s.entity.clients[&client].items.inv.has_item(item, n, 3) >= 0
        };
        give(&mut s, client, 23, &chips, 2);
        give(&mut s, client, 24, &chips, 2);
        // the pearl is missing
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let c = reagent_cast(&s, client, &sp, -1);
        assert!(!s.finish_client_spell_inner(client, &c, true).await);
        let out = &s.entity.clients[&client].outbox;
        assert!(out.iter().any(|(o, b)| *o == OP_SimpleMessage
            && b[..4] == 272u32.to_le_bytes()
            && b[4..8] == 13u32.to_le_bytes()));
        let named: Vec<_> = out
            .iter()
            .filter(|(o, b)| *o == OP_FormattedMessage && b[4..8] == 433u32.to_le_bytes())
            .collect();
        assert_eq!(named.len(), 1);
        assert!(named[0].1.windows(5).any(|w| w == b"Pearl"));
        assert!(have(&s, 5000, 4), "nothing was used");
        // a GM finishes the cast, and nothing is used
        s.entity.clients.get_mut(&client).unwrap().pp.gm = 1;
        let c = reagent_cast(&s, client, &sp, -1);
        assert!(s.finish_client_spell_inner(client, &c, true).await);
        assert!(have(&s, 5000, 4));
        s.entity.clients.get_mut(&client).unwrap().pp.gm = 0;
        // an instant click item asks for nothing
        let wand = reagent_item(5002, "Wand", |d| {
            (d.Stackable, d.Click.Effect) = (0, 910);
        });
        give(&mut s, client, 25, &wand, 0);
        let c = reagent_cast(&s, client, &sp, 25);
        assert!(s.finish_client_spell_inner(client, &c, true).await);
        assert!(have(&s, 5000, 4));
        // with the pearl: three bone chips go (two stacks), the pearl stays
        give(&mut s, client, 26, &pearl, 1);
        let c = reagent_cast(&s, client, &sp, -1);
        assert!(s.finish_client_spell_inner(client, &c, true).await);
        assert!(
            have(&s, 5000, 1) && !have(&s, 5000, 2),
            "one of four is left"
        );
        assert!(have(&s, 5001, 1));
    }

    /// A bard's song from a gem asks for an instrument type, not for the item its row names: a song with
    /// the Wooden Flute (13001) in `NoexpendReagent1` is sung with any item that gives a wind modifier,
    /// and without one the bard reads SONG_NEEDS_WIND (406) and the song stops. (Before: the bard needed
    /// the Wooden Flute itself in a bag.)
    #[tokio::test]
    async fn a_song_needs_its_instrument_type_not_the_item_of_its_row() {
        use eq_rof2::ops::OP_SimpleMessage;
        let (mut s, client, _npc) = world(8);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.gm = 0;
            c.pp.race = 1;
        }
        let mut song = spell(920, 10, 6, false);
        song.formula.buff_duration = 3;
        song.components[0] = 13001;
        song.component_counts[0] = 1;
        song.no_expend[0] = 13001;
        let song = Arc::new(song);
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let c = reagent_cast(&s, client, &song, -1);
        assert!(!s.finish_client_spell_inner(client, &c, true).await);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(o, b)| *o == OP_SimpleMessage
                    && b[..4] == 406u32.to_le_bytes()
                    && b[4..8] == 13u32.to_le_bytes())
        );
        // without one a bard's song ends as a song does (spells.cpp:1299-1300), not as a spell
        let mut bard = (*song).clone();
        bard.formula.classes = [255; 16];
        bard.formula.classes[7] = 1;
        s.spells.insert_for_test(bard.clone());
        let c = reagent_cast(&s, client, &Arc::new(bard), -1);
        // those around hear it (12689) by their filter for other PC spells (spells.cpp:1344): shown, hidden, or
        // only from their group
        let watchers = [1, 0, 2].map(|filter| {
            let mut w = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            w.client_state = ClientState::Connected;
            w.conn_state = ConnState::ClientConnectFinished;
            w.filters[crate::filtered_msgs::F_PC_SPELLS] = filter;
            s.entity.add_client(w)
        });
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        assert!(!s.finish_client_spell_inner(client, &c, true).await);
        let heard = watchers.map(|w| {
            s.entity.clients[&w].outbox.iter().any(|(o, b)| {
                *o == eq_rof2::ops::OP_InterruptCast && b.get(4..8) == Some(&12689u32.to_le_bytes())
            })
        });
        assert_eq!(heard, [true, false, false]);
        assert!(s.entity.clients[&client].outbox.iter().any(|(o, b)| {
            *o == eq_rof2::ops::OP_InterruptCast && b.get(4..8) == Some(&12686u32.to_le_bytes())
        }));
        // a wind instrument that is not the Wooden Flute, in the secondary slot
        let pipes = reagent_item(5003, "Pipes", |d| {
            d.Stackable = 0;
            d.BardType = 23;
            d.BardValue = 18;
        });
        give(&mut s, client, 14, &pipes, 0);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.calc_bonuses(&s.combat_data, &s.rules);
        let c = reagent_cast(&s, client, &song, -1);
        assert!(s.finish_client_spell_inner(client, &c, true).await);
        assert!(
            s.entity.clients[&client].items.inv.get(14).is_some(),
            "the instrument stays"
        );
    }

    /// The casting skills train the right skills (not Defense or Dodge), a regained concentration
    /// says so, and `CheckSpecializeIncrease` maps each school to its specialization skill.
    #[tokio::test]
    async fn regained_concentration_speaks_and_specialization_maps_the_schools() {
        assert_eq!(casting_specialize_skill(24), Some(47));
        assert_eq!(casting_specialize_skill(4), Some(43));
        assert_eq!(
            casting_specialize_skill(15),
            None,
            "Defense is no casting skill"
        );
        let (mut s, client, _npc) = world(11);
        let mut sp = spell(901, 10, 5, false);
        sp.uninterruptible = true;
        sp.formula.skill = 24;
        let sp = Arc::new(sp);
        let origin = s.entity.clients[&client].position;
        let c = Cast {
            mana: 0,
            spell: sp,
            target: Some(client),
            slot: 0,
            origin,
            attacks: 3,
            timer: Timer::new(0),
            ai_index: 0,
            resist_adjust: 0,
            item_slot: -1,
            item_pays: false,
            aa_rank: 0,
            recast: None,
            event_target: None,
            no_cast_event: false,
        };
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        assert!(s.finish_client_spell_inner(client, &c, true).await);
        let said = s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(o, b)| *o == eq_rof2::ops::OP_SimpleMessage && b[..4] == 270u32.to_le_bytes())
            .count();
        assert_eq!(said, 1);
    }

    /// A Harm Touch criticals harder (Spells:HarmTouchCritRatio 200 on top of 100), another nuke does not.
    #[test]
    fn harm_touch_has_its_own_critical_ratio() {
        let (mut s, client, _npc) = world(5);
        s.rules.set("Spells:BaseCritChance", "100");
        let mut ht = spell(88, -100, 5, true);
        ht.formula.classes[7] = 255;
        let mut other = spell(101, -100, 5, true);
        other.formula.classes[7] = 255;
        assert_eq!(s.act_spell_damage(client, &ht, -100, client), -300);
        assert_eq!(s.act_spell_damage(client, &other, -100, client), -100);
    }

    /// The AA constants (aa.h) are rank ids and the client's ranks are kept by ability id: with Mnemonic Retention's
    /// ability id not its first rank id, four ranks still open gem 12. Before, the rank id was read as the ability id
    /// and the character had no ranks.
    #[tokio::test]
    async fn mnemonic_retention_ranks_are_found_through_the_rank_id() {
        use eq_db_repos::tables::aa_ability::AaAbility;
        let (mut s, client, npc) = world(5);
        s.spells.insert_for_test(spell(88, -100, 5, true));
        let ability = AaAbility {
            id: 50,
            first_rank_id: 1071,
            classes: 65535,
            ..Default::default()
        };
        s.zone.as_mut().unwrap().aa = Arc::new(crate::aa::AaData::from_rows(
            vec![ability],
            vec![crate::aa_tests::rank(1071, 1, 1, -1)],
            vec![],
            vec![],
        ));
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .aa
            .ranks
            .insert(50, (4, 0));
        assert_eq!(s.aa_ranks_of(client, 1071), 4);
        s.handle_cast_spell(client, &gem_cast(11, 88, npc)).await;
        assert!(
            !s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("required AA"))
        );
    }

    /// An NPC Shadow Knight touches its target, an NPC Paladin lays hands on itself below 20 percent, each then
    /// waits 4300 s; a healthy Paladin looks again in two seconds.
    #[tokio::test]
    async fn npc_knights_cast_harm_touch_and_lay_on_hands() {
        let (mut s, client, npc) = world(1);
        s.spells.insert_for_test(spell(929, -250, 5, true));
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 5;
        crate::timer::set_for_test(11_100);
        s.npc_knight_attack(npc, client).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 1000 - 250);
        crate::timer::set_for_test(12_200);
        s.npc_knight_attack(npc, client).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            1000 - 250,
            "waits its reuse"
        );
        // the Paladin
        let (mut s, client, npc) = world(1);
        s.spells.insert_for_test(spell(87, 500, 6, false));
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 3;
        crate::timer::set_for_test(11_100);
        s.npc_knight_attack(npc, client).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 10_000, "healthy: nothing");
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
        crate::timer::set_for_test(13_200);
        s.npc_knight_attack(npc, client).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1500);
    }

    /// `Mob::AI_Process` calls `NPC::DoClassAttacks` on every tick in reach, after both hands (mob_ai.cpp:1315), so a knight's Harm
    /// Touch does not wait for the main hand. Before, it was cast only in a tick whose primary timer was up.
    #[tokio::test]
    async fn an_npc_knights_touch_does_not_wait_for_its_swing() {
        let (mut s, client, npc) = world(1);
        s.spells.insert_for_test(spell(929, -250, 5, true));
        s.zone.as_mut().unwrap().can_combat = true;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.class_ = 5;
        n.combat.target = Some(client);
        n.combat.timers.timed_for = Some(client);
        crate::timer::set_for_test(11_100);
        n.combat.timers.primary.start(60_000);
        s.npc_melee_tick(npc).await;
        // the touch's 250, plus what the off hand may hit for
        assert!(s.entity.clients[&client].combat_hp() <= 1000 - 250);
    }

    /// The knight's casts are `CastSpell`s (special_attacks.cpp:1882, 1889): a silenced or feared knight is refused
    /// (spells.cpp:536-570) and tries again in a second. Before, the spell landed anyway.
    #[tokio::test]
    async fn a_silenced_or_feared_knight_keeps_its_touch_and_tries_again() {
        for feared in [false, true] {
            // Harm Touch on the client, then Lay on Hands on the Paladin itself
            for (class, spell_id, value, detrimental) in [(5, 929, -250, true), (3, 87, 500, false)]
            {
                let (mut s, client, npc) = world(1);
                s.spells
                    .insert_for_test(spell(spell_id, value, 5, detrimental));
                let n = s.entity.npcs.get_mut(&npc).unwrap();
                n.class_ = class;
                n.current_hp = 1000;
                (n.buffs.feared, n.buffs.silenced) = (feared, !feared);
                let hp = |s: &Server| match class {
                    5 => s.entity.clients[&client].combat_hp(),
                    _ => s.entity.npcs[&npc].current_hp,
                };
                let before = hp(&s);
                crate::timer::set_for_test(11_100);
                s.npc_knight_attack(npc, client).await;
                assert_eq!(hp(&s), before, "class {class} feared {feared}");
                let n = s.entity.npcs.get_mut(&npc).unwrap();
                (n.buffs.feared, n.buffs.silenced) = (false, false);
                crate::timer::set_for_test(12_200);
                s.npc_knight_attack(npc, client).await;
                assert_ne!(hp(&s), before, "class {class} feared {feared}");
            }
        }
    }

    /// `Class::ShadowKnightGM` (24) and `PaladinGM` (22) share their class's case in `NPC::DoClassAttacks`
    /// (special_attacks.cpp:1881, 1887). Before, a guildmaster never touched.
    #[tokio::test]
    async fn a_guildmaster_knight_touches_too() {
        let (mut s, client, npc) = world(1);
        s.spells.insert_for_test(spell(929, -250, 5, true));
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 24;
        crate::timer::set_for_test(11_100);
        s.npc_knight_attack(npc, client).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 1000 - 250);
    }

    /// Handle_OP_CastSpell (client_packet.cpp:4388): gem 9 needs a rank of Mnemonic Retention (AA 1071); without it the
    /// cast is refused with a red line, with it the line is not sent.
    #[tokio::test]
    async fn gems_nine_to_twelve_need_mnemonic_retention() {
        let said = |s: &Server, c: u16| {
            s.entity.clients[&c]
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("required AA"))
        };
        let (mut s, client, npc) = world(5);
        s.spells.insert_for_test(spell(88, -100, 5, true));
        s.handle_cast_spell(client, &gem_cast(8, 88, npc)).await;
        assert!(said(&s, client));
    }
}

#[cfg(test)]
mod cast_check_tests {
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// `Mob::SpellFinished` refuses a target out of range (TARGET_OUT_OF_RANGE) or too close (TARGET_TOO_CLOSE) before it takes
    /// anything, whoever calls it (`#castspell`, a script): `spell_finished_false` says it gave up, and the caster is told. Before,
    /// such a call landed the spell at any distance.
    #[tokio::test]
    async fn spell_finished_refuses_a_target_out_of_range_or_too_close() {
        use std::sync::Arc;
        let (mut s, caster, npc) = zone_fixture();
        let mut nuke = spell(511, 0, -10, 0, true);
        nuke.formula.target_type = 5;
        nuke.range = 30.0;
        nuke.min_range = 25.0;
        nuke.formula.mana = 50;
        let nuke = Arc::new(nuke);
        s.spells.insert_for_test((*nuke).clone());
        // the strings the caster is told: (id, chat type) of each OP_SimpleMessage
        let said = |s: &mut crate::Server| {
            std::mem::take(&mut s.entity.clients.get_mut(&caster).unwrap().outbox)
                .into_iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
                .map(|(_, b)| {
                    (
                        u32::from_le_bytes(b[0..4].try_into().unwrap()),
                        u32::from_le_bytes(b[4..8].try_into().unwrap()),
                    )
                })
                .collect::<Vec<_>>()
        };
        let at = |s: &mut crate::Server, x: f32| {
            s.entity.npcs.get_mut(&npc).unwrap().position = [x, 0.0, 0.0, 0.0];
            s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
        };
        let red = crate::inventory::chat_color::RED;
        s.entity.clients.get_mut(&caster).unwrap().mana = 500;
        // far: out of range, told in red, nothing taken
        at(&mut s, 80.0);
        s.spell_finished_false = false;
        let hp = s.entity.npcs[&npc].current_hp;
        s.spell_finished(caster, npc, &nuke).await;
        assert!(s.spell_finished_false, "out of range gives up");
        assert_eq!(said(&mut s), vec![(100, red)], "TARGET_OUT_OF_RANGE");
        assert_eq!(s.entity.npcs[&npc].current_hp, hp, "nothing landed");
        assert_eq!(s.entity.clients[&caster].mana, 500, "no mana taken");
        // too close
        at(&mut s, 10.0);
        s.spell_finished_false = false;
        s.spell_finished(caster, npc, &nuke).await;
        assert!(s.spell_finished_false, "too close gives up");
        assert_eq!(said(&mut s), vec![(4602, red)], "TARGET_TOO_CLOSE");
        assert_eq!(s.entity.clients[&caster].mana, 500, "no mana taken");
        // in the band, behind a wall at x = 5 (a v1 map: two triangles across y and z): CANT_SEE_TARGET
        at(&mut s, 28.0);
        let mut b = 0x0100_0000u32.to_le_bytes().to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        for tri in [
            [
                [5.0f32, -50.0, -50.0],
                [5.0, 50.0, -50.0],
                [5.0, 50.0, 50.0],
            ],
            [[5.0, -50.0, -50.0], [5.0, 50.0, 50.0], [5.0, -50.0, 50.0]],
        ] {
            for v in tri.iter().flatten() {
                b.extend(v.to_le_bytes());
            }
            b.extend([0u8; 16]);
        }
        if s.zone.is_none() {
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
        }
        s.zone.as_mut().unwrap().spawns.map = Some(eq_map::map::Map::from_bytes(&b).unwrap());
        s.spell_finished_false = false;
        s.spell_finished(caster, npc, &nuke).await;
        assert!(s.spell_finished_false, "out of sight gives up");
        assert_eq!(said(&mut s), vec![(super::CANT_SEE_TARGET, red)]);
        assert_eq!(s.entity.clients[&caster].mana, 500, "no mana taken");
        s.zone.as_mut().unwrap().spawns.map = None;
        // in the band and in sight: it lands
        s.spell_finished_false = false;
        s.spell_finished(caster, npc, &nuke).await;
        assert!(!s.spell_finished_false, "in range goes on");
        assert!(said(&mut s).is_empty());
        // CheckWaterLoS: a target in water from dry land (the water is x > 20). Before, the spell landed.
        let mut w = b"EQEMUWATER".to_vec();
        w.extend([1u32, 2].iter().flat_map(|v| v.to_le_bytes()));
        // node 1 splits at loc.x = 20 (the lookup swaps x and y), node 2 is its water leaf
        for (number, normal_y, split, special, left) in
            [(1, 1.0f32, -20.0f32, 0, 2), (2, 0.0, 0.0, 1, 0)]
        {
            w.extend(i32::to_le_bytes(number));
            w.extend(
                [0.0, normal_y, 0.0, split]
                    .iter()
                    .flat_map(|v: &f32| v.to_le_bytes()),
            );
            w.extend(
                [0, special, left, 0]
                    .iter()
                    .flat_map(|v: &i32| v.to_le_bytes()),
            );
        }
        s.zone.as_mut().unwrap().spawns.water =
            Some(eq_map::water::WaterMap::from_bytes(&w).unwrap());
        s.spell_finished_false = false;
        s.spell_finished(caster, npc, &nuke).await;
        assert!(s.spell_finished_false, "into water from dry land");
        assert_eq!(said(&mut s), vec![(super::CANT_SEE_TARGET, red)]);
    }

    /// Spells:UseSpellImpliedTargeting for an item click (`CastSpell`, upstream spells.cpp:173-192): every click goes through it, a
    /// non-bard's instant one too; a bard's instant click does not call `CastSpell` (spells.cpp:7305) and keeps its target.
    #[tokio::test]
    async fn an_item_click_passes_through_to_the_targets_target_except_a_bards_instant_one() {
        use std::sync::Arc;
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Spells:UseSpellImpliedTargeting", "true");
        // a GM, so that no level restriction stops the buff
        s.entity.clients.get_mut(&caster).unwrap().pp.gm = 1;
        // the NPC targets the caster: a beneficial click at the NPC passes through to the caster
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
        let mut buff = spell(520, 4, 20, 10, false);
        buff.formula.target_type = 5;
        buff.formula.good_effect = 1;
        buff.range = 200.0;
        let buff = Arc::new(buff);
        s.spells.insert_for_test((*buff).clone());
        let has = |s: &mut crate::Server, id: u16| {
            s.buffs_mut(id)
                .is_some_and(|b| b.slots.iter().flatten().any(|b| b.row.spell_id == 520))
        };
        // a timed click: the cast aims at the NPC's target
        s.cast_item_slot(caster, npc, &buff, 23, 3000, false).await;
        let target = s.entity.clients[&caster]
            .casting
            .active
            .as_ref()
            .and_then(|c| c.target);
        assert_eq!(target, Some(caster), "the NPC's target");
        s.entity.clients.get_mut(&caster).unwrap().casting.active = None;
        // a non-bard's instant click lands on the NPC's target
        s.cast_item_slot(caster, npc, &buff, -1, 0, false).await;
        let (on_caster, on_npc) = (has(&mut s, caster), has(&mut s, npc));
        assert!(
            on_caster && !on_npc,
            "the instant click went to the caster: {on_caster} {on_npc}"
        );
        // a bard's instant click keeps its own target
        s.buffs_mut(caster).unwrap().slots.fill(None);
        s.cast_item_slot(caster, npc, &buff, -1, 0, true).await;
        let (on_caster, on_npc) = (has(&mut s, caster), has(&mut s, npc));
        assert!(
            on_npc && !on_caster,
            "the bard's instant click kept the NPC: {on_caster} {on_npc}"
        );
    }

    /// An AE duration spell is aimed on a beacon (spells.cpp:2467): the range is the bare one (no size modifier) and
    /// the sight of the target is not asked for.
    #[test]
    fn an_ae_duration_spell_is_checked_without_the_size_modifier_or_sight() {
        let (mut s, caster, npc) = zone_fixture();
        let mut rain = spell(512, 0, -10, 0, true);
        rain.formula.target_type = crate::spell_targets::st::AE_TARGET;
        rain.range = 30.0;
        rain.aoe_range = 20.0;
        rain.extra.ints.ae_duration = 12_000;
        let mob = s.spell_mob(caster).unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().position = [40.0, 0.0, 0.0, 0.0];
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
        assert_eq!(s.aim_range_check(caster, npc, &rain, &mob), Err(100));
        // the same spell without the duration: 30 + 20 (the size modifier) reaches 40
        rain.extra.ints.ae_duration = 0;
        assert_eq!(s.aim_range_check(caster, npc, &rain, &mob), Ok(npc));
    }

    /// SpellFinished's target checks: the range is the spell's plus GetRangeDistTargetSizeMod (20 for two small
    /// mobs), beyond it TARGET_OUT_OF_RANGE (100), inside min_range TARGET_TOO_CLOSE (4602). Before, a target
    /// just past the bare range was refused, min_range was not checked and the caster was told nothing.
    #[test]
    fn a_cast_target_is_checked_against_range_size_and_min_range() {
        let (mut s, caster, npc) = zone_fixture();
        let mut nuke = spell(510, 0, -10, 0, true);
        nuke.formula.target_type = 5;
        nuke.range = 5.0;
        let mob = s.spell_mob(caster).unwrap();
        let at = |s: &mut crate::Server, x: f32| {
            s.entity.npcs.get_mut(&npc).unwrap().position = [x, 0.0, 0.0, 0.0];
            s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
        };
        at(&mut s, 20.0);
        assert_eq!(s.cast_center_why(caster, npc, &nuke, &mob, false), Ok(npc));
        at(&mut s, 30.0);
        assert_eq!(s.cast_center_why(caster, npc, &nuke, &mob, false), Err(100));
        nuke.min_range = 25.0;
        at(&mut s, 20.0);
        assert_eq!(
            s.cast_center_why(caster, npc, &nuke, &mob, false),
            Err(4602)
        );
        s.tell_cast_refused(caster, 4602);
        assert!(
            s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage
                    || *op == eq_rof2::ops::OP_FormattedMessage),
            "the caster is told"
        );
    }

    /// `CastSpell`'s mana tap check: a mana tap is blocked unless `Spells:ManaTapsOnAnyClass`; with
    /// `Spells:ManaTapsRequireNPCMana` a caster class target needs mana, a pure melee one does not.
    #[test]
    fn a_mana_tap_is_blocked_by_the_rules() {
        let (mut s, caster, npc) = zone_fixture();
        let mut tap = spell(500, 15, -10, 0, true);
        tap.formula.target_type = 13;
        s.entity.clients.get_mut(&caster).unwrap().combat.target = Some(npc);
        assert!(
            s.mana_tap_blocked(caster, &tap),
            "any class is off by default"
        );
        s.rules.set("Spells:ManaTapsOnAnyClass", "true");
        assert!(!s.mana_tap_blocked(caster, &tap));
        s.rules.set("Spells:ManaTapsRequireNPCMana", "true");
        s.entity.npcs.get_mut(&npc).unwrap().mob.mana = 0;
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 12;
        assert!(s.mana_tap_blocked(caster, &tap), "a wizard without mana");
        s.entity.npcs.get_mut(&npc).unwrap().mob.mana = 50;
        assert!(!s.mana_tap_blocked(caster, &tap));
        s.entity.npcs.get_mut(&npc).unwrap().mob.mana = 0;
        s.entity.npcs.get_mut(&npc).unwrap().class_ = 1;
        assert!(
            !s.mana_tap_blocked(caster, &tap),
            "a warrior has none to need"
        );
        // not a tap, or no target
        let nuke = spell(501, 254, -10, 0, true);
        assert!(!s.mana_tap_blocked(caster, &nuke));
        s.entity.clients.get_mut(&caster).unwrap().combat.target = None;
        assert!(!s.mana_tap_blocked(caster, &tap));
    }

    /// `Spells:UseSpellImpliedTargeting`: a beneficial spell at an NPC passes through to the NPC's target when that
    /// is a player; without a target's target, or a suitable target, nothing changes.
    #[test]
    fn a_spell_passes_through_a_target_that_does_not_suit_it() {
        let (mut s, caster, npc) = zone_fixture();
        let mut heal = spell(502, 254, 10, 0, false);
        heal.formula.detrimental = false;
        heal.formula.good_effect = 1;
        // a single target spell with a range
        heal.formula.target_type = 5;
        heal.range = 100.0;
        assert_eq!(s.implied_target(caster, npc, &heal), Some(npc));
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
        assert_eq!(s.implied_target(caster, npc, &heal), Some(caster));
        // the target's target out of the spell's range is taken all the same (`DoCastingChecksOnTarget` asks no range)
        use crate::client::{Client, ClientState, ConnState};
        let mut far = Client::new("127.0.0.1:9".parse().unwrap(), 0, &s.rules);
        far.client_state = ClientState::Connected;
        far.conn_state = ConnState::ClientConnectFinished;
        far.position = [5000.0, 0.0, 0.0, 0.0];
        let far = s.entity.add_client(far);
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(far);
        assert_eq!(s.implied_target(caster, npc, &heal), Some(far));
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(caster);
        // a detrimental spell at the NPC suits it already
        let nuke = spell(503, 254, -10, 0, true);
        assert_eq!(s.implied_target(caster, npc, &nuke), Some(npc));
    }

    /// Implied targeting counts a bot, a bot's pet and a mercenary as the players' side (`IsOfClientBot`, spells.cpp:180): a
    /// nuke aimed at one passes to its target. Before, only a client and a client's pet did.
    #[test]
    fn implied_targeting_passes_through_bots_and_mercenaries() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        let (mut s, caster, npc) = zone_fixture();
        let add = |s: &mut crate::Server| {
            s.add_npc(Npc::new(
                Arc::new(NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    level: 10,
                    ..Default::default()
                }),
                0,
                [1.0; 4],
                None,
            ))
        };
        let nuke = spell(503, 254, -10, 0, true);
        let row = eq_db_repos::tables::bot_data::BotData {
            name: "Ownbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let pet = add(&mut s);
        s.entity.npcs.get_mut(&pet).unwrap().pet =
            Some(crate::pets::PetState::new(bot, Vec::new(), 0, 0, 0));
        let merc = add(&mut s);
        s.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::default());
        for (who, name) in [(bot, "bot"), (pet, "bot's pet"), (merc, "mercenary")] {
            s.entity.npcs.get_mut(&who).unwrap().combat.target = Some(npc);
            assert_eq!(s.implied_target(caster, who, &nuke), Some(npc), "{name}");
        }
        // a swarm pet has no owner id, so `HasOwner` is false for it: the nuke stays on it
        let swarm = add(&mut s);
        let n = s.entity.npcs.get_mut(&swarm).unwrap();
        n.pet = Some(crate::pets::PetState::new(
            bot,
            Vec::new(),
            crate::pets::pet_type::SWARM,
            0,
            0,
        ));
        n.combat.target = Some(npc);
        assert_eq!(
            s.implied_target(caster, swarm, &nuke),
            Some(swarm),
            "swarm pet"
        );
    }

    /// `Mob::CheckSpellLevelRestriction`: a beneficial buff of a high level spell needs a recipient of the
    /// level the table asks for; an NPC caster only under `Spells:NPCBuffLevelRestrictions`.
    #[test]
    fn a_high_level_buff_needs_a_recipient_of_the_level() {
        let (mut s, client, npc) = zone_fixture();
        // the client is level 30
        let mut buff = spell(504, 254, 10, 50, false);
        buff.formula.good_effect = 1;
        buff.formula.buff_duration_formula = 1;
        buff.formula.classes = [70; 16];
        // not restricted by the NPC rule's default
        assert!(s.check_spell_level_restriction(client, npc, &buff));
        s.rules.set("Spells:NPCBuffLevelRestrictions", "true");
        assert!(
            !s.check_spell_level_restriction(client, npc, &buff),
            "over 65 needs level 61"
        );
        buff.formula.classes = [55; 16];
        assert!(
            !s.check_spell_level_restriction(client, npc, &buff),
            "55 / 2 + 15 = 42"
        );
        buff.formula.classes = [40; 16];
        assert!(s.check_spell_level_restriction(client, npc, &buff));
        // a self spell and a detrimental one are free
        buff.formula.classes = [70; 16];
        buff.formula.target_type = 6;
        assert!(s.check_spell_level_restriction(client, npc, &buff));
        buff.formula.target_type = 5;
        buff.formula.good_effect = 0;
        assert!(s.check_spell_level_restriction(client, npc, &buff));
        // a player caster is held to the rule only for a player recipient: an NPC recipient is free
        s.rules.set("Spells:NPCBuffLevelRestrictions", "false");
        buff.formula.good_effect = 1;
        assert!(s.check_spell_level_restriction(npc, client, &buff));
    }

    /// DetermineSpellTargets: a ST_GroupNoPets spell aimed at the caster's pet (with /tgb) is refused with
    /// NO_CAST_ON_PET, "You cannot cast this spell on your pet." Before, it was refused without a word.
    #[test]
    fn a_no_pets_group_spell_aimed_at_a_pet_says_so() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity.npcs.get_mut(&npc).unwrap().pet =
            Some(crate::pets::PetState::new(caster, b"Rex".to_vec(), 0, 1, 0));
        s.rules.set("Character:EnableTGB", "true");
        s.entity.clients.get_mut(&caster).unwrap().tgb = true;
        // /tgb only applies to a beneficial spell with a duration (IsTGBCompatibleSpell)
        let mut heal = spell(511, 0, 1, 10, false);
        heal.formula.good_effect = 1;
        heal.aoe_range = 1000.0;
        heal.formula.target_type = crate::spell_targets::st::GROUP_NO_PETS;
        let mob = s.spell_mob(caster).unwrap();
        assert_eq!(
            s.cast_center_why(caster, npc, &heal, &mob, false),
            Err(4045)
        );
        heal.formula.target_type = crate::spell_targets::st::GROUP;
        assert_eq!(s.cast_center_why(caster, npc, &heal, &mob, false), Ok(npc));
    }
}
