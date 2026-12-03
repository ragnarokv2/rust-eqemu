//! Spell modifiers that ride on buffs and worn items: runes (Mob::RuneAbsorb), damage shields
//! (Mob::DamageShield) and the item focus effects (Mob::GetFocusEffect / CalcFocusEffect).
//!
//! Runes: a buff with SE_Rune (55) absorbs melee damage and one with SE_AbsorbMagicAtt (78) absorbs spell
//! damage, in slot order, until its value is used up; the emptied buff fades. Damage shields: SE_DamageShield
//! (59, a negative base value) and the worn items' damage shield hurt whoever hits the wearer in melee.
//! Focus effects: the worn items' focus spells (`Focus.Effect`) improve a cast: SE_ImprovedDamage (124, 461),
//! SE_ImprovedHeal (125), SE_IncreaseSpellHaste (127, cast time), SE_IncreaseSpellDuration (128),
//! SE_IncreaseRange (129) and SE_ReduceManaCost (132), restricted by the limit effects 134-144; the best item
//! wins (the most negative for a reduction).
//!
//! Not ported: see PORTING_STATUS (slice 3). Entity ids: nothing here holds one (buffs keep their caster as before).

use eq_formulas::Mob;
use eq_formulas::spells::focus;

use crate::Server;
use crate::buffs::Buff;
use crate::combat::FormulaRandom;
use crate::item_data::ItemDataExt;
use crate::spell_data::SpellData;

const RUNE: i32 = 55;
const MITIGATE_SPELL: i32 = 161;
const MITIGATE_MELEE: i32 = 162;
const NEGATE_ATTACKS: i32 = 163;
const MANA_ABSORB_PERCENT_DAMAGE: i32 = 329;
const ENDURANCE_ABSORB_PCT_DAMAGE: i32 = 521;
/// `NumHit::IncomingDamage`, `NumHit::IncomingHitSuccess`
pub(crate) const NUMHIT_INCOMING_DAMAGE: i32 = 8;
pub(crate) const NUMHIT_INCOMING_HIT_SUCCESS: i32 = 6;
/// `NumHit::IncomingHitAttempts`, `OutgoingHitAttempts`: melee swings, hit or miss
pub(crate) const NUMHIT_INCOMING_HIT_ATTEMPTS: i32 = 1;
pub(crate) const NUMHIT_OUTGOING_HIT_ATTEMPTS: i32 = 2;
/// `NumHit::IncomingSpells`, `OutgoingSpells`: detrimental spells, landed or resisted
const NUMHIT_INCOMING_SPELLS: i32 = 3;
const NUMHIT_OUTGOING_SPELLS: i32 = 4;
/// `NumHit::OutgoingHitSuccess`: a melee hit that does damage
pub(crate) const NUMHIT_OUTGOING_HIT_SUCCESS: i32 = 5;
const MITIGATE_DOT: i32 = 450;
const MELEE_THRESHOLD_GUARD: i32 = 451;
const SPELL_THRESHOLD_GUARD: i32 = 452;
/// `DMG_RUNE`: the damage shown for a hit a rune took whole
const DMG_RUNE: i64 = -6;
const DAMAGE_SHIELD: i32 = 59;
const REVERSE_DS: i32 = 121;
const SPELL_DAMAGE_SHIELD: i32 = 157;
const DS_MITIGATION_AMOUNT: i32 = 467;
const DS_MITIGATION_PERCENT: i32 = 468;
/// Chat::DamageShield
const DAMAGE_SHIELD_COLOR: u32 = 329;
/// OTHER_HIT_NONMELEE
const OTHER_HIT_NONMELEE: u32 = 434;
const ABSORB_MAGIC: i32 = 78;

const IMPROVED_DAMAGE: i32 = 124;
const IMPROVED_HEAL: i32 = 125;
const SPELL_HATE_MOD: i32 = 130;
const INCREASE_SPELL_HASTE: i32 = 127;
const INCREASE_SPELL_DURATION: i32 = 128;
const INCREASE_RANGE: i32 = 129;
const REDUCE_MANA_COST: i32 = 132;
const IMPROVED_DAMAGE2: i32 = 461;
const FF_OVERRIDE_NOT_FOCUSABLE: i32 = 460;
/// Chat::FocusEffect
const FOCUS_EFFECT_COLOR: u32 = 333;

/// What a hit is, for `reduce_damage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageKind {
    Melee,
    /// a direct spell (and a damage shield)
    Spell,
    /// a DoT tick
    Dot,
}

#[derive(Clone, Copy)]
enum RuneKind {
    Melee,
    Magic,
}

/// A buff that a mitigation bonus names (`spellbonuses.Mitigate*Rune`, the threshold guards ...).
#[derive(Clone, Copy, Debug)]
struct Mitigation {
    slot: usize,
    percent: i64,
    /// the effect's limit value: the most one hit gives up (threshold guards: the smallest hit it works on)
    per_hit: i64,
    /// the effect's max value: what the rune holds
    pool: i64,
}

/// The kinds of focus a cast asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusKind {
    /// `focusImprovedDamage` (124)
    Damage,
    /// `focusImprovedDamage2` (461): added to the first
    Damage2,
    /// `focusFcDamagePctCrit` (302): a percent that a critical multiplies
    DamagePctCrit,
    /// `focusFcAmplifyMod` (507) and `focusFcAmplifyAmt` (508): damage and healing alike
    AmplifyMod,
    AmplifyAmt,
    /// `focusFcDamageAmt` (286), `focusFcDamageAmt2` (462), `focusFcDamageAmtCrit` (303): flat damage
    DamageAmt,
    DamageAmt2,
    DamageAmtCrit,
    /// `focusFcHealAmt` (392) after the critical, `focusFcHealAmtCrit` (396) before it
    HealAmt,
    HealAmtCrit,
    /// The focuses of the mob a spell lands on. `focusSpellVulnerability` (296) and
    /// `focusFcSpellDamagePctIncomingPC` (483): percent more damage taken
    Vulnerability,
    DamagePctIncomingPc,
    /// `focusFcDamageAmtIncoming` (297), `focusFcSpellDamageAmtIncomingPC` (484): flat damage taken
    DamageAmtIncoming,
    DamageAmtIncomingPc,
    /// `focusFcHealPctIncoming` (393), `focusFcHealPctCritIncoming` (395), `focusFcHealAmtIncoming` (394)
    HealPctIncoming,
    HealPctCritIncoming,
    HealAmtIncoming,
    Heal,
    Haste,
    /// `focusFcCastTimeMod2` (500): a cast time percent beyond the cap of the haste focus;
    /// `focusFcCastTimeAmt` (501): milliseconds off the cast time
    CastTimeMod2,
    CastTimeAmt,
    Duration,
    /// `focusSpellDurByTic` (287): ticks added to a buff
    DurByTic,
    /// `focusResistRate` (126): the caster's spells are harder to resist;
    /// `focusFcResistIncoming` (510): of the mob a spell lands on
    ResistRate,
    ResistIncoming,
    /// `focusFcBaseEffects` (413): a percent more of the instant effects
    BaseEffects,
    /// `focusReagentCost` (131): the chance that a cast keeps its reagents
    ReagentCost,
    Range,
    ManaCost,
    /// `focusSpellHateMod`
    Hate,
    /// `focusTwincast`: the chance of a second cast
    Twincast,
    /// `focusTriggerOnCast`: the spell a cast sets off (the value), after a roll of the chance
    TriggerOnCast,
    /// `focusSympatheticProc`: not 0 for a focus that may proc on this cast
    SympatheticProc,
}

impl FocusKind {
    fn effects(self) -> &'static [i32] {
        match self {
            FocusKind::Damage => &[IMPROVED_DAMAGE],
            FocusKind::Damage2 => &[IMPROVED_DAMAGE2],
            FocusKind::DamagePctCrit => &[302],
            FocusKind::AmplifyMod => &[507],
            FocusKind::AmplifyAmt => &[508],
            FocusKind::DamageAmt => &[286],
            FocusKind::DamageAmt2 => &[462],
            FocusKind::DamageAmtCrit => &[303],
            FocusKind::HealAmt => &[392],
            FocusKind::HealAmtCrit => &[396],
            FocusKind::Vulnerability => &[296],
            FocusKind::DamagePctIncomingPc => &[483],
            FocusKind::DamageAmtIncoming => &[297],
            FocusKind::DamageAmtIncomingPc => &[484],
            FocusKind::HealPctIncoming => &[393],
            FocusKind::HealPctCritIncoming => &[395],
            FocusKind::HealAmtIncoming => &[394],
            FocusKind::Heal => &[IMPROVED_HEAL],
            FocusKind::Haste => &[INCREASE_SPELL_HASTE],
            FocusKind::CastTimeMod2 => &[500],
            FocusKind::CastTimeAmt => &[501],
            FocusKind::DurByTic => &[287],
            FocusKind::ResistRate => &[126],
            FocusKind::ResistIncoming => &[510],
            FocusKind::BaseEffects => &[413],
            FocusKind::ReagentCost => &[131],
            FocusKind::Duration => &[INCREASE_SPELL_DURATION],
            FocusKind::Range => &[INCREASE_RANGE],
            FocusKind::ManaCost => &[REDUCE_MANA_COST],
            FocusKind::Hate => &[SPELL_HATE_MOD],
            FocusKind::Twincast => &[FC_TWINCAST],
            FocusKind::TriggerOnCast => &[TRIGGER_ON_CAST],
            FocusKind::SympatheticProc => &[crate::spell_cast_procs::SE_SYMPATHETIC_PROC],
        }
    }

    /// `CanFocusUseRandomEffectivenessByType`
    fn random_effectiveness(self) -> bool {
        matches!(
            self,
            FocusKind::Damage
                | FocusKind::Damage2
                | FocusKind::DamagePctCrit
                | FocusKind::Heal
                | FocusKind::ManaCost
                | FocusKind::Hate
                | FocusKind::ResistRate
                | FocusKind::ReagentCost
                | FocusKind::Vulnerability
                | FocusKind::DamagePctIncomingPc
                | FocusKind::HealPctIncoming
                | FocusKind::HealPctCritIncoming
        )
    }

    /// The eqstr of the "your item ..." message (`Mob::GetFocusEffect`); `used` = the focus gave something.
    fn message(self, used: bool) -> u32 {
        match self {
            FocusKind::Haste => 12444,
            FocusKind::ManaCost => 1230,
            FocusKind::Duration => 1236,
            FocusKind::Damage | FocusKind::Damage2 if used => 1235,
            FocusKind::Damage | FocusKind::Damage2 => 1234,
            FocusKind::Range => 1231,
            FocusKind::Heal if used => 1232,
            FocusKind::Heal => 1233,
            // GLOWS_BLUE ("GLOWS_RED for increasing hate")
            FocusKind::Hate => 9074,
            // BEGINS_TO_SHINE
            FocusKind::ReagentCost => 1238,
            // BEGINS_TO_GLOW: "this is really just clicky message"
            _ => 422,
        }
    }
}

/// A focus spell and the name of the item it comes from (None: a buff).
type Focus = (u16, Option<Vec<u8>>);

/// One effect slot of a focus spell or an AA rank: effect id, base value, limit value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusEff {
    pub id: i32,
    pub base: i32,
    pub limit: i32,
}

