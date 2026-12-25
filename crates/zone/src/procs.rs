//! Weapon, spell and defensive procs (`attack.cpp`: GetProcChances, GetDefensiveProcChances,
//! TryDefensiveProc, TryCombatProcs, TryWeaponProc, TrySpellProc; `mob.cpp`: ExecWeaponProc,
//! TriggerDefensiveProcs; `spell_effects.cpp`: GetProcID).
//!
//! A client tries its procs every attack tick (`TryCombatProcs` before the rounds of a hand), an NPC after a
//! landed hit (`NPC::Attack`); a defender tries its defensive procs after the attacker's rounds
//! (`TriggerDefensiveProcs`). Weapon procs are the worn weapon's combat proc effect and the ones of its
//! augments; spell procs come from buffs with SE_AddMeleeProc (419), SE_WeaponProc (85), SE_RangedProc (201)
//! and SE_DefensiveProc (323), read off the buffs when the proc is tried (the C++ keeps proc lists that the
//! buffs fill and empty).
//!
//! Ported below: proc limit timers (`proc_reuse_time`), the skill limiter of procs (`PassLimitToSkill`),
//! AA procs (`aabonuses.*Proc`), NPC innate procs (`PermaProcs`), the `ProcChanceSPA` / `SpellProcChance`
//! bonuses, `NumHits` of procs, the quest event `EVENT_WEAPON_PROC`; the skill procs (`TrySkillProc`) are
//! `try_skill_proc`, the defender's (block, parry, riposte, dodge) `defensive_skill_procs`, the twin proc of
//! `ExecWeaponProc` (SE_FcTwincast).

use std::sync::Arc;

use crate::Server;
use crate::item_data::ItemData;
use crate::item_instance::ItemInstance;
use crate::spell_data::SpellData;

/// ItemType1HPiercing
const ITEM_1H_PIERCING: u8 = 2;
const WEAPON_PROC: i32 = 85;
const RANGED_PROC: i32 = 201;
const DEFENSIVE_PROC: i32 = 323;
const ADD_MELEE_PROC: i32 = 419;
const SPELL_VAMPIRIC_EMBRACE: u16 = 821;
const SPELL_VAMPIRIC_EMBRACE_OF_SHADOW: u16 = 822;
const DIVINE_AURA: i32 = 40;
/// ItemEffectCombatProc
const ITEM_EFFECT_COMBAT_PROC: u8 = 0;
/// PROC_TOOLOW, PROC_PETTOOLOW
const PROC_TOOLOW: u32 = 126;
const PROC_PETTOOLOW: u32 = 127;
const RED: u32 = 13;

pub(crate) const SLOT_PRIMARY: i32 = 13;
pub(crate) const SLOT_SECONDARY: i32 = 14;
pub(crate) const SLOT_RANGE: i32 = 11;

/// `Combat:MaxProcs` (the hard cap is `MAX_PROCS`, 11): how many spell procs a mob holds; an applied poison
/// takes one of the slots.
pub(crate) fn cap_spell_procs(procs: &mut Vec<SpellProc>, max_procs: i32, poison: bool) {
    let max = max_procs.clamp(0, 11) as usize;
    procs.truncate(max.saturating_sub(usize::from(poison)));
}

/// What kind of proc: they have their own limit timers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcKind {
    Melee = 0,
    Ranged = 1,
    Defensive = 2,
}

/// SE_Proc_Timer_Modifier and SE_LimitToSkill
const PROC_TIMER_MODIFIER: i32 = 512;
const LIMIT_TO_SKILL: i32 = 428;
const HIGHEST_SKILL: i32 = 77;
/// `MAX_AA_PROCS`: four ints per AA proc
const MAX_AA_PROCS: usize = 16;
const SKILL_HAND_TO_HAND: i32 = 28;
/// `NumHit::DefensiveSpellProcs` and `NumHit::OffensiveSpellProcs`
const NUMHIT_DEFENSIVE_PROCS: i32 = 10;
const NUMHIT_OFFENSIVE_PROCS: i32 = 11;

/// A spell proc off a buff or an AA: the spell it casts, its chance in percent, where it comes from (the
/// buff's spell, minus the AA rank id), its lock out time in ms and the skills it is limited to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpellProc {
    pub spell: u16,
    pub chance: i32,
    pub base_spell: u16,
    pub origin: i32,
    pub reuse: u32,
    /// None: no skill limit (`PassLimitToSkill`)
    pub skills: Option<Vec<i32>>,
    /// `level_override`: the level of the buff's caster for a melee buff proc, -1 for any other
    pub level: i32,
}

/// An NPC spell list's procs: (spell, chance in percent); the ranged and defensive chances already hold
/// their 100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InnateProcs {
    pub melee: Option<(u16, i32)>,
    pub ranged: Option<(u16, i32)>,
    pub defensive: Option<(u16, i32)>,
}

/// The effects of one spell or AA rank, as (effect id, base value, limit value).
type Eff = (i32, i32, i32);

/// `GetSpellProcLimitTimer`: the limit value of the first SE_Proc_Timer_Modifier after a proc effect of `kind`.
fn limit_timer(effs: &[Eff], proc_effects: &[i32]) -> u32 {
    let mut seen = false;
    for &(id, _, limit) in effs {
        if proc_effects.contains(&id) {
            seen = true;
        }
        if seen && id == PROC_TIMER_MODIFIER {
            return limit.max(0) as u32;
        }
    }
    0
}

/// `PassLimitToSkill`'s data: the skills the effects limit the proc to (None when there is no limit).
fn skill_limits(effs: &[Eff], proc_effect: i32) -> Option<Vec<i32>> {
    let mut seen = false;
    let mut out: Option<Vec<i32>> = None;
    for &(id, base, _) in effs {
        if id == proc_effect {
            seen = true;
        }
        if seen && id == LIMIT_TO_SKILL && base <= HIGHEST_SKILL {
            out.get_or_insert_with(Vec::new).push(base);
        }
    }
    out
}

impl Server {
    /// `Mob::GetProcID`: the proc's spell id, off by one for a Shadow Knight only spell file entry
    /// (`Spells:SHDProcIDOffByOne`).
    fn proc_id(&self, spell: &SpellData, i: usize) -> u16 {
        let base = spell.formula.base_value[i];
        if !self.rules.b("Spells:SHDProcIDOffByOne") {
            return base as u16;
        }
        let sk = spell.formula.classes[4] < 255;
        let other = spell
            .formula
            .classes
            .iter()
            .enumerate()
            .any(|(x, &l)| x != 4 && l < 255);
        (if sk && !other { base + 1 } else { base }) as u16
    }

    /// (Mob::AddProcToWeapon / Mob::AddDefensiveProc / Mob::AddRangedProc: the C++ proc lists are read off the buffs here)
    /// The procs of the kind `effects` that the buffs of `id` hold, in slot order.
    pub(crate) fn buff_procs(&self, id: u16, effects: &[i32]) -> Vec<SpellProc> {
        let Some(m) = self.entity.mob_ref(id) else {
            return vec![];
        };
        let mut out = vec![];
        for b in m.buffs.slots.iter().flatten() {
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            let effs: Vec<Eff> = (0..12)
                .map(|i| {
                    (
                        sd.formula.effect_id[i],
                        sd.formula.base_value[i],
                        sd.limit_value[i],
                    )
                })
                .collect();
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if effects.contains(&e) {
                    let mut spell = self.proc_id(sd, i);
                    // AddProcToWeapon / RemoveProcFromWeapon: a Shadow Knight's Vampiric Embrace procs its own spell
                    if matches!(e, ADD_MELEE_PROC | WEAPON_PROC)
                        && spell == SPELL_VAMPIRIC_EMBRACE
                        && m.class_ == 5
                    {
                        spell = SPELL_VAMPIRIC_EMBRACE_OF_SHADOW;
                    }
                    out.push(SpellProc {
                        spell,
                        chance: 100 + sd.limit_value[i],
                        base_spell: b.row.spell_id,
                        origin: i32::from(b.row.spell_id),
                        reuse: limit_timer(&effs, effects),
                        // only SE_AddMeleeProc and SE_RangedProc carry a skill limit
                        skills: match e {
                            ADD_MELEE_PROC | RANGED_PROC => skill_limits(&effs, e),
                            _ => None,
                        },
                        // only the melee procs cast at the level of the buff's caster
                        level: if matches!(e, ADD_MELEE_PROC | WEAPON_PROC) {
                            i32::from(b.row.caster_level)
                        } else {
                            -1
                        },
                    });
                }
            }
        }
        out
    }

    /// `aabonuses.SpellProc / RangedProc / DefensiveProc`: the procs of the AA ranks of a client. The
    /// melee and ranged lock out time is the proc's rate modifier (the C++ reads the wrong slot), a
    /// defensive one the SE_Proc_Timer_Modifier after it. Each kind holds `MAX_AA_PROCS / 4` (4) procs, the
    /// first ranks' (`ApplyAABonuses`); the skill limit is `PassLimitToSkill`'s (see `aa_skill_limits`).
    pub(crate) fn aa_procs(&self, id: u16, effects: &[i32]) -> Vec<SpellProc> {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return vec![];
        };
        let defensive = effects == [DEFENSIVE_PROC];
        let mut out = vec![];
        // SpellProc (SE 85 and 419 share it), RangedProc, DefensiveProc
        let mut held = [0usize; 3];
        for (&aa, &(points, _)) in &c.aa.ranks {
            let Some((_, rank)) = z.aa.ability_and_rank(aa, points as i32) else {
                continue;
            };
            let effs: Vec<Eff> = rank
                .effects
                .iter()
                .map(|e| (e.effect_id, e.base_value, e.limit_value))
                .collect();
            for &(e, base, limit) in &effs {
                let slot = match e {
                    WEAPON_PROC | ADD_MELEE_PROC => 0,
                    RANGED_PROC => 1,
                    _ => 2,
                };
                if effects.contains(&e) && held[slot] < MAX_AA_PROCS / 4 {
                    held[slot] += 1;
                    out.push(SpellProc {
                        spell: base as u16,
                        chance: 100 + limit,
                        base_spell: 0,
                        origin: -rank.id,
                        reuse: if defensive {
                            limit_timer(&effs, effects)
                        } else {
                            limit.max(0) as u32
                        },
                        skills: match e {
                            WEAPON_PROC | ADD_MELEE_PROC => {
                                self.aa_skill_limits(id, ADD_MELEE_PROC)
                            }
                            RANGED_PROC => self.aa_skill_limits(id, RANGED_PROC),
                            _ => None,
                        },
                        level: -1,
                    });
                }
            }
        }
        out
    }

    /// `PassLimitToSkill` for an AA proc: it does not look at the proc's own rank. It walks every rank of the
    /// client, the effects in order, from the first `proc_type` effect (SE_AddMeleeProc, or SE_RangedProc;
    /// SE_WeaponProc does not count) on, and every SE_LimitToSkill after it limits all the AA procs of that type.
    fn aa_skill_limits(&self, id: u16, proc_type: i32) -> Option<Vec<i32>> {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return None;
        };
        let mut seen = false;
        let mut out: Option<Vec<i32>> = None;
        for (&aa, &(points, _)) in &c.aa.ranks {
            let Some((_, rank)) = z.aa.ability_and_rank(aa, points as i32) else {
                continue;
            };
            for e in &rank.effects {
                seen |= e.effect_id == proc_type;
                if seen && e.effect_id == LIMIT_TO_SKILL && e.base_value <= HIGHEST_SKILL {
                    out.get_or_insert_with(Vec::new).push(e.base_value);
                }
            }
        }
        out
    }

    /// `Mob::HasProcs`: a melee proc of the buffs or AAs (`SpellProcs`, `aabonuses.SpellProc`) or an innate one (`PermaProcs`)
    pub(crate) fn has_procs(&self, id: u16) -> bool {
        let kinds = [WEAPON_PROC, ADD_MELEE_PROC];
        !self.buff_procs(id, &kinds).is_empty()
            || !self.aa_procs(id, &kinds).is_empty()
            || self
                .entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.innate_procs.melee.is_some())
    }

    /// `Mob::IsCombatProc`: `spell` is one of the proc spells the mob holds (weapon, ranged and defensive procs of its
    /// buffs and AAs, and an NPC's innate ones); false while `Spells:FocusCombatProcs` is set.
    pub(crate) fn is_combat_proc(&self, id: u16, spell: u16) -> bool {
        if self.rules.b("Spells:FocusCombatProcs") {
            return false;
        }
        let kinds = [WEAPON_PROC, ADD_MELEE_PROC, RANGED_PROC, DEFENSIVE_PROC];
        let innate = self.entity.npcs.get(&id).map(|n| n.innate_procs);
        self.buff_procs(id, &kinds).iter().any(|p| p.spell == spell)
            || self.aa_procs(id, &kinds).iter().any(|p| p.spell == spell)
            || innate.is_some_and(|i| {
                [i.melee, i.ranged, i.defensive]
                    .iter()
                    .flatten()
                    .any(|&(s, _)| s == spell)
            })
    }

    fn combat_of(&mut self, id: u16) -> Option<&mut crate::combat::Combat> {
        if self.entity.clients.contains_key(&id) {
            return self.entity.clients.get_mut(&id).map(|c| &mut c.combat);
        }
        self.entity.npcs.get_mut(&id).map(|n| &mut n.combat)
    }

    /// (Mob::IsProcLimitTimerActive)
    /// Is a limit timer of this proc still running? (`IsProcLimitTimerActive`)
    fn proc_limited(&mut self, id: u16, p: &SpellProc, kind: ProcKind) -> bool {
        if p.reuse == 0 {
            return false;
        }
        let Some(combat) = self.combat_of(id) else {
            return false;
        };
        let key = (p.origin, kind as u8);
        match combat.proc_limits.get_mut(&key) {
            Some(t) => {
                if t.check() {
                    combat.proc_limits.remove(&key);
                    false
                } else {
                    true
                }
            }
            None => false,
        }
    }

    /// (Mob::SetProcLimitTimer)
    /// A proc went off: its limit timer starts and its hit counter ticks (`SetProcLimitTimer`,
    /// `CheckNumHitsRemaining(OffensiveSpellProcs / DefensiveSpellProcs)`).
    fn proc_fired(&mut self, id: u16, p: &SpellProc, kind: ProcKind) {
        if p.reuse > 0
            && let Some(combat) = self.combat_of(id)
        {
            combat
                .proc_limits
                .insert((p.origin, kind as u8), crate::timer::Timer::new(p.reuse));
        }
        if p.base_spell != 0 {
            self.check_numhits_of(
                id,
                p.base_spell,
                if kind == ProcKind::Defensive {
                    NUMHIT_DEFENSIVE_PROCS
                } else {
                    NUMHIT_OFFENSIVE_PROCS
                },
            );
        }
    }

    /// `CheckNumHitsRemaining(type, 0, spell_id)`: the buff of `spell_id` counts one hit when its type is
    /// `kind`, and fades at none left.
    pub(crate) fn check_numhits_of(&mut self, id: u16, spell: u16, kind: i32) {
        if self
            .spells
            .get(spell)
            .is_none_or(|s| s.numhits_type != kind)
        {
            return;
        }
        let Some(b) = self.buffs_mut(id) else { return };
        let mut fade = None;
        let mut left = vec![];
        let mut told = None;
        for (slot, b) in b.slots.iter_mut().enumerate() {
            let Some(b) = b else { continue };
            if b.row.spell_id == spell && b.row.numhits > 0 {
                b.row.numhits -= 1;
                told = Some(b.row.numhits as u32);
                if b.row.numhits == 0 {
                    fade = Some(slot);
                } else {
                    left.push(slot);
                }
            }
        }
        for slot in left {
            self.send_buff_num_hit_packet(id, slot);
        }
        if let Some(slot) = fade {
            self.num_hits_spent(id, slot);
            if !self.try_fade_effect(id, slot) {
                self.fade_spell_buff(id, slot);
            }
        }
        if let Some(left) = told {
            self.bot_buff_counter(id, spell, left);
        }
    }

    /// (Mob::PassLimitToSkill)
    /// `PassLimitToSkill`: no limit, or the weapon skill is one of them.
    fn passes_skill_limit(p: &SpellProc, skill: i32) -> bool {
        p.skills.as_ref().is_none_or(|l| l.contains(&skill))
    }

    /// (Mob::GetWeaponSpeedbyHand)
    /// `GetWeaponSpeedbyHand` in ms: the attack timer of the hand, at least `Combat:MinHastedDelay`.
    pub(crate) fn weapon_speed(&self, id: u16, hand: i32) -> u32 {
        let (timers, ranged_ms) = if let Some(c) = self.entity.clients.get(&id) {
            (&c.combat.timers, c.combat.ranged_ms)
        } else if let Some(n) = self.entity.npcs.get(&id) {
            (&n.combat.timers, n.combat.ranged_ms)
        } else {
            return 0;
        };
        let speed = match hand {
            SLOT_PRIMARY => timers.primary.duration(),
            SLOT_SECONDARY => timers.secondary.duration(),
            SLOT_RANGE => ranged_ms,
            _ => 0,
        };
        speed.max(self.rules.i("Combat:MinHastedDelay").max(0) as u32)
    }

    /// `Mob::GetProcChances`: the chance (0..1) of one proc try for the hand.
    /// `dex` is the attacker's `GetDEX()`, from the `spell_mob` the caller already built.
    fn proc_chances(&self, id: u16, dex: i32, bonus: f32, hand: i32) -> f32 {
        let dex = dex as f32;
        let mut bonus = bonus;
        let mut chance;
        if self.rules.b("Combat:AdjustProcPerMinute") {
            chance = self.weapon_speed(id, hand) as f32 * self.rules.r("Combat:AvgProcsPerMinute")
                / 60000.0;
            bonus += dex * self.rules.r("Combat:ProcPerMinDexContrib");
            chance += chance * bonus / 100.0;
        } else {
            chance = self.rules.r("Combat:BaseProcChance")
                + dex / self.rules.r("Combat:ProcDexDivideBy");
            chance += chance * bonus / 100.0;
        }
        chance
    }

    /// `Mob::GetDefensiveProcChances` for `defender` against the weapon speed of `attacker`'s hand.
    fn defensive_proc_chances(&self, attacker: u16, defender: u16, hand: i32) -> f32 {
        let agi = self.spell_mob(defender).map_or(0, |m| m.agi) as f32;
        let chance = self.weapon_speed(attacker, hand) as f32
            * self.rules.r("Combat:AvgDefProcsPerMinute")
            / 60000.0;
        let bonus = agi * self.rules.r("Combat:DefProcPerMinAgiContrib") / 100.0;
        chance + chance * bonus
    }

    /// `zone->random.Roll(chance)` for a fraction.
    /// `zone->random.Roll(chance)` for a proc (chance in 0..1)
    pub fn proc_roll(&mut self, chance: f32) -> bool {
        self.zone
            .as_mut()
            .is_some_and(|z| z.spawns.random.real(0.0, 1.0) <= f64::from(chance))
    }

    /// `Mob::ExecWeaponProc`: a beneficial proc spell lands on the one who procs, anything else on `on`
    /// (not on a dead client).
    pub async fn exec_weapon_proc(&mut self, caster: u16, spell: u16, on: u16) {
        self.exec_weapon_proc_item(caster, spell, on, None).await;
    }

    /// `NPC::GetInnateProcSpellID() == spell`: with `Spells:NPCInnateProcOverride` the melee proc of the NPC's spell list
    /// is its innate proc (`innate_proc_spell_id`), which always goes to the target.
    pub(crate) fn is_innate_proc_override(&self, npc: u16, spell: u16) -> bool {
        self.rules.b("Spells:NPCInnateProcOverride")
            && self
                .entity
                .npcs
                .get(&npc)
                .and_then(|n| n.innate_procs.melee)
                .is_some_and(|(s, _)| s == spell)
    }

    /// [`exec_weapon_proc`](Self::exec_weapon_proc) for the proc of an item (`inst`: the weapon or its augment):
    /// a client's item script gets `EVENT_WEAPON_PROC` first and a non-zero answer stops the proc.
    pub async fn exec_weapon_proc_item(
        &mut self,
        caster: u16,
        spell: u16,
        on: u16,
        inst: Option<&ItemInstance>,
    ) {
        let Some(entry) = self.spells.get(spell).cloned() else {
            return;
        };
        if !entry.formula.valid {
            return;
        }
        // Mob::ExecWeaponProc's early returns (mob.cpp:5286-5330): what is immune to harm from a client or to the damage of
        // the proccer's kind, a proccer that cannot cast (no-cast pet), is silenced (a discipline is no spell) or is
        // amnesiac (a discipline is all it cannot use)
        let special = |id: u16, ability: usize| {
            self.entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.ai.special[ability] != 0)
        };
        let caster_bot = self
            .entity
            .npcs
            .get(&caster)
            .is_some_and(|n| n.bot.is_some());
        let caster_client = self.entity.clients.contains_key(&caster);
        if special(on, 35)
            || (caster_bot && special(on, 57))
            || (caster_client && special(on, 47))
            || (!caster_client && !caster_bot && special(on, 48))
            || self
                .entity
                .npcs
                .get(&caster)
                .is_some_and(|n| n.pet.as_ref().is_some_and(|p| p.nocast))
        {
            return;
        }
        let discipline = self.rules.f().is_discipline(entry.id, &entry.formula);
        let (silenced, amnesiac) = self
            .entity
            .mob_ref(caster)
            .map_or((false, false), |m| (m.buffs.silenced, m.buffs.amnesiac));
        if silenced && !discipline {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(13, 207);
            }
            return;
        }
        if amnesiac && discipline {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(13, 5806);
            }
            return;
        }
        if let Some(inst) = inst
            && self.entity.clients.contains_key(&caster)
            && self.quest_item_has_sub(inst, crate::quest::Event::WeaponProc)
            && self
                .quest_event_item_with(
                    caster,
                    inst,
                    crate::quest::Event::WeaponProc,
                    "",
                    u32::from(spell),
                    self.mob_entref(on),
                )
                .0
                != 0
        {
            return;
        }
        // Mob::ExecWeaponProc's twin proc: a player's SE_FcTwincast focus may cast the proc a second time
        let twin = self.entity.clients.contains_key(&caster) && {
            let chance = self.focus_effect(caster, crate::spell_mods::FocusKind::Twincast, &entry);
            chance != 0 && self.roll_percent(i64::from(chance))
        };
        for _ in 0..if twin { 2 } else { 1 } {
            // Mob::ExecWeaponProc: a beneficial proc is cast on the caster, but not an NPC's innate melee proc
            // with Spells:NPCInnateProcOverride (innate_proc_spell_id) and not a ST_TargetsTarget (46) one
            if !entry.formula.detrimental
                && entry.formula.target_type != 46
                && !self.is_innate_proc_override(caster, spell)
            {
                Box::pin(self.spell_finished_ex(caster, caster, &entry, true)).await;
            } else if !self.entity.clients.get(&on).is_some_and(|c| c.combat.dead) {
                Box::pin(self.spell_finished_ex(caster, on, &entry, true)).await;
            }
        }
    }

    /// (`Mob::TriggerDefensiveProcs`)
    /// `Mob::TryDefensiveProc` through `TriggerDefensiveProcs(on, hand, false)`: the target `defender` of
    /// `attacker`'s rounds tries its defensive procs against the attacker (none: `Mob::HasDefensiveProcs`).
    pub(crate) async fn trigger_defensive_procs(
        &mut self,
        attacker: u16,
        defender: u16,
        hand: i32,
    ) {
        let mut procs = self.buff_procs(defender, &[DEFENSIVE_PROC]);
        if let Some((spell, pct)) = self
            .entity
            .npcs
            .get(&defender)
            .and_then(|n| n.innate_procs.defensive)
        {
            procs.push(SpellProc {
                spell,
                chance: pct,
                base_spell: 0,
                origin: 0,
                reuse: 0,
                skills: None,
                level: -1,
            });
        }
        procs.extend(self.aa_procs(defender, &[DEFENSIVE_PROC]));
        if procs.is_empty() {
            return;
        }
        // `TryDefensiveProc` asks only the attacker, `!on->HasDied() && on->GetHP() > 0` (attack.cpp:4929)
        let hp = self.entity.clients.get(&attacker).map_or_else(
            || self.entity.npcs.get(&attacker).map_or(0, |n| n.current_hp),
            |c| c.combat_hp(),
        );
        if self.has_died(attacker) || hp <= 0 {
            return;
        }
        let mut chance = self.defensive_proc_chances(attacker, defender, hand);
        if hand == SLOT_SECONDARY {
            chance /= 2.0;
        }
        // Mob::TryDefensiveProc (attack.cpp:4917) runs on the defender (`this`) with the attacker as `on`:
        // `level_diff = GetLevel() - on->GetLevel()` is the defender's level minus the attacker's, whatever
        // its comment says. 10 percent a level (the modifier) beyond the gap.
        let level = |s: &Server, id: u16| {
            s.entity
                .clients
                .get(&id)
                .map(|c| i32::from(c.level))
                .or_else(|| s.entity.npcs.get(&id).map(|n| i32::from(n.level)))
                .unwrap_or(0)
        };
        let gap = self.rules.i("Spells:DefensiveProcPenaltyLevelGap");
        let diff = level(self, defender) - level(self, attacker);
        let mut penalty = 0.0f32;
        if gap >= 0 && diff > gap {
            penalty = ((diff - gap) as f32
                * self.rules.r("Spells:DefensiveProcPenaltyLevelGapModifier"))
                as i32 as f32;
        }
        chance -= chance * penalty / 100.0;
        if chance < 0.0 {
            return;
        }
        for p in procs {
            if self.proc_limited(defender, &p, ProcKind::Defensive) {
                continue;
            }
            let c = chance * (p.chance as f32 / 100.0);
            if self.proc_roll(c) && p.spell > 1 {
                self.proc_level_override = p.level;
                Box::pin(self.exec_weapon_proc(defender, p.spell, attacker)).await;
                self.proc_level_override = -1;
                self.proc_fired(defender, &p, ProcKind::Defensive);
            }
        }
    }

    /// `Mob::TriggerDefensiveProcs`, its defensive skill procs: a swing that the defender blocked, parried,
    /// riposted or dodged (`damage` -1 to -4) runs the attacker's `TryCastOnSkillUse` for that skill (the C++
    /// asks it of the attacker), then the defender's skill procs for it against the attacker, attempt and
    /// success, at the attacker's weapon speed in `hand` (`TrySkillProc(.., IsDefensive)`).
    pub(crate) async fn defensive_skill_procs(
        &mut self,
        attacker: u16,
        defender: u16,
        hand: i32,
        damage: i64,
    ) {
        use eq_formulas::combat::{DMG_BLOCKED, DMG_DODGED, DMG_PARRIED, DMG_RIPOSTED};
        use eq_formulas::mob::skill;
        let skill = match damage {
            DMG_BLOCKED => skill::BLOCK,
            DMG_PARRIED => skill::PARRY,
            DMG_RIPOSTED => skill::RIPOSTE,
            DMG_DODGED => skill::DODGE,
            _ => return,
        } as i32;
        Box::pin(self.try_cast_on_skill_use(attacker, defender, skill)).await;
        for success in [false, true] {
            Box::pin(
                self.try_skill_proc_chance_of(
                    defender, attacker, skill, 0, success, hand, attacker,
                ),
            )
            .await;
        }
    }

    /// The procs of a client's attack tick for one hand: its combat procs, then the target's defensive procs.
    pub(crate) async fn client_hand_procs(&mut self, id: u16, on: u16, hand: i32) {
        let inst = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(hand as i16).cloned());
        Box::pin(self.try_combat_procs(id, on, hand, inst)).await;
        Box::pin(self.trigger_defensive_procs(id, on, hand)).await;
    }

    /// `Mob::TryCombatProcs`: the weapon in `hand` (an item instance for a client).
    pub(crate) async fn try_combat_procs(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        inst: Option<ItemInstance>,
    ) {
        if !self.attack_allowed(id, on) {
            return;
        }
        if self.has_buff_effect(id, DIVINE_AURA) {
            return;
        }
        let Some(inst) = inst.filter(|i| !i.is_class_bag()) else {
            // no weapon: only buff procs (hand to hand), with `TrySpellProc`'s default hand, the primary (attack.cpp:5014-5022)
            Box::pin(self.try_spell_proc(id, on, SLOT_PRIMARY, None)).await;
            Box::pin(self.try_skill_proc(id, on, SKILL_HAND_TO_HAND, 0, true, hand)).await;
            return;
        };
        let item = inst.item.clone();
        Box::pin(self.try_weapon_proc(id, on, hand, Some(&inst), &item)).await;
        Box::pin(self.try_spell_proc(id, on, hand, Some(&item))).await;
        // Mob::DoAttack: a hit that landed also tries the success skill procs once more (kept)
        let skill = crate::combat::weapon_skill(item.ItemType) as i32;
        Box::pin(self.try_skill_proc(id, on, skill, 0, true, hand)).await;
    }

    /// `Mob::HasDied` (attack.cpp:5724-5733): `GetHP() <= -GetDelayDeath()`. A client has the 11 and the bonuses of
    /// `Client::GetDelayDeath` (a player at -1..-10 is alive), a mob that is gone has died, and an NPC's delay is 0. A client the
    /// death was already made for (`dead`) has died whatever its hit points say. (`p_depop ||` is a guard: an NPC that is going is
    /// gone to every caller, whatever hit points it has left.)
    pub(crate) fn has_died(&self, who: u16) -> bool {
        if let Some(c) = self.entity.clients.get(&who) {
            let worn: i64 = self
                .item_effects(who, 328)
                .iter()
                .map(|e| i64::from(e.0))
                .sum();
            return c.combat.dead || c.combat_hp() <= -c.delay_death(worn);
        }
        self.entity
            .npcs
            .get(&who)
            .is_none_or(|n| n.p_depop || n.current_hp <= 0)
    }

    /// `Mob::TryCombatProcs` for the ranged slot: the bow or the thrown item (`inst`), or, when the last of
    /// a thrown stack is gone by the time it lands, its item data (`last`).
    pub(crate) async fn ranged_combat_procs(
        &mut self,
        id: u16,
        on: u16,
        inst: Option<ItemInstance>,
        last: Option<Arc<ItemData>>,
    ) {
        if !self.attack_allowed(id, on) || self.has_buff_effect(id, DIVINE_AURA) {
            return;
        }
        match (inst, last) {
            (None, Some(d)) => {
                Box::pin(self.try_weapon_proc(id, on, SLOT_RANGE, None, &d)).await;
                Box::pin(self.try_spell_proc(id, on, SLOT_RANGE, Some(&d))).await;
            }
            (Some(i), _) if !i.is_class_bag() => {
                let item = i.item.clone();
                Box::pin(self.try_weapon_proc(id, on, SLOT_RANGE, Some(&i), &item)).await;
                Box::pin(self.try_spell_proc(id, on, SLOT_RANGE, Some(&item))).await;
            }
            // TrySpellProc(nullptr, nullptr, on): the hand is the default one, the primary
            _ => Box::pin(self.try_spell_proc(id, on, SLOT_PRIMARY, None)).await,
        }
    }

    /// Whether a buff on `id` has `effect`. Also asked before a buff walk that needs the formulas'
    /// `Mob` (about 9 KB, with every skill cap): most of the time no buff has the effect.
    pub(crate) fn has_buff_effect(&self, id: u16, effect: i32) -> bool {
        self.entity.mob_ref(id).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| s.formula.effect_id.contains(&effect))
            })
        })
    }

    /// `Mob::TryWeaponProc`: the weapon's own combat proc, then (one per weapon with
    /// `Combat:OneProcPerWeapon`) its augments'; when none fired, a fork's `weapon_proc` hook.
    pub(crate) async fn try_weapon_proc(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        inst: Option<&ItemInstance>,
        weapon: &Arc<ItemData>,
    ) {
        let (fired, chance, level) = self.try_weapon_proc_own(id, on, hand, inst, weapon).await;
        if !fired && self.entity.clients.contains_key(&id) {
            let hooks = self.hooks.clone();
            hooks
                .weapon_proc(self, id, on, hand as u16, chance, level)
                .await;
        }
    }

    /// The weapon's and its augments' procs: whether one fired, the proc chance rolled against and
    /// the proccer's level.
    async fn try_weapon_proc_own(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        inst: Option<&ItemInstance>,
        weapon: &Arc<ItemData>,
    ) -> (bool, f32, i32) {
        let level = self
            .entity
            .clients
            .get(&id)
            .map(|c| i32::from(c.level))
            .or_else(|| self.entity.npcs.get(&id).map(|n| i32::from(n.level)))
            .unwrap_or(0);
        // TryWeaponProc: ProcChanceSPA of the AAs, buffs and worn effects, plus the combat effects of the items
        let (dex, spa) = self.spell_mob(id).map_or((0, 0), |m| {
            let spa = m.aabonuses.proc_chance_spa
                + m.spellbonuses.proc_chance_spa
                + m.itembonuses.proc_chance_spa;
            (m.dex, spa)
        });
        let bonus = spa as f32
            + self.entity.clients.get(&id).map_or(0.0, |c| {
                crate::bonuses::ItemBonuses::calc(c, &self.rules).proc_chance as f32 / 10.0
            });
        let mut chance = self.proc_chances(id, dex, bonus, hand);
        if hand == SLOT_SECONDARY {
            chance /= 2.0;
        }
        let pet = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.pet.as_ref())
            .map(|p| p.owner);
        let too_low = |s: &mut Server| {
            if let Some(owner) = pet {
                if let Some(c) = s.entity.clients.get_mut(&owner) {
                    c.message_string(RED, PROC_PETTOOLOW);
                }
            } else if let Some(c) = s.entity.clients.get_mut(&id) {
                c.message_string(RED, PROC_TOOLOW);
            }
        };
        let mut proced = false;
        let (effect, kind, level2, rate) = (
            { weapon.Proc.Effect },
            weapon.Proc.Type,
            i32::from(weapon.Proc.Level2),
            { weapon.ProcRate },
        );
        if kind == ITEM_EFFECT_COMBAT_PROC && effect > 1 {
            let wpc = chance * (100.0 + rate as f32) / 100.0;
            if self.proc_roll(wpc) {
                if level2 > level {
                    too_low(self);
                } else {
                    Box::pin(self.exec_weapon_proc_item(id, effect as u16, on, inst)).await;
                    proced = true;
                }
            }
        }
        // the augments try regardless of the weapon's proc unless one proc per weapon
        let weapon_fired = proced;
        let one = self.rules.b("Combat:OneProcPerWeapon");
        if !one {
            proced = false;
        }
        if proced {
            return (true, chance, level);
        }
        let Some(inst) = inst else {
            return (weapon_fired, chance, level);
        };
        let mut fired = false;
        for r in 0..6u8 {
            let Some(aug) = inst.augment(r) else { continue };
            let a = aug.item.clone();
            let (effect, kind, level2, rate) =
                ({ a.Proc.Effect }, a.Proc.Type, i32::from(a.Proc.Level2), {
                    a.ProcRate
                });
            if kind == ITEM_EFFECT_COMBAT_PROC && effect > 1 {
                let apc = chance * (100.0 + rate as f32) / 100.0;
                if self.proc_roll(apc) {
                    if level2 > level {
                        too_low(self);
                    } else {
                        Box::pin(self.exec_weapon_proc_item(id, effect as u16, on, Some(aug)))
                            .await;
                        fired = true;
                        if one {
                            break;
                        }
                    }
                }
            }
        }
        (fired || weapon_fired, chance, level)
    }

    /// `Mob::TryCastOnSkillUse` (SE_SkillAttackProc 288): a buff's effect (chance in 1/1000 is its value, the
    /// spell its max value, the skill its limit value) or an AA rank (the rank's spell) casts a spell at the
    /// target after the skill is used.
    pub(crate) async fn try_cast_on_skill_use(&mut self, id: u16, on: u16, skill: i32) {
        let mut tries: Vec<(u16, i32)> = self
            .buff_effects(id, 288)
            .into_iter()
            .filter(|&(_, limit, spell)| limit == skill && spell > 0)
            .map(|(chance, _, spell)| (spell as u16, chance))
            .collect();
        if let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) {
            for (&aa, &(points, _)) in &c.aa.ranks {
                let Some((_, rank)) = z.aa.ability_and_rank(aa, points as i32) else {
                    continue;
                };
                for e in rank.effects.iter().filter(|e| e.effect_id == 288) {
                    if e.limit_value == skill && rank.spell > 0 {
                        tries.push((rank.spell as u16, e.base_value));
                    }
                }
            }
        }
        if tries.is_empty() {
            return;
        }
        // HasDied() (attack.cpp:6189)
        if self.has_died(on) {
            return;
        }
        for (spell, chance) in tries {
            if let Some(entry) = self.spells.get(spell).cloned()
                && entry.formula.valid
                && self.roll_int(1, 1000) <= chance
            {
                // (SkillAttackProc: SpellFinished without isproc)
                Box::pin(self.spell_finished(id, on, &entry)).await;
            }
        }
    }

    /// `Mob::TrySpellProc`: the buff procs (melee, or ranged for the ranged slot), an NPC's innate one and
    /// the AA procs.
    pub(crate) async fn try_spell_proc(
        &mut self,
        id: u16,
        on: u16,
        hand: i32,
        weapon: Option<&Arc<ItemData>>,
    ) {
        // TrySpellProc: SpellProcChance (SE 250) of the buffs, worn effects and AAs
        let (dex, bonus) = self.spell_mob(id).map_or((0, 0), |m| {
            let bonus = m.spellbonuses.spell_proc_chance
                + m.itembonuses.spell_proc_chance
                + m.aabonuses.spell_proc_chance;
            (m.dex, bonus)
        });
        let mut chance = self.proc_chances(id, dex, bonus as f32, hand);
        if hand == SLOT_SECONDARY {
            chance /= 2.0;
        }
        let ranged = hand == SLOT_RANGE;
        let skill = weapon.map_or(SKILL_HAND_TO_HAND, |w| {
            crate::combat::skill_by_item_type(w.ItemType) as i32
        });
        // the ranged slot tries the SE_RangedProc buffs (`Mob::HasRangedProcs`: there are some)
        let (effects, kind): (&[i32], ProcKind) = if ranged {
            (&[RANGED_PROC], ProcKind::Ranged)
        } else {
            (&[ADD_MELEE_PROC, WEAPON_PROC], ProcKind::Melee)
        };
        let is_pet = self.entity.npcs.get(&id).is_some_and(|n| n.is_pet());
        if is_pet && hand != SLOT_PRIMARY {
            // pets only proc spell procs from the primary hand (`IsPet()`, attack.cpp:5158: a swarm pet is none)
            return;
        }
        let innate = self
            .entity
            .npcs
            .get(&id)
            .map(|n| n.innate_procs)
            .unwrap_or_default();
        let mut procs = self.buff_procs(id, effects);
        // Combat:MaxProcs (hard cap MAX_PROCS, 11): the spell proc slots; an applied poison takes one
        let poison = if ranged {
            None
        } else {
            self.entity
                .clients
                .get(&id)
                .and_then(|c| c.poison_proc)
                .or_else(|| self.entity.npcs.get(&id).and_then(|n| n.poison_proc))
        };
        cap_spell_procs(
            &mut procs,
            self.rules.i("Combat:MaxProcs"),
            poison.is_some(),
        );
        // an NPC's list proc: a plain percent chance, no proc chance scaling
        if !ranged
            && let Some((spell, pct)) = innate.melee
            && self.roll_percent(i64::from(pct))
        {
            Box::pin(self.exec_weapon_proc(id, spell, on)).await;
        }
        if ranged && let Some((spell, pct)) = innate.ranged {
            procs.push(SpellProc {
                spell,
                chance: pct,
                base_spell: 0,
                origin: 0,
                reuse: 0,
                skills: None,
                level: -1,
            });
        }
        for p in procs {
            if !Self::passes_skill_limit(&p, skill) || self.proc_limited(id, &p, kind) {
                continue;
            }
            let c = chance * (p.chance as f32 / 100.0);
            if self.proc_roll(c) {
                self.proc_level_override = p.level;
                Box::pin(self.exec_weapon_proc(id, p.spell, on)).await;
                self.proc_level_override = -1;
                self.proc_fired(id, &p, kind);
            }
        }
        // the applied poison goes last, and only off a one handed piercer (`Combat:UseExtendedPoisonProcs`
        // keeps it and rolls its chance, else it fires once for sure and is used up)
        if let Some(pp) = poison
            && weapon.is_some_and(|w| w.ItemType == ITEM_1H_PIERCING)
        {
            let one_shot = !self.rules.b("Combat:UseExtendedPoisonProcs");
            let c = if one_shot {
                1.0
            } else {
                chance * (pp.chance as f32 / 100.0)
            };
            if self.proc_roll(c) {
                Box::pin(self.exec_weapon_proc(id, pp.spell, on)).await;
                // Mob::RemoveProcFromWeapon: a one-shot poison proc is gone once it fires
                if one_shot && let Some(cl) = self.entity.clients.get_mut(&id) {
                    cl.poison_proc = None;
                } else if one_shot && let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.poison_proc = None;
                }
            }
        }
        // the AA procs
        for p in self.aa_procs(id, effects) {
            if !Self::passes_skill_limit(&p, skill) || self.proc_limited(id, &p, kind) {
                continue;
            }
            let c = chance * (p.chance as f32 / 100.0);
            if self.proc_roll(c) && p.spell > 1 {
                self.proc_level_override = p.level;
                Box::pin(self.exec_weapon_proc(id, p.spell, on)).await;
                self.proc_level_override = -1;
                self.proc_fired(id, &p, kind);
            }
        }
        Box::pin(self.try_cast_on_skill_use(id, on, skill)).await;
        // the skill procs of SE_SkillProcAttempt / SE_SkillProcSuccess
        // (the ranged ones are tried in the ranged attacks)
        if !ranged {
            Box::pin(self.try_skill_proc(id, on, skill, 0, false, hand)).await;
            Box::pin(self.try_skill_proc(id, on, skill, 0, true, hand)).await;
        }
    }
}