/// The effects of a spell as focus effects.
pub fn spell_effs(s: &SpellData) -> Vec<FocusEff> {
    (0..s.formula.effect_id.len())
        .map(|i| FocusEff {
            id: s.formula.effect_id[i],
            base: s.formula.base_value[i],
            limit: s.limit_value[i],
        })
        .collect()
}

/// Who the focus is for: the caster's class / race and the level the target spell has for that class.
#[derive(Clone, Copy, Debug)]
pub struct FocusWho {
    /// the target spell's level for the caster's class (255 = no such level); None = an NPC (no level limits)
    pub level: Option<i32>,
    pub class: u8,
    pub race: u16,
    /// `spell_level <= Character:MaxLevel || !Character:ItemCastsUseFocus`: a level over the focus's
    /// cap reduces it
    pub level_cap_applies: bool,
}

const FC_TWINCAST: i32 = 399;
const TRIGGER_ON_CAST: i32 = 339;
/// a spell with this effect is never twincast
const TWINCAST_BLOCKER: i32 = 39;
const LIMIT_MANA_MIN: i32 = 348;
const LIMIT_SPELL_GROUP: i32 = 385;
const LIMIT_MANA_MAX: i32 = 391;
const LIMIT_CLASS: i32 = 411;
const LIMIT_RACE: i32 = 412;
const LIMIT_CASTING_SKILL: i32 = 414;

/// Corresponds to `Mob::PassLimitClass`: the class bit of the limit (a Bard is bit 8 here, 7 on items).
fn pass_limit_class(classes: i32, class: u8) -> bool {
    if class > 16 {
        return false;
    }
    let want = u32::from(class) + 1;
    let mut c = classes as u32;
    for current in 1..=16u32 {
        if c % 2 == 1 && current == want {
            return true;
        }
        c >>= 1;
    }
    false
}

/// The limit effects of a focus (CalcFocusEffect's switch, before the value): `Some(level modifier in
/// percent)` when `target` is allowed, None when a limit fails. `effs` are the effects of the focus spell
/// (or one AA rank); the include limits (resist, target, effect, spell, group, skill) pass when any of
/// one kind matches, the exclude limits (a negative value) fail on a match.
pub fn focus_limits(effs: &[FocusEff], target: &SpellData, who: &FocusWho) -> Option<i32> {
    let t = &target.formula;
    // include limits of one kind: (exists, found)
    let mut inc = [(false, false); 6];
    let mut level_modifier = 100;
    let instant = t.buff_duration == 0;
    for e in effs {
        let base = e.base;
        let mut include = |slot: usize, hit: bool| {
            inc[slot].0 = true;
            inc[slot].1 |= hit;
        };
        match e.id {
            134 => {
                if let Some(level) = who.level {
                    let diff = level - base;
                    if diff > 0 && who.level_cap_applies {
                        if e.limit > 0 {
                            level_modifier -= e.limit * diff;
                            if level_modifier < 1 {
                                return None;
                            }
                        } else {
                            return None;
                        }
                    }
                }
            }
            135 => {
                if base > 0 {
                    include(0, t.resist_type == base);
                } else if t.resist_type == -base {
                    return None;
                }
            }
            136 => {
                if base > 0 {
                    include(1, t.target_type == base);
                } else if t.target_type == -base {
                    return None;
                }
            }
            137 => {
                let has = |x: i32| t.effect_id.contains(&x);
                if base > 0 {
                    include(2, has(base));
                } else if has(-base) {
                    return None;
                }
            }
            138 => {
                // 0 = detrimental only, 1 = beneficial only
                if (base == 0) != t.detrimental {
                    return None;
                }
            }
            139 => {
                if base > 0 {
                    include(3, i32::from(target.id) == base);
                } else if i32::from(target.id) == -base {
                    return None;
                }
            }
            140 if i64::from(t.buff_duration) < i64::from(base) => return None,
            141 => {
                // 0 = not on instant spells, 1 = only on instant spells
                if (base == 1) != instant {
                    return None;
                }
            }
            142 if who.level.is_some_and(|level| level < base) => return None,
            143 if i64::from(t.cast_time) < i64::from(base) => return None,
            144 if i64::from(t.cast_time) > i64::from(base) => return None,
            LIMIT_MANA_MIN if t.mana < base => return None,
            LIMIT_MANA_MAX if t.mana > base => return None,
            LIMIT_SPELL_GROUP => {
                if base < 0 {
                    if -base == target.spell_group {
                        return None;
                    }
                } else {
                    include(4, base == target.spell_group);
                }
            }
            LIMIT_CASTING_SKILL => {
                if base < 0 {
                    if -base == t.skill {
                        return None;
                    }
                } else {
                    include(5, base == t.skill);
                }
            }
            LIMIT_CLASS if !pass_limit_class(base, who.class) => return None,
            LIMIT_RACE if base != i32::from(who.race) => return None,
            _ => {}
        }
    }
    if inc.iter().any(|&(exists, found)| exists && !found) {
        return None;
    }
    Some(level_modifier)
}

/// Do the limit effects (134-144 ...) of a focus spell allow `target`? `level` is the caster's level of the
/// target spell.
pub fn focus_allows(focus: &SpellData, target: &SpellData, level: i32) -> bool {
    let who = FocusWho {
        level: Some(level),
        class: 0,
        race: 0,
        level_cap_applies: true,
    };
    // class / race limits need the caster: tests of the other limits pass none
    let effs: Vec<FocusEff> = spell_effs(focus)
        .into_iter()
        .filter(|e| e.id != LIMIT_CLASS && e.id != LIMIT_RACE)
        .collect();
    focus_limits(&effs, target, &who).is_some()
}

/// `GetFocusRandomEffectivenessValue`: the best focus takes the limit (or the base), others roll.
fn random_effectiveness_value(
    base: i32,
    limit: i32,
    best_focus: bool,
    rng: impl FnOnce(i32, i32) -> i32,
) -> i32 {
    if best_focus {
        return if limit != 0 { limit } else { base };
    }
    if limit == 0 || base == limit {
        return base;
    }
    rng(base, limit)
}

/// Where a mob's focus effects come from (`Server::focus_sources`).
pub(crate) struct FocusSources {
    pub who: FocusWho,
    /// the focus spells of worn items and their augments: the spell, the worn item's name, and the
    /// proc rate of the item (or augment) that has it
    pub items: Vec<(u16, Vec<u8>, i32)>,
    /// the buffs: slot and spell
    pub buffs: Vec<(usize, u16)>,
    /// the effects of each AA rank
    pub aa: Vec<Vec<FocusEff>>,
}

fn buff_spells(buffs: &crate::buffs::Buffs) -> Vec<(usize, u16)> {
    buffs
        .slots
        .iter()
        .enumerate()
        .filter_map(|(slot, b)| b.as_ref().map(|b| (slot, b.row.spell_id)))
        .filter(|&(_, id)| id > 1)
        .collect()
}

impl Server {
    /// One random int from the zone's generator (0 base without a zone).
    fn focus_rng(&mut self, lo: i32, hi: i32) -> i32 {
        self.zone
            .as_mut()
            .map_or(lo, |z| z.spawns.random.int(lo, hi))
    }

    /// `CalcFocusEffect` / `CalcAAFocus` for the effects of one focus: its value for `kind` when the
    /// limits pass.
    pub(crate) fn calc_focus(
        &mut self,
        kind: FocusKind,
        effs: &[FocusEff],
        target: &SpellData,
        who: &FocusWho,
        best_focus: bool,
        aa: bool,
    ) -> i32 {
        if target.not_focusable && !effs.iter().any(|e| e.id == FF_OVERRIDE_NOT_FOCUSABLE) {
            return 0;
        }
        if kind == FocusKind::Twincast && target.formula.effect_id.contains(&TWINCAST_BLOCKER) {
            return 0;
        }
        let Some(level_modifier) = focus_limits(effs, target, who) else {
            return 0;
        };
        let mut value = 0i32;
        for e in effs {
            if !kind.effects().contains(&e.id) {
                continue;
            }
            match kind {
                // CalcAAFocus: the largest bonus, or the largest cut once one is found
                FocusKind::Hate if aa => {
                    if value == 0 || (value > 0 && e.base > value) || (value < 0 && e.base < value)
                    {
                        value = e.base;
                    }
                }
                FocusKind::Damage
                | FocusKind::Damage2
                | FocusKind::Heal
                | FocusKind::ManaCost
                | FocusKind::Hate
                    if !aa =>
                {
                    // Spells:UseClassicSpellFocus (default off) rolls 1..base instead
                    value = if self.rules.b("Spells:UseClassicSpellFocus") {
                        if best_focus {
                            e.base
                        } else {
                            self.focus_rng(1, e.base)
                        }
                    } else {
                        random_effectiveness_value(e.base, e.limit, best_focus, |a, b| {
                            self.focus_rng(a, b)
                        })
                    };
                }
                // the percents of the mob a spell lands on roll between base and limit
                FocusKind::Vulnerability
                | FocusKind::DamagePctIncomingPc
                | FocusKind::HealPctIncoming
                | FocusKind::HealPctCritIncoming
                | FocusKind::ResistRate
                    if !aa =>
                {
                    value = random_effectiveness_value(e.base, e.limit, best_focus, |a, b| {
                        self.focus_rng(a, b)
                    });
                }
                FocusKind::ReagentCost if !aa && !self.rules.b("Spells:UseClassicSpellFocus") => {
                    value = random_effectiveness_value(e.base, e.limit, best_focus, |a, b| {
                        self.focus_rng(a, b)
                    });
                }
                // the last one of the focus wins
                FocusKind::BaseEffects
                | FocusKind::ManaCost
                | FocusKind::Twincast
                | FocusKind::DamagePctCrit
                | FocusKind::AmplifyAmt
                | FocusKind::DamageAmt
                | FocusKind::DamageAmt2
                | FocusKind::DamageAmtCrit
                | FocusKind::HealAmt
                | FocusKind::HealAmtCrit
                | FocusKind::Vulnerability
                | FocusKind::DamagePctIncomingPc
                | FocusKind::DamageAmtIncoming
                | FocusKind::DamageAmtIncomingPc
                | FocusKind::HealPctIncoming
                | FocusKind::HealPctCritIncoming
                | FocusKind::HealAmtIncoming => value = e.base,
                FocusKind::TriggerOnCast => {
                    if self.roll(e.base) {
                        value = e.limit;
                    } else if aa {
                        // CalcAAFocus: a failed roll is a failed limit
                        return 0;
                    } else {
                        value = 0;
                    }
                }
                // upstream's value is the focus itself (a spell's) or the proc (an AA rank's)
                FocusKind::SympatheticProc => value = e.limit,
                _ => {
                    if e.base > value {
                        value = e.base;
                    }
                }
            }
        }
        (i64::from(value) * i64::from(level_modifier) / 100) as i32
    }