impl Server {
    /// The tail of `NPC::Attack` after a landed hit: the weapon the NPC holds in `hand` procs, then its
    /// buffs' spell procs.
    pub(crate) async fn npc_hit_procs(&mut self, id: u16, on: u16, hand: i32) {
        let weapon = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.equipment.get(hand as usize).cloned().flatten());
        if let Some(w) = &weapon {
            Box::pin(self.try_weapon_proc(id, on, hand, None, w)).await;
        }
        if self.entity.clients.get(&on).is_some_and(|c| !c.combat.dead)
            || self.entity.npcs.get(&on).is_some_and(|n| n.current_hp > 0)
        {
            Box::pin(self.try_spell_proc(id, on, hand, weapon.as_ref())).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::buffs::Buff;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::Serials;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        // every try procs
        s.rules.set("Combat:AvgProcsPerMinute", "1000000");
        s.rules.set("Combat:AvgDefProcsPerMinute", "1000000");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 1;
        c.level = 30;
        c.max_hp = 500;
        c.set_combat_hp(500);
        let client = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        (s, client, npc)
    }

    /// A detrimental single target spell that hits for `damage`.
    fn nuke(id: u16, damage: i32) -> SpellData {
        let mut n = SpellData::from_row(SpellsNew::default(), id);
        n.formula.effect_id = [254; 12];
        // SE_CurrentHPOnce: direct damage
        n.formula.effect_id[0] = 79;
        n.formula.formula[0] = 100;
        n.formula.base_value[0] = -damage;
        n.formula.target_type = 5;
        n.formula.detrimental = true;
        n.formula.classes = [255; 16];
        n
    }

    fn proc_buff(s: &mut Server, id: u16, spell: u16, effect: i32, proc_spell: i32, limit: i32) {
        let mut b = SpellData::from_row(SpellsNew::default(), spell);
        b.formula.effect_id = [254; 12];
        b.formula.effect_id[0] = effect;
        b.formula.base_value[0] = proc_spell;
        b.formula.formula[0] = 100;
        b.limit_value[0] = limit;
        b.formula.classes = [255; 16];
        b.formula.buff_duration = 50;
        s.spells.insert_for_test(b);
        let buffs = s.buffs_mut(id).unwrap();
        buffs.slots.resize_with(4, || None);
        buffs.slots[0] = Some(Buff {
            row: CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    }

    fn weapon(proc_spell: i32, level2: u8, aug_proc: i32) -> ItemInstance {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7000;
        d.Slots = 0x7f_ffff;
        d.ItemType = 0;
        d.Proc.Effect = proc_spell;
        d.Proc.Type = ITEM_EFFECT_COMBAT_PROC;
        d.Proc.Level2 = level2;
        d.Delay = 20;
        let mut inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        if aug_proc != 0 {
            let mut a: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            a.ID = 7001;
            a.Proc.Effect = aug_proc;
            a.Proc.Type = ITEM_EFFECT_COMBAT_PROC;
            inst.put_augment(
                0,
                ItemInstance::new(Arc::new(a), 0, &mut Serials::default()),
            );
        }
        inst
    }

    /// `Mob::ExecWeaponProc` returns before casting for a silenced proccer (the red SILENCED_STRING), for a target immune to harm from
    /// a client or to a client's damage (mob.cpp:5286-5330).
    #[tokio::test]
    async fn a_weapon_proc_does_not_fire_when_silenced_or_into_an_immune_target() {
        // (silenced, HarmFromClientImmunity, ClientDamageImmunity, hits)
        for (silenced, harm_immune, damage_immune, hits) in [
            (false, false, false, true),
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
        ] {
            let (mut s, client, npc) = world();
            s.spells.insert_for_test(nuke(800, 40));
            s.entity.clients.get_mut(&client).unwrap().buffs.silenced = silenced;
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.ai.special[35] = i32::from(harm_immune);
            n.ai.special[47] = i32::from(damage_immune);
            s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
                .await;
            let hp = s.entity.npcs[&npc].current_hp;
            assert_eq!(
                hp,
                if hits { 960 } else { 1000 },
                "silenced {silenced} harm {harm_immune} damage {damage_immune}"
            );
            let told = s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == 207u32.to_le_bytes()));
            assert_eq!(told, silenced, "SILENCED_STRING");
        }
    }