    /// Where a mob's focus effects come from, for a cast of `spell`: a client's worn items, buffs and
    /// AA ranks; an NPC's buffs.
    pub(crate) fn focus_sources(&self, caster: u16, spell: &SpellData) -> Option<FocusSources> {
        let Some(c) = self.entity.clients.get(&caster) else {
            let n = self.entity.npcs.get(&caster)?;
            return Some(FocusSources {
                who: FocusWho {
                    level: None,
                    class: n.class_,
                    race: n.race,
                    level_cap_applies: true,
                },
                items: vec![],
                buffs: buff_spells(&n.buffs),
                aa: vec![],
            });
        };
        let class = c.class_;
        let level = usize::from(class)
            .checked_sub(1)
            .and_then(|i| spell.formula.classes.get(i))
            .map_or(255, |&l| i32::from(l));
        let who = FocusWho {
            level: Some(level),
            class,
            race: c.race,
            level_cap_applies: level <= self.rules.i("Character:MaxLevel")
                || !self.rules.b("Character:ItemCastsUseFocus"),
        };
        // the worn items' focus spells (and those of their augments), with the item's name
        let mut items: Vec<(u16, Vec<u8>, i32)> = vec![];
        if !self.rules.b("Items:DisableSpellFocusEffects") {
            for inst in c.items.inv.worn.values() {
                let name = inst.item.name().into_bytes();
                let id = { inst.item.Focus.Effect };
                if id > 1 {
                    items.push((id as u16, name.clone(), { inst.item.ProcRate }));
                }
                for i in 0..6u8 {
                    if let Some(a) = inst.augment(i) {
                        let id = { a.item.Focus.Effect };
                        if id > 1 {
                            items.push((id as u16, name.clone(), { a.item.ProcRate }));
                        }
                    }
                }
            }
        }
        let aa: Vec<Vec<FocusEff>> = match self.zone.as_ref().map(|z| z.aa.clone()) {
            Some(data) => {
                c.aa.ranks
                    .iter()
                    .filter_map(|(&id, &(points, _))| data.ability_and_rank(id, points as i32))
                    .filter(|(_, r)| !r.effects.is_empty())
                    .map(|(_, r)| {
                        r.effects
                            .iter()
                            .map(|e| FocusEff {
                                id: e.effect_id,
                                base: e.base_value,
                                limit: e.limit_value,
                            })
                            .collect()
                    })
                    .collect()
            }
            None => vec![],
        };
        Some(FocusSources {
            who,
            items,
            buffs: buff_spells(&c.buffs),
            aa,
        })
    }

    /// One counted hit of the buff in `slot` (the body of `Mob::CheckNumHitsRemaining`): a buff that
    /// counts hits loses one, fades at none left (the spells of its fade are cast) and else shows a
    /// client its new count (`Client::SendBuffNumHitPacket`).
    pub(crate) fn focus_buff_hit(&mut self, id: u16, slot: usize) {
        let mut left = None;
        if let Some(buffs) = self.buffs_mut(id)
            && let Some(Some(b)) = buffs.slots.get_mut(slot)
            && b.row.numhits > 0
        {
            b.row.numhits -= 1;
            left = Some(b.row.numhits);
            buffs.mark_dirty();
        }
        match left {
            Some(0) => self.fade_depleted_buff(id, slot, true),
            Some(_) => self.send_buff_numhits(id, slot),
            None => {}
        }
    }

    /// Mob::GetFocusEffect for a client: the best value of `kind` over the worn items and their
    /// augments (the item that gave it is named in a message), the caster's buffs and its AAs, added
    /// up. A bard song takes only the duration focus.
    pub(crate) fn focus_effect(&mut self, caster: u16, kind: FocusKind, spell: &SpellData) -> i32 {
        self.focus_effect_from(caster, kind, spell, true)
    }

    /// `focus_effect` for a buff tick (`from_buff_tic`), or for a value that is only looked at: the
    /// buff that gives the focus does not count a hit.
    pub(crate) fn focus_effect_uncounted(
        &mut self,
        caster: u16,
        kind: FocusKind,
        spell: &SpellData,
    ) -> i32 {
        self.focus_effect_from(caster, kind, spell, false)
    }

    /// The buff that gives a cast of `spell` the most of `kind` counts a hit: for the focuses read
    /// through `spell_mob_for`, at the point where upstream asks for them.
    pub(crate) fn count_focus_hit(&mut self, caster: u16, kind: FocusKind, spell: &SpellData) {
        if (crate::bard::is_bard_song(spell) && kind != FocusKind::Duration)
            || !self
                .entity
                .mob_ref(caster)
                .is_some_and(|m| m.buffs.slots.iter().flatten().any(|b| b.row.numhits > 0))
        {
            return;
        }
        let Some(src) = self.focus_sources(caster, spell) else {
            return;
        };
        let mut best: Option<(usize, i32)> = None;
        for &(slot, id) in &src.buffs {
            let Some(fs) = self.spells.get(id).cloned() else {
                continue;
            };
            let v = self.calc_focus(kind, &spell_effs(&fs), spell, &src.who, true, false);
            let real = best.map_or(0, |b| b.1);
            if (v > 0 && real >= 0 && v > real) || (v < 0 && v < real) {
                best = Some((slot, v));
            }
        }
        if let Some((slot, _)) = best {
            self.focus_buff_hit(caster, slot);
        }
    }

    fn focus_effect_from(
        &mut self,
        caster: u16,
        kind: FocusKind,
        spell: &SpellData,
        count: bool,
    ) -> i32 {
        match self.focus_sources_of(caster, spell) {
            Some(src) => self.focus_from(caster, &src, kind, spell, count),
            None => 0,
        }
    }

    /// `focus_sources` for a mob that can have a focus at all: a client, or an NPC with buffs
    /// (NPC::GetFocusEffect; its items give none: `Spells:NPC_UseFocusFromItems` is not ported).
    pub(crate) fn focus_sources_of(&self, who: u16, spell: &SpellData) -> Option<FocusSources> {
        if let Some(n) = self.entity.npcs.get(&who)
            && (!n.buffs.slots.iter().any(Option::is_some)
                || !self.rules.b("Spells:NPC_UseFocusFromSpells"))
        {
            return None;
        }
        self.focus_sources(who, spell)
    }