    /// The other `Mob::ExecWeaponProc` early returns (mob.cpp:5286-5330): a target immune to the damage of a bot (57) or of an NPC (48),
    /// a no-cast pet, and an amnesiac proccer for a discipline (MELEE_SILENCE) while a silenced one still casts a discipline.
    #[tokio::test]
    async fn a_weapon_proc_follows_the_kind_immunities_no_cast_and_amnesia() {
        // (proccer kind, ability on the target, no-cast, amnesiac, silenced, discipline, hits)
        let cases = [
            ("npc", 48, false, false, false, false, false),
            ("npc", 57, false, false, false, false, true),
            ("npc", 0, true, false, false, false, false),
            ("bot", 57, false, false, false, false, false),
            ("bot", 0, false, false, false, false, true),
            ("bot", 48, false, false, false, false, true),
            ("client", 0, false, true, false, true, false),
            ("client", 0, false, true, false, false, true),
            ("client", 0, false, false, true, true, true),
        ];
        for (kind, ability, nocast, amnesiac, silenced, discipline, hits) in cases {
            let (mut s, client, npc) = world();
            let mut spell = nuke(800, 40);
            if discipline {
                spell.formula.mana = 0;
                spell.formula.endurance_cost = 10;
            }
            s.spells.insert_for_test(spell);
            let proccer = match kind {
                "client" => client,
                "bot" => {
                    let row = eq_db_repos::tables::bot_data::BotData {
                        bot_id: 7,
                        owner_id: 1,
                        name: "Botty".into(),
                        race: 1,
                        class_: 1,
                        level: 60,
                        ..Default::default()
                    };
                    let mut b = crate::bot::spawn::bot_from_data(&row, None);
                    b.max_hp = 100;
                    b.current_hp = 100;
                    s.add_bot(b)
                }
                _ => {
                    let mut n =
                        Npc::new(Arc::new(NpcType::default()), 0, [2.0, 1.0, 0.0, 0.0], None);
                    n.max_hp = 100;
                    n.current_hp = 100;
                    let id = s.add_npc(n);
                    if nocast {
                        s.entity.npcs.get_mut(&id).unwrap().pet = Some(crate::pets::PetState {
                            nocast: true,
                            ..crate::pets::PetState::new(
                                client,
                                b"Owner".to_vec(),
                                crate::pets::pet_type::NORMAL,
                                0,
                                0,
                            )
                        });
                    }
                    id
                }
            };
            if ability != 0 {
                s.entity.npcs.get_mut(&npc).unwrap().ai.special[ability] = 1;
            }
            if let Some(m) = s.buffs_mut(proccer) {
                m.amnesiac = amnesiac;
                m.silenced = silenced;
            }
            s.exec_weapon_proc(proccer, 800, npc).await;
            let hp = s.entity.npcs[&npc].current_hp;
            assert_eq!(
                hp,
                if hits { 960 } else { 1000 },
                "{kind} ability {ability} nocast {nocast} amnesiac {amnesiac} silenced {silenced} discipline {discipline}"
            );
        }
    }

    /// The proc chance takes the proccer's DEX (`Mob::GetProcChances`, rule `Combat:ProcDexDivideBy`).
    #[tokio::test]
    async fn the_proc_chance_takes_the_proccers_dex() {
        let (mut s, client, npc) = world();
        s.rules.set("Combat:AdjustProcPerMinute", "false");
        s.rules.set("Combat:BaseProcChance", "0.035");
        s.rules.set("Combat:ProcDexDivideBy", "11000");
        for dex in [0, 200] {
            Arc::make_mut(&mut s.entity.npcs.get_mut(&npc).unwrap().npc_type)
                .combat
                .dexterity = dex;
            let w = weapon(0, 0, 0);
            let (_, chance, _) = s
                .try_weapon_proc_own(npc, client, SLOT_PRIMARY, None, &w.item)
                .await;
            let want = 0.035 + dex as f32 / 11000.0;
            assert!((chance - want).abs() < 1e-6, "DEX {dex}: {chance}");
        }
    }

    /// A weapon combat proc, an augment one when the weapon has none, and a proc that needs a higher level.
    #[tokio::test]
    async fn weapon_and_augment_procs_fire_and_a_low_level_is_told() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 40));
        s.spells.insert_for_test(nuke(801, 70));
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 960, "the weapon proc hit");
        // no proc on the weapon: the augment one
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(0, 0, 801)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 890);
        // a proc for level 31 and up: no hit, "Your will is not sufficient to command this weapon."
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 31, 0)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 890);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == PROC_TOOLOW.to_le_bytes()))
        );
        // chances are real: a proc rate of nothing never procs
        s.rules.set("Combat:AvgProcsPerMinute", "0");
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 890);
    }

    /// The `weapon_proc` hook runs for a client's swing only when neither the weapon nor its augments
    /// procced.
    #[tokio::test]
    async fn weapon_proc_hook_runs_when_nothing_procced() {
        use std::sync::Mutex;
        struct Seen(Mutex<Vec<(u16, u16)>>);
        impl crate::hooks::ZoneHooks for Seen {
            fn weapon_proc<'a>(
                &'a self,
                _z: &'a mut Server,
                _client: u16,
                _target: u16,
                hand: u16,
                chance: f32,
                level: i32,
            ) -> crate::hooks::Fut<'a, ()> {
                assert!(chance > 0.0 && level == 30);
                self.0.lock().unwrap().push((hand, level as u16));
                Box::pin(async {})
            }
        }
        let (mut s, client, npc) = world();
        let seen = Arc::new(Seen(Mutex::new(vec![])));
        s.hooks = seen.clone();
        s.spells.insert_for_test(nuke(800, 40));
        // the weapon procs: no hook
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        assert!(seen.0.lock().unwrap().is_empty());
        // a weapon with no proc: the hook
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(0, 0, 0)))
            .await;
        assert_eq!(seen.0.lock().unwrap().len(), 1);
    }

    /// Spell procs (SE_AddMeleeProc, SE_WeaponProc) of buffs hit the target, a buff chance is 100 plus its
    /// limit value, and a beneficial proc lands on the one who procs.
    #[tokio::test]
    async fn buff_procs_and_beneficial_procs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        proc_buff(&mut s, client, 810, ADD_MELEE_PROC, 800, 0);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975);
        // a limit of -100 never procs
        proc_buff(&mut s, client, 811, WEAPON_PROC, 800, -100);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975);
        // beneficial: the proc heals the one who procs
        let mut heal = nuke(802, 0);
        heal.formula.detrimental = false;
        heal.formula.base_value[0] = 60;
        s.spells.insert_for_test(heal);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .set_combat_hp(400);
        proc_buff(&mut s, client, 812, ADD_MELEE_PROC, 802, 0);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 460);
    }

    /// `Mob::TryCombatProcs` with nothing in the hand (or a bag) tries the spell procs as the primary hand, whatever hand it is: a
    /// pet, which procs from the primary hand only, still procs on its empty off hand round (attack.cpp:5014-5022).
    #[tokio::test]
    async fn an_empty_off_hand_tries_the_spell_procs_as_the_primary_hand() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        let mut pet = Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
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
        proc_buff(&mut s, pet, 810, ADD_MELEE_PROC, 800, 0);
        s.try_combat_procs(pet, npc, SLOT_SECONDARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975);
    }

    /// `Mob::TrySpellProc` skips the off hand for `IsPet()` only (attack.cpp:5158): a client's swarm pet is none, so its off hand procs
    /// where a pet's never does.
    #[tokio::test]
    async fn a_swarm_pets_off_hand_procs_and_a_pets_does_not() {
        let (mut s, client, npc) = world();
        s.rules.set("Combat:AvgProcsPerMinute", "1000");
        s.spells.insert_for_test(nuke(800, 1));
        let mut procs = [0, 0];
        for (i, swarm) in [true, false].into_iter().enumerate() {
            let mut n = Npc::new(
                Arc::new(NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [1.0, 1.0, 0.0, 0.0],
                None,
            );
            if swarm {
                n.swarm = Some(crate::pet_kinds::SwarmInfo {
                    owner: client,
                    owner_bonus: Default::default(),
                    duration: crate::timer::Timer::new(60_000),
                    target: 0,
                });
            }
            n.pet = Some(crate::pets::PetState::new(
                client,
                b"Owner".to_vec(),
                if swarm {
                    crate::pets::pet_type::SWARM
                } else {
                    crate::pets::pet_type::NORMAL
                },
                0,
                0,
            ));
            let id = s.add_npc(n);
            proc_buff(&mut s, id, 810, ADD_MELEE_PROC, 800, 0);
            for _ in 0..40 {
                let before = s.entity.npcs[&npc].current_hp;
                s.try_combat_procs(id, npc, SLOT_SECONDARY, Some(weapon(0, 0, 0)))
                    .await;
                procs[i] += i32::from(s.entity.npcs[&npc].current_hp < before);
            }
        }
        assert!(procs[0] > 0, "a swarm pet's off hand procs");
        assert_eq!(procs[1], 0, "a pet's does not");
    }

    /// Rage of Rallos Zek (spell 21773: SE_ProcChance +10000): a weapon with a modest proc rate procs on every swing
    /// while the buff is up, and not on every swing without it.
    #[tokio::test]
    async fn rage_of_rallos_zek_makes_every_weapon_proc_land() {
        let (mut s, client, npc) = world();
        s.rules.set("Combat:AvgProcsPerMinute", "2");
        s.spells.insert_for_test(nuke(800, 1));
        let hits = async |s: &mut Server| {
            let mut n = 0;
            for _ in 0..40 {
                let before = s.entity.npcs[&npc].current_hp;
                s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
                    .await;
                n += i32::from(s.entity.npcs[&npc].current_hp < before);
            }
            n
        };
        assert!(
            hits(&mut s).await < 40,
            "a plain weapon does not proc on every swing"
        );
        proc_buff(&mut s, client, 21773, 200, 10000, 0);
        s.recalculate_buffs(client);
        assert_eq!(hits(&mut s).await, 40, "Rage: every swing procs");
    }

    /// `Mob::AddProcToWeapon` / `ExecWeaponProc` (`level_override`): a buff's proc casts at the level of the buff's
    /// caster, not the level of the one who procs. Before, a proc granted by a stronger caster's buff cast at the
    /// wearer's own level.
    #[tokio::test]
    async fn a_buff_proc_casts_at_the_level_of_the_buffs_caster() {
        async fn hit(caster_level: u32) -> i64 {
            let (mut s, client, npc) = world();
            let mut n = nuke(800, 25);
            n.formula.formula[0] = 101;
            n.formula.base_value[0] = -100;
            s.spells.insert_for_test(n);
            proc_buff(&mut s, client, 810, ADD_MELEE_PROC, 800, 0);
            s.buffs_mut(client).unwrap().slots[0]
                .as_mut()
                .unwrap()
                .row
                .caster_level = caster_level as _;
            let before = s.entity.npcs[&npc].current_hp;
            s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
            before - s.entity.npcs[&npc].current_hp
        }
        let (low, high) = (hit(10).await, hit(60).await);
        assert!(low > 0 && high > low, "{low} {high}");
    }

    /// `Mob::AddProcToWeapon` / `SpellEffect::AddMeleeProc`: a Shadow Knight's Vampiric Embrace (821) procs
    /// Vampiric Embrace of Shadow (822), any other class 821. Before, a Shadow Knight cast the proc of 821.
    #[tokio::test]
    async fn shadow_knight_vampiric_embrace_procs_its_own_spell() {
        let (mut s, client, _) = world();
        proc_buff(&mut s, client, 900, ADD_MELEE_PROC, 821, 0);
        assert_eq!(s.buff_procs(client, &[ADD_MELEE_PROC])[0].spell, 821);
        s.entity.clients.get_mut(&client).unwrap().class_ = 5;
        assert_eq!(s.buff_procs(client, &[ADD_MELEE_PROC])[0].spell, 822);
    }

    /// A defender SE_DefensiveProc fires at the attacker after its rounds, not when the attacker is far
    /// above the defender (the level gap penalty), not without the buff.
    #[tokio::test]
    async fn defensive_procs_hit_the_attacker() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 33));
        proc_buff(&mut s, client, 820, DEFENSIVE_PROC, 800, 0);
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 967,
            "the defender proc hit the attacker"
        );
        // `Mob::TryDefensiveProc` (attack.cpp:4917) takes the defender's level minus the attacker's: an
        // attacker far above the defender is not penalised. Before, it was.
        s.entity.npcs.get_mut(&npc).unwrap().level = 60;
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 934);
        // a defender far above the attacker: the penalty (10 percent per level over 6) takes it all
        s.entity.npcs.get_mut(&npc).unwrap().level = 1;
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 934);
        // a defender with no proc buff does nothing
        let (mut s, client, npc) = world();
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
    }

    /// `TryDefensiveProc` asks only the attacker, `!on->HasDied() && on->GetHP() > 0` (attack.cpp:4929): a defender that has no hit
    /// points left (the killing blow's) still procs at it, and an attacker with none left is not hit.
    #[tokio::test]
    async fn a_defender_with_no_hit_points_left_still_procs_at_the_attacker() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 33));
        proc_buff(&mut s, client, 820, DEFENSIVE_PROC, 800, 0);
        s.entity.clients.get_mut(&client).unwrap().set_combat_hp(0);
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 967, "the defender at 0");
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 0;
        s.trigger_defensive_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 0, "an attacker that died");
    }

    /// `TryDefensiveProc` asks the attacker `!on->HasDied() && on->GetHP() > 0` (attack.cpp:4929): a player at -5 is no HasDied but has no
    /// hit points above 0, and is not hit by a defensive proc.
    #[tokio::test]
    async fn a_defensive_proc_does_not_hit_an_attacker_with_no_hit_points_left() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 33));
        proc_buff(&mut s, npc, 820, DEFENSIVE_PROC, 800, 0);
        s.entity.clients.get_mut(&client).unwrap().set_combat_hp(-5);
        s.trigger_defensive_procs(client, npc, SLOT_PRIMARY).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), -5, "at -5");
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .set_combat_hp(100);
        s.trigger_defensive_procs(client, npc, SLOT_PRIMARY).await;
        assert!(s.entity.clients[&client].combat_hp() < 100, "at 100");
    }

    /// A landed NPC hit tries the weapon the NPC holds.
    #[tokio::test]
    async fn an_npc_hit_tries_its_weapon_procs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 30));
        let w = weapon(800, 0, 0);
        s.entity.npcs.get_mut(&npc).unwrap().equipment[SLOT_PRIMARY as usize] =
            Some(w.item.clone());
        s.npc_hit_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 470);
    }

    /// A bot is an NPC with a worn weapon: its landed hits try that weapon's proc too (`Bot::Attack` ->
    /// `TryCombatProcs`, bot.cpp:2449), with the proc rate of the weapon's delay in the hand it swung.
    #[tokio::test]
    async fn a_bot_hit_tries_its_weapon_procs() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _client, npc) = world();
        s.spells.insert_for_test(nuke(800, 30));
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Procbot".into(),
            race: 1,
            class_: 1,
            level: 30,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(bot_from_data(&row, None));
        let w = weapon(800, 0, 0);
        s.entity.npcs.get_mut(&bot).unwrap().equipment[SLOT_PRIMARY as usize] =
            Some(w.item.clone());
        let before = s.entity.npcs[&npc].current_hp;
        s.npc_hit_procs(bot, npc, SLOT_PRIMARY).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, before - 30);
        // Bot::SpellOnTarget refuses a detrimental spell on a client or a bot: the proc does not land on a client
        let client = _client;
        s.npc_hit_procs(bot, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
    }

    /// Edit a test buff's spell: more effects, a hit count.
    fn tweak(s: &mut Server, spell: u16, f: impl FnOnce(&mut SpellData)) {
        let mut d = (**s.spells.get(spell).unwrap()).clone();
        f(&mut d);
        s.spells.insert_for_test(d);
    }

    /// Mob::ExecWeaponProc's twin proc: a player's SE_FcTwincast focus (here 100%) casts the proc twice. Before,
    /// a proc was cast once whatever the focus.
    #[tokio::test]
    async fn a_twincast_focus_doubles_a_weapon_proc() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        let full = s.entity.npcs[&npc].current_hp;
        s.exec_weapon_proc_item(client, 800, npc, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, full - 25, "no focus: once");
        proc_buff(&mut s, client, 811, 399, 100, 0);
        s.exec_weapon_proc_item(client, 800, npc, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, full - 75, "twice");
    }

    /// A SE_Proc_Timer_Modifier after the proc effect locks the proc out for its limit value in ms.
    #[tokio::test]
    async fn a_proc_limit_timer_locks_the_proc_out() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        proc_buff(&mut s, client, 810, ADD_MELEE_PROC, 800, 0);
        tweak(&mut s, 810, |d| {
            d.formula.effect_id[1] = PROC_TIMER_MODIFIER;
            d.limit_value[1] = 6000;
        });
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975, "once, then locked");
        crate::timer::set_for_test(10_000 + 6_001);
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 950, "free again");
    }

    /// SE_LimitToSkill after the proc effect: only that weapon skill procs; hand to hand is skill 28.
    #[tokio::test]
    async fn a_skill_limiter_keeps_other_skills_from_procing() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        proc_buff(&mut s, client, 810, ADD_MELEE_PROC, 800, 0);
        tweak(&mut s, 810, |d| {
            d.formula.effect_id[1] = LIMIT_TO_SKILL;
            d.formula.base_value[1] = 3; // piercing
        });
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000, "hand to hand: no");
        tweak(&mut s, 810, |d| {
            d.formula.base_value[1] = SKILL_HAND_TO_HAND
        });
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 975);
    }

    /// A buff with numhits of the offensive proc kind fades after that many procs.
    #[tokio::test]
    /// The proc buff's hit count goes down per proc, the client is told the hits left (`Client::SendBuffNumHitPacket`,
    /// before: nothing), and at none left the buff fades.
    async fn numhits_count_procs_and_the_buff_fades() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        proc_buff(&mut s, client, 810, ADD_MELEE_PROC, 800, 0);
        tweak(&mut s, 810, |d| {
            d.numhits = 2;
            d.numhits_type = NUMHIT_OFFENSIVE_PROCS;
        });
        s.entity.clients.get_mut(&client).unwrap().mob.buffs.slots[0]
            .as_mut()
            .unwrap()
            .row
            .numhits = 2;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        // Client::SendBuffNumHitPacket: one entry with the one hit left
        let update = s.entity.clients[&client]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_BuffCreate)
            .map(|(_, d)| d.clone())
            .expect("the hits left");
        let h: eq_rof2::structs::emu::BuffIcon_Struct = eq_rof2::pod::read(&update).unwrap();
        assert_eq!(({ h.count }, { h.all_buffs }), (1, 0));
        let e: eq_rof2::structs::emu::BuffIconEntry_Struct =
            eq_rof2::pod::read(&update[core::mem::size_of_val(&h)..]).unwrap();
        assert_eq!(({ e.buff_slot }, { e.num_hits }), (0, 1));
        for _ in 0..2 {
            s.try_combat_procs(client, npc, SLOT_PRIMARY, None).await;
        }
        assert_eq!(s.entity.npcs[&npc].current_hp, 950, "two procs, then gone");
        assert!(s.entity.clients[&client].mob.buffs.slots[0].is_none());
    }

    /// The AA procs (SE_AddMeleeProc on an AA rank) fire, with the same limit timer.
    #[test]
    fn aa_rank_effects_become_procs() {
        let effs: Vec<Eff> = vec![(ADD_MELEE_PROC, 800, 20), (PROC_TIMER_MODIFIER, 0, 3000)];
        assert_eq!(limit_timer(&effs, &[ADD_MELEE_PROC]), 3000);
        assert_eq!(skill_limits(&effs, ADD_MELEE_PROC), None);
        let lim: Vec<Eff> = vec![
            (ADD_MELEE_PROC, 800, 0),
            (LIMIT_TO_SKILL, 7, 0),
            (LIMIT_TO_SKILL, 99, 0),
        ];
        assert_eq!(skill_limits(&lim, ADD_MELEE_PROC), Some(vec![7]));
    }

    /// A client's attack tick: the target's defensive proc kills the attacker before its swing. The death
    /// leaves a corpse with the client's entity id (the client has a new one); the tick ends there instead of
    /// stopping the zone at the id that is gone.
    #[tokio::test]
    async fn a_defensive_proc_that_kills_the_attacker_ends_its_attack_tick() {
        let (mut s, client, npc) = world();
        s.zone.as_mut().unwrap().can_combat = true;
        s.rules.set("Character:LeaveNakedCorpses", "true");
        s.spells.insert_for_test(nuke(801, 400));
        s.entity.npcs.get_mut(&npc).unwrap().innate_procs = InnateProcs {
            melee: None,
            ranged: None,
            defensive: Some((801, 200)),
        };
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.name = b"Attacker".to_vec();
            c.character_id = 7;
            c.pp.binds[0].zone_id = 2;
            c.position = [1.0, 5.0, 0.0, 256.0];
            c.set_combat_hp(10);
            c.combat.target = Some(npc);
            c.combat.auto_attack = true;
        }
        s.refresh_client_attack_timers(client);
        let delay = s.entity.clients[&client].combat.timers.primary.at_trigger();
        crate::timer::set_for_test(10_000 + delay + 1);
        s.client_melee_tick(client).await;
        assert!(
            s.entity.corpses.contains_key(&client),
            "the proc killed the attacker: its corpse has the id"
        );
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000, "no swing after it");
    }

    /// An NPC spell list's own melee, ranged and defensive procs, the parent's when it has none.
    #[tokio::test]
    async fn npc_innate_procs_fire() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 25));
        s.spells.insert_for_test(nuke(801, 40));
        s.entity.npcs.get_mut(&npc).unwrap().innate_procs = InnateProcs {
            melee: Some((800, 100)),
            ranged: None,
            defensive: Some((801, 200)),
        };
        s.npc_hit_procs(npc, client, SLOT_PRIMARY).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            475,
            "the attack proc"
        );
        // the NPC being hit: its defensive proc strikes the client
        s.trigger_defensive_procs(client, npc, SLOT_PRIMARY).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 435);
    }

    /// `NPC::Attack` halves a player's pet's swing at a client before it asks whether the swing hit (attack.cpp:2383-2424): the
    /// pet's miss becomes 1 damage, and a hit that did damage tries the procs.
    #[tokio::test]
    async fn a_pets_miss_at_a_client_still_does_one_damage_and_tries_the_procs() {
        let (mut s, client, npc) = world();
        // the pet rolls low to hit and the client high to avoid
        let mut rolls = vec![0.0, 1e9];
        rolls.resize(60, 99.0);
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&rolls));
        s.spells.insert_for_test(nuke(800, 25));
        // the pet of another client
        let mut o = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        o.client_state = ClientState::Connected;
        o.conn_state = ConnState::ClientConnectFinished;
        o.pp.pvp = 1;
        let owner = s.entity.add_client(o);
        s.entity.clients.get_mut(&client).unwrap().pp.pvp = 1;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.innate_procs = InnateProcs {
            melee: Some((800, 100)),
            ranged: None,
            defensive: None,
        };
        n.pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let t = Arc::make_mut(&mut n.npc_type);
        (t.combat.min_damage, t.combat.max_damage) = (20, 40);
        s.melee_swing(npc, client, SLOT_PRIMARY).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500 - 1 - 25);
    }

    /// SE_SkillProcSuccess: a buff names the proc spell, its chance and the skill; the proc lands on the
    /// target when the skill is that one, and the attempt list is not the success list.
    #[tokio::test]
    async fn skill_proc_buffs_proc_on_their_skill_only() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(820, 40));
        let mut base = SpellData::from_row(SpellsNew::default(), 821);
        base.formula.effect_id = [254; 12];
        base.formula.effect_id[0] = 429;
        base.formula.base_value[0] = 820;
        base.formula.effect_id[1] = 428;
        base.formula.base_value[1] = 28;
        base.limit_value[0] = 100;
        s.spells.insert_for_test(base);
        s.buffs_mut(client).unwrap().stats.skill_proc_success = [821, 0, 0, 0];
        s.try_skill_proc(client, npc, 7, 60000, true, SLOT_PRIMARY)
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
        s.try_skill_proc(client, npc, 28, 60000, false, SLOT_PRIMARY)
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
        s.try_skill_proc(client, npc, 28, 60000, true, SLOT_PRIMARY)
            .await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 960);
    }

    /// `Mob::DoSpecialAttackDamage` tries the attacker's skill procs (`TrySkillProc(who, skill, ReuseTime * 1000)`):
    /// a kick with an SE_SkillProcAttempt buff for the kick skill lands its proc. Before, a special attack (kick,
    /// bash, backstab, frenzy, the monk attacks) never tried a skill proc.
    #[tokio::test]
    async fn a_special_attack_tries_the_skill_procs() {
        let (mut s, client, npc) = world();
        // the kick's damage is a roll: a seeded zone makes it the same every run (an unseeded one left the range below
        // with a tail of 949 in about one run in a thousand)
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::StdRandom::seeded(0));
        s.spells.insert_for_test(nuke(820, 40));
        let mut base = SpellData::from_row(SpellsNew::default(), 822);
        base.formula.effect_id = [254; 12];
        base.formula.effect_id[0] = 427;
        base.formula.base_value[0] = 820;
        base.formula.effect_id[1] = 428;
        base.formula.base_value[1] = 30;
        base.limit_value[0] = 100;
        s.spells.insert_for_test(base);
        s.buffs_mut(client).unwrap().stats.skill_proc = [822, 0, 0, 0];
        s.entity.clients.get_mut(&client).unwrap().combat.target = Some(npc);
        // a 60 second reuse: a window of 60000 ms, a certain proc
        s.do_special_attack_damage(client, npc, 30, 1, 0, 0, 60)
            .await;
        let hp = s.entity.npcs[&npc].current_hp;
        assert!((950..=960).contains(&hp), "the kick and its proc: {hp}");
    }

    /// `DoMeleeSkillAttackDmg` tries `TryCastOnSkillUse` with the shown skill: the offense skill (the dummy skill 67 of a script or a spell) is a
    /// Tiger Claw there, so a skill-use cast for the Tiger Claw fires and one for the offense skill does not.
    #[tokio::test]
    async fn an_offense_skill_attack_casts_on_the_use_of_a_tiger_claw() {
        let hp_after = |limit: i32| async move {
            let (mut s, client, npc) = world();
            s.spells.insert_for_test(nuke(820, 40));
            proc_buff(&mut s, client, 830, 288, 1000, limit);
            let mut b: SpellData = (**s.spells.get(830).unwrap()).clone();
            b.formula.max_value[0] = 820;
            s.spells.insert_for_test(b);
            s.entity.clients.get_mut(&client).unwrap().combat.target = Some(npc);
            s.do_melee_skill_attack_dmg(client, npc, 10, 67, 0, 0, false)
                .await;
            s.entity.npcs[&npc].current_hp
        };
        let tiger_claw = hp_after(52).await;
        let offense = hp_after(33).await;
        assert!(tiger_claw <= 960, "the cast landed: {tiger_claw}");
        assert!(offense > 960, "no cast for the offense skill: {offense}");
    }

    /// `Mob::Taunt` (the modern system): a taunt with an SE_SkillProcAttempt buff for the taunt skill lands its
    /// proc over the 5 second taunt window. Before, a taunt never tried a skill proc.
    #[tokio::test]
    async fn a_taunt_tries_the_skill_procs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(820, 40));
        let mut base = SpellData::from_row(SpellsNew::default(), 822);
        base.formula.effect_id = [254; 12];
        base.formula.effect_id[0] = 427;
        base.formula.base_value[0] = 820;
        base.formula.effect_id[1] = 428;
        base.formula.base_value[1] = 73;
        // a proc mod of 100 times: certain over a 5000 ms window
        base.limit_value[0] = 10_000;
        s.spells.insert_for_test(base);
        s.buffs_mut(client).unwrap().stats.skill_proc = [822, 0, 0, 0];
        let before = s.entity.npcs[&npc].current_hp;
        s.taunt(client, npc, true, 0, true, 0).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            before - 40,
            "the taunt's proc"
        );
    }

    /// `Mob::TriggerDefensiveProcs`: a swing the defender blocked tries the defender's skill procs for Block
    /// against the attacker; a swing that landed does not. Before, block, parry, riposte and dodge never tried
    /// a skill proc.
    #[tokio::test]
    async fn a_blocked_swing_tries_the_defenders_skill_procs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(820, 40));
        let mut base = SpellData::from_row(SpellsNew::default(), 822);
        base.formula.effect_id = [254; 12];
        base.formula.effect_id[0] = 427;
        base.formula.base_value[0] = 820;
        base.formula.effect_id[1] = 428;
        base.formula.base_value[1] = 11;
        // a proc mod of 100 times: certain at any weapon speed
        base.limit_value[0] = 10_000;
        s.spells.insert_for_test(base);
        s.buffs_mut(client).unwrap().stats.skill_proc = [822, 0, 0, 0];
        let before = s.entity.npcs[&npc].current_hp;
        s.defensive_skill_procs(npc, client, SLOT_PRIMARY, 5).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, before, "a landed hit");
        s.defensive_skill_procs(npc, client, SLOT_PRIMARY, -1).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            before - 40,
            "the block's proc"
        );
    }

    /// EVENT_WEAPON_PROC of the weapon's item script: the target and the proc's spell; a non-zero answer
    /// stops the proc.
    #[tokio::test]
    async fn the_weapon_proc_event_can_stop_the_proc() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(nuke(800, 30));
        s.spells.records = 1000;
        let dir = crate::quest_events_raised::scripts(
            &mut s,
            &[(
                "global/items/7000.lua",
                "function event_weapon_proc(e)\n\
                   e.owner:SetEntityVariable('proc', e.target:GetID() .. ':' .. e.spell:ID())\n\
                   if e.owner:GetEntityVariable('block') == '1' then return 1 end\n\
                   return 0\n\
                 end\n",
            )],
        );
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        s.quest_flush().await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 970,
            "the answer 0 lets it land"
        );
        assert_eq!(
            crate::quest_events_raised::var(&s, client, "proc"),
            Some(format!("{npc}:800"))
        );
        s.quest_prox
            .npc_vars
            .insert((client, "block".into()), "1".into());
        s.try_combat_procs(client, npc, SLOT_PRIMARY, Some(weapon(800, 0, 0)))
            .await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 970,
            "a non-zero answer stops it"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