    /// Mob::GetFocusEffect over sources that were gathered before (several kinds are asked for one
    /// spell): `count` = the buff that gives the focus counts a hit.
    pub(crate) fn focus_from(
        &mut self,
        caster: u16,
        src: &FocusSources,
        kind: FocusKind,
        spell: &SpellData,
        count: bool,
    ) -> i32 {
        if crate::bard::is_bard_song(spell) && kind != FocusKind::Duration {
            return 0;
        }
        let who = src.who;
        // LiveLikeFocusEffects: the best focus is picked without rolling, then rolled once
        let rand_effectiveness =
            self.rules.b("Spells:LiveLikeFocusEffects") && kind.random_effectiveness();

        let pick = |s: &mut Server, foci: &[Focus]| -> (i32, Option<Focus>) {
            let mut real = 0i32;
            let mut used: Option<Focus> = None;
            for (id, name) in foci {
                let Some(fs) = s.spells.get(*id).cloned() else {
                    continue;
                };
                let v = s.calc_focus(
                    kind,
                    &spell_effs(&fs),
                    spell,
                    &who,
                    rand_effectiveness,
                    false,
                );
                if (v > 0 && real >= 0 && v > real) || (v < 0 && v < real) {
                    real = v;
                    used = Some((*id, name.clone()));
                }
            }
            if rand_effectiveness
                && real != 0
                && let Some((id, _)) = &used
                && let Some(fs) = s.spells.get(*id).cloned()
            {
                real = s.calc_focus(kind, &spell_effs(&fs), spell, &who, false, false);
            }
            (real, used)
        };
        let items: Vec<Focus> = src
            .items
            .iter()
            .map(|(i, n, _)| (*i, Some(n.clone())))
            .collect();
        let (total_items, used_item) = pick(self, &items);
        // a buff that an earlier focus of the same sources used up is gone
        let held = |s: &Server, slot: usize, id: u16| {
            s.entity.mob_ref(caster).is_some_and(
                |m| matches!(m.buffs.slots.get(slot), Some(Some(b)) if b.row.spell_id == id),
            )
        };
        let buffs: Vec<Focus> = src
            .buffs
            .iter()
            .filter(|&&(slot, i)| held(self, slot, i))
            .map(|&(_, i)| (i, None))
            .collect();
        let (total_buffs, used_buff) = pick(self, &buffs);
        // CheckNumHitsRemaining(NumHit::MatchingSpells, buff_tracker): the buff that gave the focus
        // counts a hit, but not on a buff tick
        if count
            && let Some((id, _)) = used_buff
            && let Some(&(slot, _)) = src.buffs.iter().find(|&&(_, i)| i == id)
        {
            self.focus_buff_hit(caster, slot);
        }
        // "Your <item> feels alive with power."
        if let Some((_, Some(name))) = used_item
            && (rand_effectiveness || total_items != 0)
        {
            let string = kind.message(total_items != 0);
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(FOCUS_EFFECT_COLOR, string, &[&name]);
            }
        }
        // AAs: the best (largest, or most negative) of the ranks
        let mut total_aa = 0i32;
        for effs in &src.aa {
            let v = self.calc_focus(kind, effs, spell, &who, false, true);
            if (v > 0 && total_aa >= 0 && v > total_aa) || (v < 0 && v < total_aa) {
                total_aa = v;
            }
        }
        total_items + total_buffs + total_aa
    }

    /// The caster's `Mob` for casting `spell`: the focus inputs the formulas read (cast time,
    /// duration, range, mana cost, resist rate, base effects). They are read at several points of a
    /// cast: the hits of the buffs behind them are counted where each is used (`count_focus_hit`).
    pub(crate) fn spell_mob_for(&mut self, id: u16, spell: &SpellData) -> Option<Mob> {
        let mut m = self.spell_mob(id)?;
        if let Some(src) = self.focus_sources_of(id, spell) {
            for (slot, kind) in [
                (focus::SPELL_HASTE, FocusKind::Haste),
                (focus::FC_CAST_TIME_AMT, FocusKind::CastTimeAmt),
                (focus::FC_CAST_TIME_MOD2, FocusKind::CastTimeMod2),
                (focus::SPELL_DURATION, FocusKind::Duration),
                (focus::SPELL_DUR_BY_TIC, FocusKind::DurByTic),
                (focus::RANGE, FocusKind::Range),
                (focus::MANA_COST, FocusKind::ManaCost),
                (focus::RESIST_RATE, FocusKind::ResistRate),
                (focus::FC_BASE_EFFECTS, FocusKind::BaseEffects),
            ] {
                m.focus[slot] = i64::from(self.focus_from(id, &src, kind, spell, false));
            }
            // `HasBaseEffectFocus`
            m.base_effect_focus = m.focus[focus::FC_BASE_EFFECTS] != 0;
        }
        Some(m)
    }

    /// What a buff's effects start with (`Mob::SpellEffect` with a buff slot): the rune amounts of SE_Rune and
    /// SE_AbsorbMagicAtt (their value), of the mitigation runes and the threshold guards (the effect's max
    /// value), the DoT rune, and the number of hits an SE_NegateAttacks buff takes.
    pub(crate) fn init_buff_runes(&mut self, buff: &mut Buff, spell: &SpellData, target: &Mob) {
        let Some(z) = self.zone.as_mut() else { return };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        // `buffs[slot].hit_number = spells[spell].hit_number`
        if spell.numhits > 0 {
            buff.row.numhits = spell.numhits as u32;
        }
        for (i, &e) in spell.formula.effect_id.iter().enumerate() {
            let max = spell.formula.max_value[i];
            match e {
                RUNE | ABSORB_MAGIC | NEGATE_ATTACKS => {
                    let v = crate::buffs::value(
                        self.rules.f(),
                        target,
                        &spell.formula,
                        i,
                        buff,
                        &mut rng,
                    )
                    .max(0) as u32;
                    match e {
                        RUNE => buff.row.melee_rune = v,
                        ABSORB_MAGIC => buff.row.magic_rune = v,
                        // `buffs[buffslot].hit_number = effect_value`
                        _ => buff.row.numhits = v,
                    }
                }
                MITIGATE_MELEE | MELEE_THRESHOLD_GUARD => buff.row.melee_rune = max.max(0) as u32,
                MITIGATE_SPELL | SPELL_THRESHOLD_GUARD => buff.row.magic_rune = max.max(0) as u32,
                MITIGATE_DOT => buff.row.dot_rune = max,
                _ => {}
            }
        }
    }

    /// The buff of `id` that `spellbonuses.<effect>` names: of the buffs with `effect` the one with the
    /// highest value (`percent`), the first of equals (`keep_first`: the lowest slot wins whatever the
    /// value, as the rune and negate-attacks bonuses do).
    fn mitigation_buff(&mut self, id: u16, effect: i32, keep_first: bool) -> Option<Mitigation> {
        if !self.has_buff_effect(id, effect) {
            return None;
        }
        let mob = self.spell_mob(id)?;
        let z = self.zone.as_mut()?;
        let m = self.entity.mob_ref(id)?;
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        let mut best: Option<Mitigation> = None;
        for (slot, b) in m.buffs.slots.iter().enumerate() {
            let Some(b) = b else { continue };
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if e != effect {
                    continue;
                }
                let percent =
                    crate::buffs::value(self.rules.f(), &mob, &sd.formula, i, b, &mut rng);
                let found = Mitigation {
                    slot,
                    percent,
                    per_hit: i64::from(sd.limit_value[i]),
                    pool: i64::from(sd.formula.max_value[i]),
                };
                let better = match &best {
                    None => true,
                    Some(_) if keep_first => false,
                    Some(old) => old.percent < percent,
                };
                if better && (percent != 0 || keep_first) {
                    best = Some(found);
                }
            }
        }
        best
    }

    fn rune_field(&mut self, id: u16, slot: usize, kind: RuneKind) -> Option<&mut u32> {
        let b = self.buffs_mut(id)?.slots.get_mut(slot)?.as_mut()?;
        Some(match kind {
            RuneKind::Melee => &mut b.row.melee_rune,
            RuneKind::Magic => &mut b.row.magic_rune,
        })
    }

    /// The SE_MitigateMeleeDamage / MitigateSpellDamage / MitigateDotDamage rune of `ReduceDamage`:
    /// `percent` of the damage, at most `per_hit`, out of the rune's `pool` (no pool: a plain percent).
    fn apply_mitigation_rune(
        &mut self,
        id: u16,
        m: &Mitigation,
        damage: i64,
        kind: RuneKind,
        dot: bool,
    ) -> i64 {
        let mut reduce = damage * m.percent / 100;
        if m.per_hit != 0 && reduce > m.per_hit {
            reduce = m.per_hit;
        }
        let rune = if dot {
            self.buffs_mut(id)
                .and_then(|b| b.slots.get(m.slot))
                .and_then(|b| b.as_ref())
                .map_or(0, |b| i64::from(b.row.dot_rune))
        } else {
            self.rune_field(id, m.slot, kind)
                .map_or(0, |r| i64::from(*r))
        };
        if m.pool != 0 && reduce >= rune {
            self.fade_depleted_buff(id, m.slot, false);
            damage - rune
        } else {
            if m.pool != 0 {
                let left = (rune - reduce) as i32;
                if dot {
                    if let Some(Some(b)) = self
                        .buffs_mut(id)
                        .map(|b| b.slots.get_mut(m.slot))
                        .and_then(|s| s)
                    {
                        b.row.dot_rune = left;
                    }
                } else if let Some(r) = self.rune_field(id, m.slot, kind) {
                    *r = left as u32;
                }
            }
            damage - reduce
        }
    }

    /// `Mob::RuneAbsorb`: the lowest buff slot with a rune of `kind` (SE_Rune / SE_AbsorbMagicAtt) takes
    /// what it holds of the damage; a rune that is used up fades. Returns what is left.
    fn rune_absorb(&mut self, id: u16, damage: i64, kind: RuneKind) -> i64 {
        let effect = match kind {
            RuneKind::Melee => RUNE,
            RuneKind::Magic => ABSORB_MAGIC,
        };
        let Some(m) = self.mitigation_buff(id, effect, true) else {
            return damage;
        };
        let Some(rune) = self.rune_field(id, m.slot, kind).map(|r| i64::from(*r)) else {
            return damage;
        };
        if rune == 0 {
            return damage;
        }
        if rune > damage {
            if let Some(r) = self.rune_field(id, m.slot, kind) {
                *r = (rune - damage) as u32;
            }
            return 0;
        }
        self.fade_depleted_buff(id, m.slot, false);
        damage - rune
    }

    /// SE_NegateAttacks: the buff absorbs a hit (or `max` of it) and counts it; when its hits are used
    /// up it fades. None = no such buff; Some(damage left).
    fn negate_attack(&mut self, id: u16, damage: i64) -> Option<i64> {
        let m = self.mitigation_buff(id, NEGATE_ATTACKS, true)?;
        let faded = {
            let b = self.buffs_mut(id)?.slots.get_mut(m.slot)?.as_mut()?;
            // `--hit_number == 0`: a buff without a count goes below zero and never fades
            let counted = b.row.numhits > 0;
            b.row.numhits = b.row.numhits.saturating_sub(1);
            counted && b.row.numhits == 0
        };
        if faded {
            self.fade_depleted_buff(id, m.slot, true);
        }
        if m.pool != 0 && damage > m.pool {
            Some(damage - m.pool)
        } else {
            Some(0)
        }
    }

    /// The largest value of effect `effect` over the buffs of `id` with its limit value
    /// (`spellbonuses.*`: the biggest wins, as in `ApplySpellsBonuses`).
    fn buff_effect_max(&mut self, id: u16, effect: i32) -> Option<(i64, i64)> {
        if !self.has_buff_effect(id, effect) {
            return None;
        }
        let mob = self.spell_mob(id)?;
        let z = self.zone.as_mut()?;
        let m = self.entity.mob_ref(id)?;
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        let mut best: Option<(i64, i64)> = None;
        for b in m.buffs.slots.iter().flatten() {
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if e != effect {
                    continue;
                }
                let v = crate::buffs::value(self.rules.f(), &mob, &sd.formula, i, b, &mut rng);
                if best.is_none_or(|(cur, _)| cur < v) {
                    best = Some((v, i64::from(sd.limit_value[i])));
                }
            }
        }
        best
    }

    /// `CheckNumHitsRemaining(type)`: every buff counted in `kind` loses one hit and fades at none left.
    pub(crate) fn check_numhits_type(&mut self, id: u16, kind: i32) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        // `HasNumhits`: most mobs have no such buff
        if !m.buffs.slots.iter().flatten().any(|b| b.row.numhits > 0) {
            return;
        }
        let counted: Vec<usize> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.as_ref().is_some_and(|b| {
                    b.row.numhits > 0
                        && self
                            .spells
                            .get(b.row.spell_id)
                            .is_some_and(|s| s.numhits_type == kind)
                })
            })
            .map(|(slot, _)| slot)
            .collect();
        for slot in counted {
            self.focus_buff_hit(id, slot);
        }
    }

    /// SpellOnTarget: a detrimental spell that landed or was resisted counts a hit on the buffs of
    /// both sides (`IncomingSpells` on the target, `OutgoingSpells` on the caster).
    pub(crate) fn count_spell_hits(&mut self, caster: u16, target: u16) {
        self.check_numhits_type(target, NUMHIT_INCOMING_SPELLS);
        self.check_numhits_type(caster, NUMHIT_OUTGOING_SPELLS);
    }

    /// `CheckNumHitsRemaining(type, -1, spell)`: the buffs of `spell`, when they count hits of
    /// `kind`, lose one and fade at none left.
    pub(crate) fn check_numhits_spell(&mut self, id: u16, kind: i32, spell: u16) {
        if self
            .spells
            .get(spell)
            .is_none_or(|s| s.numhits_type != kind)
        {
            return;
        }
        let slots: Vec<usize> = self
            .entity
            .mob_ref(id)
            .map(|m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.as_ref().is_some_and(|b| b.row.spell_id == spell))
                    .map(|(slot, _)| slot)
                    .collect()
            })
            .unwrap_or_default();
        for slot in slots {
            self.focus_buff_hit(id, slot);
        }
    }

    /// `Mob::ReduceAllDamage` (melee): a share of the hit paid with mana, a share with endurance (clients),
    /// then the `IncomingDamage` hit counters.
    pub(crate) fn reduce_all_damage(&mut self, target: u16, damage: i64) -> i64 {
        if damage <= 0 {
            return damage;
        }
        let mut damage = damage;
        if let Some((pct, _)) = self.buff_effect_max(target, MANA_ABSORB_PERCENT_DAMAGE)
            && pct > 0
        {
            let reduced = damage * pct / 100;
            if let Some(c) = self.entity.clients.get_mut(&target) {
                if c.mana >= reduced {
                    damage -= reduced;
                    let left = c.mana - reduced;
                    c.set_mana(left);
                }
            } else if let Some(n) = self.entity.npcs.get_mut(&target)
                && n.mob.mana >= reduced
            {
                damage -= reduced;
                n.mob.mana -= reduced;
            }
        }
        if let Some((pct, per_hp)) = self.buff_effect_max(target, ENDURANCE_ABSORB_PCT_DAMAGE)
            && pct > 0
            && let Some(c) = self.entity.clients.get_mut(&target)
        {
            let reduced = damage * pct / 10000;
            let drain = (reduced * per_hp / 10000).max(1);
            if c.endurance >= drain {
                damage -= reduced;
                let left = c.endurance - drain;
                c.set_endurance(left);
            }
        }
        self.check_numhits_type(target, NUMHIT_INCOMING_DAMAGE);
        damage
    }

    /// `Mob::ReduceDamage` (melee) and `Mob::AffectMagicalDamage` (spells and damage shields, DoT ticks):
    /// negated attacks, shielding, threshold guards, mitigation runes and the plain runes, in the C++ order.
    /// A melee hit that is taken completely returns DMG_RUNE (-6), a spell 0.
    pub(crate) fn reduce_damage(&mut self, target: u16, damage: i64, kind: DamageKind) -> i64 {
        if damage <= 0 {
            return damage;
        }
        let absorbed = if kind == DamageKind::Melee {
            DMG_RUNE
        } else {
            0
        };
        let mut damage = damage;
        if kind != DamageKind::Dot {
            match self.negate_attack(target, damage) {
                Some(0) => return absorbed,
                Some(left) => damage = left,
                None => {}
            }
        }
        let item = self
            .entity
            .clients
            .get(&target)
            .map(|c| crate::bonuses::ItemBonuses::calc(c, &self.rules));
        match kind {
            DamageKind::Melee => {
                let mut disable_rune = false;
                if let Some(g) = self.mitigation_buff(target, MELEE_THRESHOLD_GUARD, false)
                    && damage > g.per_hit
                {
                    disable_rune = true;
                    let reduce = damage * g.percent / 100;
                    let rune = self
                        .rune_field(target, g.slot, RuneKind::Melee)
                        .map_or(0, |r| i64::from(*r));
                    if reduce >= rune {
                        damage -= rune;
                        self.fade_depleted_buff(target, g.slot, false);
                    } else {
                        if let Some(r) = self.rune_field(target, g.slot, RuneKind::Melee) {
                            *r = (rune - reduce) as u32;
                        }
                        damage -= reduce;
                    }
                }
                if !disable_rune
                    && let Some(m) = self.mitigation_buff(target, MITIGATE_MELEE, false)
                {
                    damage = self.apply_mitigation_rune(target, &m, damage, RuneKind::Melee, false);
                }
                if damage < 1 {
                    return absorbed;
                }
                damage = self.rune_absorb(target, damage, RuneKind::Melee);
            }
            DamageKind::Dot => {
                let shielding = item.as_ref().map_or(0, |b| i64::from(b.dot_shielding))
                    + self.aa_effect_sum(target, MITIGATE_DOT);
                damage -= damage * shielding / 100;
                if let Some(m) = self.mitigation_buff(target, MITIGATE_DOT, false) {
                    damage = self.apply_mitigation_rune(target, &m, damage, RuneKind::Magic, true);
                }
            }
            DamageKind::Spell => {
                // spell shielding first, so that the runes do not take the raw damage
                let shielding = item.as_ref().map_or(0, |b| i64::from(b.spell_shield))
                    + self.aa_effect_sum(target, MITIGATE_SPELL);
                damage -= damage * shielding / 100;
                let mut disable_rune = false;
                // (the C++ tests the melee guard's minimum here and writes the melee rune: kept)
                let melee_guard = self.mitigation_buff(target, MELEE_THRESHOLD_GUARD, false);
                if let Some(g) = self.mitigation_buff(target, SPELL_THRESHOLD_GUARD, false)
                    && damage > melee_guard.map_or(0, |m| m.per_hit)
                {
                    disable_rune = true;
                    let reduce = damage * g.percent / 100;
                    let rune = self
                        .rune_field(target, g.slot, RuneKind::Magic)
                        .map_or(0, |r| i64::from(*r));
                    if reduce >= rune {
                        damage -= rune;
                        self.fade_depleted_buff(target, g.slot, false);
                    } else {
                        if let Some(r) = self.rune_field(target, g.slot, RuneKind::Melee) {
                            *r = (rune - reduce).max(0) as u32;
                        }
                        damage -= reduce;
                    }
                }
                if !disable_rune
                    && let Some(m) = self.mitigation_buff(target, MITIGATE_SPELL, false)
                {
                    damage = self.apply_mitigation_rune(target, &m, damage, RuneKind::Magic, false);
                }
                if damage < 1 {
                    return 0;
                }
                // regular runes absorb spell damage (not DoTs) too
                damage = self.rune_absorb(target, damage, RuneKind::Melee);
                if damage >= 1 {
                    damage = self.rune_absorb(target, damage, RuneKind::Magic);
                }
            }
        }
        if damage < 1 { absorbed } else { damage }
    }

    /// Mob::DamageShield: what the defender's buffs and items hurt an attacker with, and the spell it is
    /// credited to.
    /// The sum of effect `effect` over the buffs of `id` (`spellbonuses.*`) and the spell that gave the
    /// last of it.
    pub(crate) fn buff_effect_sum(&mut self, id: u16, effect: i32) -> (i64, Option<u16>) {
        if !self.has_buff_effect(id, effect) {
            return (0, None);
        }
        let Some(mob) = self.spell_mob(id) else {
            return (0, None);
        };
        let mut total = 0i64;
        let mut last = None;
        if let Some(z) = self.zone.as_mut() {
            let Some(m) = self.entity.mob_ref(id) else {
                return (0, None);
            };
            let mut rng = FormulaRandom(z.spawns.random.as_mut());
            for b in m.buffs.slots.iter().flatten() {
                let Some(sd) = self.spells.get(b.row.spell_id) else {
                    continue;
                };
                for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                    if e == effect {
                        total +=
                            crate::buffs::value(self.rules.f(), &mob, &sd.formula, i, b, &mut rng);
                        last = Some(b.row.spell_id);
                    }
                }
            }
        }
        (total, last)
    }

    /// The sum of the base values of effect `effect` over the AA ranks of a client (`aabonuses.*`).
    pub(crate) fn aa_effect_sum(&self, id: u16, effect: i32) -> i64 {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return 0;
        };
        c.aa.ranks
            .iter()
            .filter_map(|(&aa, &(points, _))| z.aa.ability_and_rank(aa, points as i32))
            .flat_map(|(_, r)| r.effects.iter())
            .filter(|e| e.effect_id == effect)
            .map(|e| i64::from(e.base_value))
            .sum()
    }

    /// `GetDamageShieldType`: the damage shield packet type of a spell (there is no `damageshieldtypes`
    /// table here: the guess from the resist type).
    fn damage_shield_type(&self, spell: Option<u16>) -> u32 {
        const DS_DECAY: u32 = 244;
        const DS_TORMENT: u32 = 247;
        const DS_BURN: u32 = 248;
        const DS_THORNS: u32 = 249;
        match spell
            .and_then(|s| self.spells.get(s))
            .map(|s| s.formula.resist_type)
        {
            Some(3) => DS_TORMENT,
            Some(2) => DS_BURN,
            Some(5) => DS_DECAY,
            _ => DS_THORNS,
        }
    }

    /// `Mob::DamageShield(attacker, spell_ds)` for `defender` who was hit by `attacker`: the damage
    /// shield (spell buffs, with AA and worn item shields added to a spell's, less the attacker's
    /// mitigation) hurts the attacker, a positive one heals them, and the attacker's reverse damage shield
    /// hurts them too. `spell_ds` is the SE_SpellDamageShield feedback of a detrimental spell.
    pub(crate) async fn damage_shield(&mut self, defender: u16, attacker: u16, spell_ds: bool) {
        if defender == attacker
            || self.combat_body(defender).is_none()
            || self.combat_body(attacker).is_none()
        {
            return;
        }
        let item = |s: &Server, id: u16| {
            s.entity
                .clients
                .get(&id)
                .map(|c| crate::bonuses::ItemBonuses::calc(c, &s.rules))
        };
        let (mut ds, spell, mut rev_ds, rev_spell);
        if !spell_ds {
            let (d, sp) = self.buff_effect_sum(defender, DAMAGE_SHIELD);
            let (r, rsp) = self.buff_effect_sum(attacker, REVERSE_DS);
            (ds, spell, rev_ds, rev_spell) = (d, sp, r, rsp);
        } else {
            let (d, _) = self.buff_effect_sum(defender, SPELL_DAMAGE_SHIELD);
            // (the worn items' spell damage shield comes from item spell effects: not ported)
            ds = d + self.aa_effect_sum(defender, SPELL_DAMAGE_SHIELD);
            // "you are burned"
            (spell, rev_ds, rev_spell) = (Some(2166), 0, None);
        }
        if ds == 0 && rev_ds == 0 {
            return;
        }
        let spell_id = spell.unwrap_or(0);
        if ds < 0 {
            if !spell_ds {
                // the AA shield adds to it, a worn +damage shield only works with a shield spell
                ds += self.aa_effect_sum(defender, DAMAGE_SHIELD);
                ds -= item(self, defender).map_or(0, |b| i64::from(b.damage_shield));
                let amount = self.aa_effect_sum(attacker, DS_MITIGATION_AMOUNT)
                    + self.buff_effect_sum(attacker, DS_MITIGATION_AMOUNT).0;
                ds -= amount;
                if ds >= 0 {
                    return;
                }
                let mut percent = item(self, attacker).map_or(0, |b| i64::from(b.ds_mitigation));
                percent -= self.aa_effect_sum(attacker, DS_MITIGATION_PERCENT)
                    + self.buff_effect_sum(attacker, DS_MITIGATION_PERCENT).0;
                ds -= ds * percent / 100;
            }
            self.apply_shield_damage(defender, attacker, -ds, spell_id)
                .await;
            // the damage shield packet to everybody near the shield
            if let Some(from) = self.combat_body(defender) {
                let name = self.clean_name(defender);
                let kind = self.damage_shield_type(spell);
                let packet = eq_rof2::structs::emu::CombatDamage_Struct {
                    target: attacker,
                    source: defender,
                    r#type: kind as u8,
                    spellid: 0,
                    damage: ds as u32,
                    force: 0.0,
                    hit_heading: 0.0,
                    hit_pitch: 0.0,
                    special: 0,
                };
                let range = self.rules.i("Range:DamageMessages") as f32;
                for c in self.entity.clients.values_mut() {
                    if crate::combat::dist_squared((&*c).into(), from) < range * range {
                        c.queue(
                            eq_rof2::ops::OP_Damage,
                            eq_rof2::pod::bytes(&packet).to_vec(),
                        );
                    }
                }
                // "<defender> was hit by non-melee for N points of damage."
                if let Some(c) = self.entity.clients.get_mut(&attacker) {
                    c.message_string_args(
                        DAMAGE_SHIELD_COLOR,
                        OTHER_HIT_NONMELEE,
                        &[&name, (-ds).to_string().as_bytes()],
                    );
                }
            }
        } else if ds > 0 && !spell_ds {
            // a positive shield heals the attacker
            self.spell_hit_points(defender, attacker, ds, spell_id, true)
                .await;
        }
        // the reverse damage shield is on the attacker: the defender hits them back
        if rev_ds < 0 {
            rev_ds = -rev_ds;
            self.apply_shield_damage(defender, attacker, rev_ds, rev_spell.unwrap_or(0xFFFF))
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn sp(id: u16) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        s
    }

    fn focus_spell(limits: &[(i32, i32)]) -> SpellData {
        let mut f = sp(500);
        for (i, (e, b)) in limits.iter().enumerate() {
            f.formula.effect_id[i] = *e;
            f.formula.base_value[i] = *b;
        }
        f
    }

    #[test]
    fn focus_limits_follow_calc_focus_effect() {
        let mut nuke = sp(10);
        nuke.formula.detrimental = true;
        nuke.formula.resist_type = 2; // fire
        nuke.formula.target_type = 5;
        nuke.formula.effect_id[0] = 0;
        nuke.formula.cast_time = 3000;
        nuke.formula.buff_duration = 0;
        // max level 60: a level 61 spell is out; 2 (fire) included: cold is out; detrimental only
        assert!(focus_allows(
            &focus_spell(&[(134, 60), (135, 2), (138, 0)]),
            &nuke,
            60
        ));
        assert!(!focus_allows(&focus_spell(&[(134, 60)]), &nuke, 61));
        assert!(!focus_allows(&focus_spell(&[(135, 3)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(135, -2)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(138, 1)]), &nuke, 10));
        // target types: one of the included ones must match
        assert!(focus_allows(&focus_spell(&[(136, 4), (136, 5)]), &nuke, 10));
        assert!(!focus_allows(
            &focus_spell(&[(136, 4), (136, 6)]),
            &nuke,
            10
        ));
        // instant (no duration): 141 = 1 allows only instants, 0 excludes them
        assert!(focus_allows(&focus_spell(&[(141, 1)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(141, 0)]), &nuke, 10));
        // cast time window and effects
        assert!(focus_allows(
            &focus_spell(&[(143, 2000), (144, 4000)]),
            &nuke,
            10
        ));
        assert!(!focus_allows(&focus_spell(&[(143, 3500)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(137, 15)]), &nuke, 10));
        assert!(focus_allows(&focus_spell(&[(137, -15)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(139, 11)]), &nuke, 10));
        assert!(focus_allows(&focus_spell(&[(139, 10)]), &nuke, 10));
    }

    use std::sync::Arc;

    use crate::buffs::Buff;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_formulas::combat::DamageHitInfo;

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
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 5;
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

    fn put_buff(s: &mut Server, id: u16, spell: u16, f: impl FnOnce(&mut CharacterBuffs)) {
        let mut row = CharacterBuffs {
            spell_id: spell,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        f(&mut row);
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
    }

    fn hit(damage: i64) -> DamageHitInfo {
        DamageHitInfo {
            damage_done: damage,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn runes_soak_melee_then_fade() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(ds_spell(900, RUNE, 30, 0));
        s.spells
            .insert_for_test(ds_spell(901, ABSORB_MAGIC, 100, 0));
        put_buff(&mut s, client, 900, |r| r.melee_rune = 30);
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            500,
            "the rune took it all"
        );
        assert_eq!(
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .melee_rune,
            10
        );
        s.apply_melee_damage(npc, client, &hit(25)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            485,
            "10 absorbed, 15 through"
        );
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_none(),
            "an empty rune fades"
        );
        // a magic rune does not stop melee, and the melee rune does not stop spells
        put_buff(&mut s, client, 901, |r| r.magic_rune = 100);
        s.apply_melee_damage(npc, client, &hit(5)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 480);
        s.apply_spell_damage(npc, client, 40, 777, false).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 480);
        assert_eq!(
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .magic_rune,
            60
        );
    }

    #[tokio::test]
    async fn a_damage_shield_hurts_the_melee_attacker() {
        let (mut s, client, npc) = world();
        let mut ds = sp(902);
        ds.formula.effect_id[0] = DAMAGE_SHIELD;
        ds.formula.formula[0] = 100;
        ds.formula.base_value[0] = -7;
        ds.formula.buff_duration = 50;
        s.spells.insert_for_test(ds);
        put_buff(&mut s, client, 902, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 490);
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 993,
            "the attacker took the shield"
        );
        // a spell does not trigger the shield
        s.apply_spell_damage(npc, client, 10, 777, true).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 993);
    }

    fn ds_spell(id: u16, effect: i32, base: i32, resist: i32) -> SpellData {
        let mut ds = sp(id);
        ds.formula.effect_id[0] = effect;
        ds.formula.formula[0] = 100;
        ds.formula.base_value[0] = base;
        ds.formula.buff_duration = 50;
        ds.formula.resist_type = resist;
        ds
    }

    fn damage_packets(s: &Server, id: u16) -> Vec<eq_rof2::structs::emu::CombatDamage_Struct> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Damage)
            .filter_map(|(_, b)| eq_rof2::pod::read(b).ok())
            .collect()
    }

    /// The shield sends OP_Damage (type from the spell: burn for fire) and the "was hit by non-melee"
    /// line, before a killing hit too; a shield that is only a worn item's does nothing.
    #[tokio::test]
    async fn the_damage_shield_packet_message_and_killing_hits() {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 2));
        put_buff(&mut s, client, 902, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        let ds: Vec<_> = damage_packets(&s, client)
            .into_iter()
            .filter(|p| p.spellid == 0 && p.source == client)
            .collect();
        assert_eq!(ds.len(), 1, "one damage shield packet");
        assert_eq!(
            (ds[0].target, ds[0].r#type, ds[0].damage as i32),
            (npc, 248, -7)
        );
        // the shield answers a hit that kills the wearer too (Mob::Damage runs it first)
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
        put_buff(&mut s, npc, 902, |_| {});
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 5;
        s.apply_melee_damage(client, npc, &hit(10)).await;
        assert!(!s.entity.npcs.contains_key(&npc) || s.entity.npcs[&npc].current_hp <= 0);
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            493,
            "the killer took the shield"
        );
        // a +damage shield on an item without a shield spell does nothing
        let (mut s, client, npc) = world();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9100;
        d.Slots = 0x7f_ffff;
        d.DamageShield = 5;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(
                2,
                ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
            );
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
    }

    /// A reverse damage shield is on the attacker; a positive shield heals the attacker; the attacker's
    /// mitigation reduces the shield (amount, then percent).
    #[tokio::test]
    async fn reverse_shields_healing_shields_and_mitigation() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(ds_spell(903, REVERSE_DS, -9, 0));
        put_buff(&mut s, npc, 903, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 991,
            "the reverse shield hurt its own wearer"
        );
        // healing shield
        let (mut s, client, npc) = world();
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 900;
        s.spells
            .insert_for_test(ds_spell(904, DAMAGE_SHIELD, 20, 0));
        put_buff(&mut s, client, 904, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 920);
        // mitigation: 3 off the amount (-7 + 3 = -4), then 50 percent
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
        put_buff(&mut s, client, 902, |_| {});
        s.spells
            .insert_for_test(ds_spell(905, DS_MITIGATION_AMOUNT, -3, 0));
        s.spells
            .insert_for_test(ds_spell(906, DS_MITIGATION_PERCENT, -50, 0));
        let b = s.buffs_mut(npc).unwrap();
        b.slots.resize_with(4, || None);
        for (i, sid) in [(0usize, 905u16), (1, 906)] {
            b.slots[i] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: sid,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        s.apply_melee_damage(npc, client, &hit(10)).await;
        // 7 - 3 = 4, and the percent buff (-50 means 50 percent less): 4 - 4 * 50 / 100... the sign of the
        // percent is the C++'s: ds_mitigation = item - spell percent = 0 - (-50) = 50; DS -= DS * 50 / 100
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000 - 2);
    }

    #[test]
    fn worn_focus_items_improve_the_matching_casts_only() {
        let (mut s, client, _npc) = world();
        let mut focus = sp(600);
        focus.formula.effect_id[0] = IMPROVED_DAMAGE;
        focus.formula.base_value[0] = 20;
        focus.formula.effect_id[1] = 138; // detrimental spells only
        focus.formula.base_value[1] = 0;
        s.spells.insert_for_test(focus);
        let mut cost = sp(601);
        cost.formula.effect_id[0] = REDUCE_MANA_COST;
        cost.formula.base_value[0] = 10;
        s.spells.insert_for_test(cost);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9001;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = 600;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
        let mut d2: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d2.ID = 9002;
        d2.Slots = 0x7f_ffff;
        d2.Focus.Effect = 601;
        c.items.inv.put_item(
            3,
            ItemInstance::new(Arc::new(d2), 0, &mut Serials::default()),
        );
        let mut nuke = sp(10);
        nuke.formula.detrimental = true;
        nuke.formula.classes = [10; 16];
        nuke.formula.classes[7] = 255;
        let mut heal = sp(11);
        heal.formula.classes = [10; 16];
        heal.formula.classes[7] = 255;
        heal.formula.detrimental = false;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke), 20);
        assert_eq!(
            s.focus_effect(client, FocusKind::Damage, &heal),
            0,
            "limited to detrimental"
        );
        assert_eq!(s.focus_effect(client, FocusKind::ManaCost, &nuke), 10);
        assert_eq!(s.focus_effect(client, FocusKind::Haste, &nuke), 0);
        // the formulas read them from the caster's Mob
        let m = s.spell_mob_for(client, &nuke).unwrap();
        assert_eq!(m.focus[focus::MANA_COST], 10);
    }

    fn worn(s: &mut Server, client: u16, slot: i16, id: u32, focus: i32, aug_focus: i32) {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = focus;
        let mut inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        if aug_focus != 0 {
            let mut a: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            a.ID = id + 1;
            a.Focus.Effect = aug_focus;
            inst.put_augment(
                0,
                ItemInstance::new(Arc::new(a), 0, &mut Serials::default()),
            );
        }
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn focus_of(id: u16, effect: i32, base: i32, limit: i32) -> SpellData {
        let mut f = sp(id);
        f.formula.effect_id[0] = effect;
        f.formula.base_value[0] = base;
        f.limit_value[0] = limit;
        f
    }

    fn nuke() -> SpellData {
        let mut n = sp(10);
        n.formula.detrimental = true;
        n.formula.classes = [10; 16];
        n.formula.classes[7] = 255; // not a bard song
        n
    }

    /// Item, augment, buff and AA foci add up (GetFocusEffect: realTotal + realTotal2 + realTotal3), the item
    /// is named in the "feels alive with power" message.
    #[test]
    fn item_augment_buff_and_aa_foci_add_up() {
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(600, IMPROVED_DAMAGE, 20, 0));
        s.spells
            .insert_for_test(focus_of(601, IMPROVED_DAMAGE, 9, 0));
        s.spells
            .insert_for_test(focus_of(602, IMPROVED_DAMAGE, 7, 0));
        // the item's own focus (20) loses to its augment's focus: the best of them counts
        worn(&mut s, client, 2, 9001, 600, 601);
        put_buff(&mut s, client, 602, |_| {});
        // AA ability 10, rank 100 carries a damage focus
        use eq_db_repos::tables::{aa_ability::AaAbility, aa_rank_effects::AaRankEffects};
        let data = crate::aa::AaData::from_rows(
            vec![AaAbility {
                id: 10,
                first_rank_id: 100,
                classes: 65535,
                ..Default::default()
            }],
            vec![crate::aa_tests::rank(100, 1, 1, -1)],
            vec![AaRankEffects {
                rank_id: 100,
                slot: 1,
                effect_id: IMPROVED_DAMAGE,
                base1: 3,
                base2: 0,
            }],
            vec![],
        );
        s.zone.as_mut().unwrap().aa = Arc::new(data);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .aa
            .ranks
            .insert(10, (1, 0));
        assert_eq!(
            s.focus_effect(client, FocusKind::Damage, &nuke()),
            20 + 7 + 3
        );
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == 1235u32.to_le_bytes())),
            "the item's message (ALIVE_WITH_POWER)"
        );
        // an augment alone
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(601, IMPROVED_HEAL, 11, 0));
        worn(&mut s, client, 2, 9001, 0, 601);
        let mut heal = nuke();
        heal.formula.detrimental = false;
        assert_eq!(s.focus_effect(client, FocusKind::Heal, &heal), 11);
    }

    /// A focus limited by a maximum level loses `limit` percent per level over it (lvlModifier),
    /// `not_focusable` spells get nothing unless the focus overrides it, a base and a limit roll between.
    #[test]
    fn focus_level_modifier_not_focusable_and_rolls() {
        let (mut s, client, _) = world();
        let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
        f.formula.effect_id[1] = 134; // max level 8, 5 percent less per level over
        f.formula.base_value[1] = 8;
        f.limit_value[1] = 5;
        s.spells.insert_for_test(f);
        worn(&mut s, client, 2, 9001, 600, 0);
        let mut at = |level: u8| {
            let mut n = nuke();
            n.formula.classes = [level; 16];
            n.formula.classes[7] = 255;
            s.focus_effect(client, FocusKind::Damage, &n)
        };
        assert_eq!(at(8), 20);
        assert_eq!(at(10), 20 * 90 / 100, "two levels over: 90 percent");
        assert_eq!(at(40), 0, "30 percent... 160 percent off: nothing left");
        // not_focusable
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(600, IMPROVED_DAMAGE, 20, 0));
        worn(&mut s, client, 2, 9001, 600, 0);
        let mut n = nuke();
        n.not_focusable = true;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 0);
        let mut over = focus_of(601, IMPROVED_DAMAGE, 20, 0);
        over.formula.effect_id[1] = FF_OVERRIDE_NOT_FOCUSABLE;
        over.formula.base_value[1] = 1;
        s.spells.insert_for_test(over);
        worn(&mut s, client, 3, 9003, 601, 0);
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
        // improved heal rolls between base and limit like damage does
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(600, IMPROVED_HEAL, 10, 30));
        worn(&mut s, client, 2, 9001, 600, 0);
        let mut heal = nuke();
        heal.formula.detrimental = false;
        let rolls: Vec<i32> = (0..40)
            .map(|_| s.focus_effect(client, FocusKind::Heal, &heal))
            .collect();
        assert!(rolls.iter().all(|r| (10..=30).contains(r)));
        assert!(
            rolls.iter().min() != rolls.iter().max(),
            "it varies: {rolls:?}"
        );
    }

    /// buff slot `slot` of `id` is spell `spell` (rows set by `f`)
    fn buff_at(
        s: &mut Server,
        id: u16,
        slot: usize,
        spell: u16,
        f: impl FnOnce(&mut CharacterBuffs),
    ) {
        let mut row = CharacterBuffs {
            spell_id: spell,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        f(&mut row);
        let b = s.buffs_mut(id).unwrap();
        if b.slots.len() < 6 {
            b.slots.resize_with(6, || None);
        }
        b.slots[slot] = Some(Buff { row, caster: 0 });
    }

    fn rune_spell(id: u16, effect: i32, base: i32, limit: i32, max: i32) -> SpellData {
        let mut r = ds_spell(id, effect, base, 0);
        r.limit_value[0] = limit;
        r.formula.max_value[0] = max;
        r
    }

    fn melee_rune_of(s: &Server, id: u16, slot: usize) -> Option<u32> {
        s.entity.clients[&id].buffs.slots[slot]
            .as_ref()
            .map(|b| b.row.melee_rune)
    }

    /// Only the lowest rune takes a hit (spellbonuses.MeleeRune names one slot); a rune that is taken whole
    /// shows as DMG_RUNE (-6); spells meet the plain runes then the magic runes, a DoT neither.
    #[tokio::test]
    async fn one_rune_per_hit_and_spells_meet_both_kinds() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(ds_spell(910, RUNE, 10, 0));
        buff_at(&mut s, client, 0, 910, |r| r.melee_rune = 10);
        buff_at(&mut s, client, 1, 910, |r| r.melee_rune = 30);
        s.apply_melee_damage(npc, client, &hit(25)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            485,
            "10 absorbed, 15 through"
        );
        assert_eq!(melee_rune_of(&s, client, 0), None, "the first rune is gone");
        assert_eq!(
            melee_rune_of(&s, client, 1),
            Some(30),
            "the second one was not touched"
        );
        // taken whole: the packet shows DMG_RUNE
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let taken = s.reduce_damage(client, 20, DamageKind::Melee);
        let from = s.combat_body(npc).unwrap();
        s.send_melee_damage(
            npc,
            client,
            &DamageHitInfo {
                damage_done: taken,
                ..Default::default()
            },
            from,
        );
        assert!(
            damage_packets(&s, client)
                .iter()
                .any(|p| p.damage as i32 == -6)
        );
        assert_eq!(melee_rune_of(&s, client, 1), Some(10));
        // a spell: the plain rune (10) first, then the magic rune
        s.spells.insert_for_test(ds_spell(911, ABSORB_MAGIC, 50, 0));
        buff_at(&mut s, client, 2, 911, |r| r.magic_rune = 50);
        assert_eq!(s.reduce_damage(client, 30, DamageKind::Spell), 0);
        assert_eq!(
            melee_rune_of(&s, client, 1),
            None,
            "the plain rune (10) was used up"
        );
        let magic = s.entity.clients[&client].buffs.slots[2]
            .as_ref()
            .unwrap()
            .row
            .magic_rune;
        assert_eq!(magic, 30, "the magic rune took the other 20");
        // a DoT tick meets neither
        assert_eq!(s.reduce_damage(client, 15, DamageKind::Dot), 15);
    }

    /// SE_MitigateMeleeDamage: a percent, capped per hit, out of a pool; SE_MitigateSpellDamage and
    /// SE_MitigateDotDamage the same for spells and DoTs.
    #[tokio::test]
    async fn mitigation_runes_cap_per_hit_and_draw_on_their_pool() {
        let (mut s, client, _npc) = world();
        // 50 percent, at most 4 a hit, a pool of 20
        s.spells
            .insert_for_test(rune_spell(920, MITIGATE_MELEE, 50, 4, 20));
        buff_at(&mut s, client, 0, 920, |r| r.melee_rune = 20);
        assert_eq!(s.reduce_damage(client, 10, DamageKind::Melee), 6);
        assert_eq!(melee_rune_of(&s, client, 0), Some(16));
        // a small hit: 50 percent of 6 = 3 (under the cap)
        assert_eq!(s.reduce_damage(client, 6, DamageKind::Melee), 3);
        assert_eq!(melee_rune_of(&s, client, 0), Some(13));
        // the pool runs dry: what is left of the rune is taken and the buff fades
        buff_at(&mut s, client, 0, 920, |r| r.melee_rune = 3);
        assert_eq!(s.reduce_damage(client, 10, DamageKind::Melee), 7);
        assert_eq!(melee_rune_of(&s, client, 0), None);
        // spells
        s.spells
            .insert_for_test(rune_spell(921, MITIGATE_SPELL, 25, 0, 100));
        buff_at(&mut s, client, 1, 921, |r| r.magic_rune = 100);
        assert_eq!(s.reduce_damage(client, 40, DamageKind::Spell), 30);
        assert_eq!(
            s.entity.clients[&client].buffs.slots[1]
                .as_ref()
                .unwrap()
                .row
                .magic_rune,
            90
        );
        // DoTs
        s.spells
            .insert_for_test(rune_spell(922, MITIGATE_DOT, 50, 0, 100));
        buff_at(&mut s, client, 2, 922, |r| r.dot_rune = 100);
        assert_eq!(s.reduce_damage(client, 20, DamageKind::Dot), 10);
        assert_eq!(
            s.entity.clients[&client].buffs.slots[2]
                .as_ref()
                .unwrap()
                .row
                .dot_rune,
            90
        );
    }

    /// SE_NegateAttacks takes the hits it has, then fades.
    #[tokio::test]
    async fn negate_attacks_absorbs_its_hits_and_fades() {
        let (mut s, client, npc) = world();
        let spell = rune_spell(930, NEGATE_ATTACKS, 2, 0, 0);
        s.spells.insert_for_test(spell.clone());
        let mob = s.spell_mob(client).unwrap();
        let mut buff = Buff {
            row: CharacterBuffs {
                spell_id: 930,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        s.init_buff_runes(&mut buff, &spell, &mob);
        assert_eq!(buff.row.numhits, 2);
        let b = s.buffs_mut(client).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(buff);
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_none(),
            "out of hits"
        );
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 490);
    }

    /// A NegateAttacks buff without a hit count keeps absorbing (the C++ counts below zero); one with a
    /// count fades at its last hit.
    #[tokio::test]
    async fn negate_attacks_without_a_count_never_fades() {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(rune_spell(931, NEGATE_ATTACKS, 2, 0, 0));
        buff_at(&mut s, client, 0, 931, |r| r.numhits = 0);
        for _ in 0..3 {
            s.apply_melee_damage(npc, client, &hit(10)).await;
        }
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            500,
            "every hit absorbed"
        );
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_some(),
            "still there"
        );
    }

    /// ReduceAllDamage: a mana absorb pays its share with mana (only when there is enough), an endurance
    /// absorb with endurance; both leave the hit smaller.
    #[tokio::test]
    async fn mana_and_endurance_absorb_part_of_a_melee_hit() {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(940, MANA_ABSORB_PERCENT_DAMAGE, 50, 0));
        buff_at(&mut s, client, 0, 940, |_| {});
        s.entity.clients.get_mut(&client).unwrap().max_mana = 100;
        s.entity.clients.get_mut(&client).unwrap().mana = 100;
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 490);
        assert_eq!(s.entity.clients[&client].mana, 90);
        // not enough mana: the whole hit
        s.entity.clients.get_mut(&client).unwrap().mana = 5;
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 470);
        assert_eq!(s.entity.clients[&client].mana, 5);
        // endurance: 10 percent (base 1000 of 10000), 1 percent of that hit paid in endurance (limit 100)
        let (mut s, client, npc) = world();
        let mut e = ds_spell(941, ENDURANCE_ABSORB_PCT_DAMAGE, 1000, 0);
        e.limit_value[0] = 100;
        s.spells.insert_for_test(e);
        buff_at(&mut s, client, 0, 941, |_| {});
        s.entity.clients.get_mut(&client).unwrap().max_end = 100;
        s.entity.clients.get_mut(&client).unwrap().endurance = 50;
        s.apply_melee_damage(npc, client, &hit(100)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            410,
            "10 percent less"
        );
        assert_eq!(
            s.entity.clients[&client].endurance, 49,
            "at least one point"
        );
    }

    /// A buff counted in incoming hits or incoming damage loses a hit per melee hit and fades at none left.
    #[tokio::test]
    async fn incoming_hit_counters_fade_their_buffs() {
        let (mut s, client, npc) = world();
        let mut a = ds_spell(950, 254, 0, 0);
        a.numhits_type = NUMHIT_INCOMING_HIT_SUCCESS;
        let mut b = ds_spell(951, 254, 0, 0);
        b.numhits_type = NUMHIT_INCOMING_DAMAGE;
        s.spells.insert_for_test(a);
        s.spells.insert_for_test(b);
        buff_at(&mut s, client, 0, 950, |r| r.numhits = 2);
        buff_at(&mut s, client, 1, 951, |r| r.numhits = 1);
        s.apply_melee_damage(npc, client, &hit(5)).await;
        assert!(s.entity.clients[&client].buffs.slots[0].is_some());
        assert!(
            s.entity.clients[&client].buffs.slots[1].is_none(),
            "one damage hit"
        );
        s.apply_melee_damage(npc, client, &hit(5)).await;
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_none(),
            "two hits"
        );
    }

    fn hits_left(s: &Server, id: u16, slot: usize) -> Option<u32> {
        s.entity
            .mob_ref(id)?
            .buffs
            .slots
            .get(slot)?
            .as_ref()
            .map(|b| b.row.numhits)
    }

    fn counting(id: u16, kind: i32) -> SpellData {
        let mut c = ds_spell(id, 254, 0, 0);
        c.numhits_type = kind;
        c
    }

    /// Every melee swing is counted by the buffs that count attempts, on both sides; only a swing
    /// that does damage is counted by the buffs that count hits. A client is shown what is left.
    #[tokio::test]
    async fn melee_swings_and_hits_are_counted_on_both_sides() {
        let (mut s, client, npc) = world();
        for (id, kind) in [
            (960, NUMHIT_INCOMING_HIT_ATTEMPTS),
            (961, NUMHIT_INCOMING_HIT_SUCCESS),
            (962, NUMHIT_OUTGOING_HIT_ATTEMPTS),
            (963, NUMHIT_OUTGOING_HIT_SUCCESS),
        ] {
            s.spells.insert_for_test(counting(id, kind));
        }
        buff_at(&mut s, client, 0, 960, |r| r.numhits = 3);
        buff_at(&mut s, client, 1, 961, |r| r.numhits = 3);
        buff_at(&mut s, npc, 0, 962, |r| r.numhits = 3);
        buff_at(&mut s, npc, 1, 963, |r| r.numhits = 3);
        // a miss: an attempt on both sides, a hit on neither
        s.deliver_hit(npc, client, hit(0), None).await;
        assert_eq!(hits_left(&s, client, 0), Some(2));
        assert_eq!(hits_left(&s, client, 1), Some(3));
        assert_eq!(hits_left(&s, npc, 0), Some(2));
        assert_eq!(hits_left(&s, npc, 1), Some(3));
        // the client is shown the new count of the one buff
        let c = &s.entity.clients[&client];
        let (_, packet) = c
            .outbox
            .iter()
            .rev()
            .find(|(op, _)| *op == eq_rof2::ops::OP_BuffCreate)
            .expect("the hit count packet");
        let head: eq_rof2::structs::emu::BuffIcon_Struct =
            eq_rof2::pod::read_at(packet, 0).unwrap();
        assert_eq!((head.count, head.all_buffs), (1, 0));
        let entry: eq_rof2::structs::emu::BuffIconEntry_Struct = eq_rof2::pod::read_at(
            packet,
            eq_rof2::pod::size::<eq_rof2::structs::emu::BuffIcon_Struct>(),
        )
        .unwrap();
        assert_eq!(
            (entry.buff_slot, entry.spell_id, entry.num_hits),
            (0, 960, 2)
        );
        // a hit: all four
        s.deliver_hit(npc, client, hit(5), None).await;
        assert_eq!(hits_left(&s, client, 0), Some(1));
        assert_eq!(hits_left(&s, client, 1), Some(2));
        assert_eq!(hits_left(&s, npc, 0), Some(1));
        assert_eq!(hits_left(&s, npc, 1), Some(2));
        // the last attempt fades the two buffs that count attempts
        s.deliver_hit(npc, client, hit(-1), None).await;
        assert_eq!(hits_left(&s, client, 0), None);
        assert_eq!(hits_left(&s, npc, 0), None);
        assert_eq!(hits_left(&s, client, 1), Some(2));
        assert_eq!(hits_left(&s, npc, 1), Some(2));
    }

    /// A detrimental spell is counted by the caster's buffs that count outgoing spells and the
    /// target's that count incoming ones, when it lands and when it is resisted; a beneficial
    /// spell is not counted.
    #[tokio::test]
    async fn detrimental_spells_are_counted_landed_or_resisted() {
        let (mut s, client, npc) = world();
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[]));
        s.spells
            .insert_for_test(counting(970, NUMHIT_OUTGOING_SPELLS));
        s.spells
            .insert_for_test(counting(971, NUMHIT_INCOMING_SPELLS));
        buff_at(&mut s, client, 0, 970, |r| r.numhits = 3);
        buff_at(&mut s, npc, 0, 971, |r| r.numhits = 3);
        let mut hurt = nuke();
        hurt.formula.effect_id[0] = 0;
        hurt.formula.formula[0] = 100;
        hurt.formula.base_value[0] = -10;
        let m = s.spell_mob(client).unwrap();
        s.land_spell(client, npc, &m, &hurt).await;
        assert_eq!(hits_left(&s, client, 0), Some(2));
        assert_eq!(hits_left(&s, npc, 0), Some(2));
        // a beneficial spell
        let mut heal = sp(11);
        heal.formula.effect_id[0] = 0;
        heal.formula.formula[0] = 100;
        heal.formula.base_value[0] = 10;
        heal.formula.good_effect = 1;
        heal.formula.detrimental = false;
        s.land_spell(client, npc, &m, &heal).await;
        assert_eq!(hits_left(&s, client, 0), Some(2));
        assert_eq!(hits_left(&s, npc, 0), Some(2));
        // resisted: a magic spell against an NPC that resists everything
        let mut resisted = hurt.clone();
        resisted.id = 12;
        resisted.formula.resist_type = 1;
        resisted.formula.resist_difficulty = 10_000;
        s.land_spell(client, npc, &m, &resisted).await;
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, b)| *op == eq_rof2::ops::OP_SpecialMesg
                    && b.windows(8).any(|w| w == b"resisted")),
            "the spell was resisted"
        );
        assert_eq!(hits_left(&s, client, 0), Some(1));
        assert_eq!(hits_left(&s, npc, 0), Some(1));
    }

    /// A focus buff that counts hits (`MatchingSpells`) counts each cast it improves, at the point
    /// where the focus is used, and not a buff tick.
    #[tokio::test]
    async fn a_focus_buff_counts_the_casts_it_improves() {
        let (mut s, client, _npc) = world();
        s.rules.set("Spells:BaseCritChance", "0");
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[]));
        let mut damage = focus_of(980, IMPROVED_DAMAGE, 20, 0);
        damage.numhits_type = 7;
        let mut haste = focus_of(981, INCREASE_SPELL_HASTE, 10, 0);
        haste.numhits_type = 7;
        s.spells.insert_for_test(damage);
        s.spells.insert_for_test(haste);
        buff_at(&mut s, client, 0, 980, |r| r.numhits = 2);
        buff_at(&mut s, client, 1, 981, |r| r.numhits = 2);
        let n = nuke();
        // a tick does not count
        assert_eq!(s.act_dot_damage(client, &n, -100, client), -120);
        assert_eq!(hits_left(&s, client, 0), Some(2));
        // the caster's Mob is built without counting
        let m = s.spell_mob_for(client, &n).unwrap();
        assert_eq!(m.focus[focus::SPELL_HASTE], 10);
        assert_eq!(hits_left(&s, client, 1), Some(2));
        // a direct hit counts the damage focus, the start of a cast the haste focus
        assert_eq!(s.act_spell_damage(client, &n, -100), -120);
        assert_eq!(hits_left(&s, client, 0), Some(1));
        s.count_focus_hit(client, FocusKind::Haste, &n);
        assert_eq!(hits_left(&s, client, 1), Some(1));
        // a spell the focus does not improve is not counted
        let mut heal = sp(11);
        heal.formula.classes = [10; 16];
        heal.formula.classes[7] = 255;
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 100);
        assert_eq!(hits_left(&s, client, 0), Some(1));
        // the last hit: the improved cast, then the buff is gone
        assert_eq!(s.act_spell_damage(client, &n, -100), -120);
        assert_eq!(hits_left(&s, client, 0), None);
        assert_eq!(s.act_spell_damage(client, &n, -100), -100);
    }

    /// The casting focuses reach the formulas through the caster's Mob: the cast time percent
    /// beyond the haste cap (500) and the milliseconds off (501), the ticks added to a buff (287),
    /// the resist rate (126) and the base effects (413).
    #[test]
    fn the_casting_focuses_reach_the_formulas() {
        let (mut s, client, _npc) = world();
        for (slot, (effect, base)) in [(500, 20), (501, 300), (287, 2), (126, 10), (413, 30)]
            .into_iter()
            .enumerate()
        {
            let id = 990 + slot as u16;
            s.spells.insert_for_test(focus_of(id, effect, base, 0));
            buff_at(&mut s, client, slot, id, |_| {});
        }
        let n = nuke();
        let m = s.spell_mob_for(client, &n).unwrap();
        assert_eq!(m.focus[focus::FC_CAST_TIME_MOD2], 20);
        assert_eq!(m.focus[focus::FC_CAST_TIME_AMT], 300);
        assert_eq!(m.focus[focus::SPELL_DUR_BY_TIC], 2);
        assert_eq!(m.focus[focus::RESIST_RATE], 10);
        assert_eq!(m.focus[focus::FC_BASE_EFFECTS], 30);
        assert!(m.base_effect_focus);
        // 2000 ms, 20 percent off, then 300 ms
        assert_eq!(
            s.rules
                .f()
                .act_spell_casttime(&m, &s.rules.formula, &n.formula, 2000),
            1300
        );
        // ten ticks and two more
        assert_eq!(s.rules.f().act_spell_duration(&m, n.id, &n.formula, 10), 12);
    }

    /// The buffs behind the resist focuses count the spells that are checked against them: the
    /// caster's resist rate (126) and the target's own FcResistIncoming (510).
    #[tokio::test]
    async fn the_resist_focuses_count_the_spells_they_are_read_for() {
        let (mut s, client, npc) = world();
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[]));
        let mut rate = focus_of(990, 126, 10, 0);
        rate.numhits_type = 7;
        let mut incoming = focus_of(991, 510, 10, 0);
        incoming.numhits_type = 7;
        s.spells.insert_for_test(rate);
        s.spells.insert_for_test(incoming);
        buff_at(&mut s, client, 0, 990, |r| r.numhits = 3);
        buff_at(&mut s, npc, 0, 991, |r| r.numhits = 3);
        let mut hurt = nuke();
        hurt.formula.effect_id[0] = 0;
        hurt.formula.formula[0] = 100;
        hurt.formula.base_value[0] = -10;
        // no resist type: no check, nothing counted
        let m = s.spell_mob_for(client, &hurt).unwrap();
        s.land_spell(client, npc, &m, &hurt).await;
        assert_eq!(hits_left(&s, client, 0), Some(3));
        assert_eq!(hits_left(&s, npc, 0), Some(3));
        hurt.formula.resist_type = 1;
        s.land_spell(client, npc, &m, &hurt).await;
        assert_eq!(hits_left(&s, client, 0), Some(2));
        assert_eq!(hits_left(&s, npc, 0), Some(2));
    }

    /// The reagent focus (131): a cast that passes its roll needs and uses no reagents.
    #[tokio::test]
    async fn the_reagent_focus_lets_a_cast_keep_its_reagents() {
        let (mut s, client, npc) = world();
        s.zone.as_mut().unwrap().can_combat = true;
        s.rules.set("Spells:BaseCritChance", "0");
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.pp.race = 1;
            c.mana = 500;
            c.max_mana = 500;
            c.pp.mem_spells[0] = 10;
        }
        let mut hurt = nuke();
        hurt.formula.effect_id[0] = 0;
        hurt.formula.formula[0] = 100;
        hurt.formula.base_value[0] = -10;
        hurt.formula.target_type = 5;
        hurt.formula.buff_duration = 0;
        hurt.formula.buff_duration_formula = 0;
        hurt.range = 200.0;
        hurt.components[0] = 9999;
        hurt.component_counts[0] = 1;
        s.spells.insert_for_test(hurt);
        let mut request: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        request.spell_id = 10;
        request.inventoryslot = 0xFFFF;
        request.target_id = u32::from(npc);
        let packet = eq_rof2::pod::to_vec(&request);
        let cast = async |s: &mut Server| {
            // (no fizzle, and the focus's roll passes)
            s.zone.as_mut().unwrap().spawns.random =
                Box::new(crate::random::Scripted::new(&[1000.0; 8]));
            s.handle_cast_spell(client, &packet).await;
            s.entity.npcs[&npc].current_hp
        };
        // the reagent is missing: the cast does not land
        assert_eq!(cast(&mut s).await, 1000);
        s.spells.insert_for_test(focus_of(992, 131, 100, 0));
        buff_at(&mut s, client, 0, 992, |_| {});
        assert_eq!(cast(&mut s).await, 990);
    }
}
