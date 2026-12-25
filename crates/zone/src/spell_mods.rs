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
/// `NumHit::IncomingHitAttempts`, `OutgoingHitAttempts`, `OutgoingHitSuccess`
pub(crate) const NUMHIT_INCOMING_HIT_ATTEMPTS: i32 = 1;
pub(crate) const NUMHIT_OUTGOING_HIT_ATTEMPTS: i32 = 2;
pub(crate) const NUMHIT_OUTGOING_HIT_SUCCESS: i32 = 5;
/// `NumHit::IncomingSpells`, `OutgoingSpells`: a detrimental spell landed or resisted (`SpellOnTarget`)
pub(crate) const NUMHIT_INCOMING_SPELLS: i32 = 3;
pub(crate) const NUMHIT_OUTGOING_SPELLS: i32 = 4;
const MITIGATE_DOT: i32 = 450;
const MELEE_THRESHOLD_GUARD: i32 = 451;
const SPELL_THRESHOLD_GUARD: i32 = 452;
/// `DMG_RUNE`: the damage shown for a hit a rune took whole
const DMG_RUNE: i64 = -6;
const DAMAGE_SHIELD: i32 = 59;
const REVERSE_DS: i32 = 121;
pub(crate) const SPELL_DAMAGE_SHIELD: i32 = 157;
const DS_MITIGATION_AMOUNT: i32 = 467;
const DS_MITIGATION_PERCENT: i32 = 468;
/// Chat::DamageShield
const DAMAGE_SHIELD_COLOR: u32 = 329;
/// OTHER_HIT_NONMELEE
const OTHER_HIT_NONMELEE: u32 = 434;
const ABSORB_MAGIC: i32 = 78;

const IMPROVED_DAMAGE: i32 = 124;
const IMPROVED_HEAL: i32 = 125;
const INCREASE_SPELL_HASTE: i32 = 127;
const INCREASE_SPELL_DURATION: i32 = 128;
const INCREASE_RANGE: i32 = 129;
const REDUCE_MANA_COST: i32 = 132;
const IMPROVED_DAMAGE2: i32 = 461;
const FF_OVERRIDE_NOT_FOCUSABLE: i32 = 460;
/// Chat::FocusEffect
const FOCUS_EFFECT_COLOR: u32 = 333;

thread_local! {
    /// Which foci `spell_mob_for` reads now: `(true, kinds)` only those, `(false, kinds)` all but those. A read says
    /// "Your X feels alive with power." and takes a hit of a hit-limited buff, so a cast reads each once, when upstream
    /// asks for its number: the cast time's at DoCastSpell, the rest from SpellFinished on.
    static FOCUS_READS: std::cell::Cell<Option<(bool, &'static [FocusKind])>> =
        const { std::cell::Cell::new(None) };
}

/// The foci DoCastSpell reads (`GetActSpellCasttime`, spells.cpp:372-385), the only ones read as a cast begins.
pub(crate) const CAST_TIME_FOCI: &[FocusKind] = &[
    FocusKind::Haste,
    FocusKind::CastTimeMod2,
    FocusKind::CastTimeAmt,
];

/// The foci a cast reads as it begins: an instant spell's none (`if (cast_time)`, spells.cpp:377-382).
pub(crate) fn cast_time_foci(cast_time: u32) -> &'static [FocusKind] {
    if cast_time == 0 { &[] } else { CAST_TIME_FOCI }
}

/// Run `f` with the focus reads limited to (`only`) or without (`!only`) the `kinds`.
pub(crate) fn with_focus_reads<T>(
    only: bool,
    kinds: &'static [FocusKind],
    f: impl FnOnce() -> T,
) -> T {
    let before = FOCUS_READS.replace(Some((only, kinds)));
    let out = f();
    FOCUS_READS.set(before);
    out
}

fn focus_read_now(kind: FocusKind) -> bool {
    FOCUS_READS
        .get()
        .is_none_or(|(only, kinds)| kinds.contains(&kind) == only)
}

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
    Damage,
    Heal,
    Haste,
    Duration,
    Range,
    ManaCost,
    /// `focusPetPower` (SE_PetPowerIncrease)
    PetPower,
    /// `focusSwarmPetDuration` (SE_SwarmPetDuration, milliseconds)
    SwarmPetDuration,
    /// SE_FcDamageAmt (286), SE_FcDamageAmt2 (462), SE_Fc_Amplify_Amt (508): flat damage
    FcDamageAmt,
    FcDamageAmt2,
    FcAmplifyAmt,
    /// SE_Fc_Amplify_Mod (507), SE_FcDamagePctCrit (302): percent damage
    FcAmplifyMod,
    FcDamagePctCrit,
    /// SE_FcDamageAmtCrit (303)
    FcDamageAmtCrit,
    /// SE_FcSpellVulnerability (296), SE_Fc_Spell_Damage_Pct_IncomingPC (483): on the target
    Vulnerability,
    DamagePctIncomingPc,
    /// SE_FcDamageAmtIncoming (297), SE_Fc_Spell_Damage_Amt_IncomingPC (484): on the target
    DamageAmtIncoming,
    DamageAmtIncomingPc,
    /// SE_FcHealAmt (392), 393 / 394 / 395 (incoming: on the target), 396
    FcHealAmt,
    HealPctIncoming,
    HealAmtIncoming,
    HealPctCritIncoming,
    FcHealAmtCrit,
    /// SE_FcTwincast (399), SE_FcMute (357), SE_BlockNextSpellFocus (335)
    Twincast,
    Mute,
    BlockNextSpell,
    /// SE_ReduceReagentCost (131), SE_SpellHateMod (130)
    ReagentCost,
    HateMod,
    /// SE_SpellDurationIncByTic (287), SE_Fc_CastTimeMod2 (500), SE_Fc_CastTimeAmt (501), SE_SpellResistReduction
    /// (126), SE_Fc_ResistIncoming (510): read by the formulas through the caster's / target's `Mob.focus`
    DurByTic,
    CastTimeMod2,
    CastTimeAmt,
    ResistRate,
    ResistIncoming,
    /// SE_FcBaseEffects (413)
    BaseEffects,
    /// SE_ReduceReuseTimer (310): seconds off a spell's recast
    ReduceRecast,
    /// SE_FcStunTimeMod (133): percent longer stuns of a client caster
    StunTime,
    /// SE_TriggerOnCast (339): the spell to cast (the effect's limit value) when its chance rolls
    TriggerOnCast,
    /// SE_Fc_Cast_Spell_On_Land (481): on the target, the spell (limit value) it casts when hit
    CastSpellOnLand,
    /// SE_FcLimitUse (420, numhits percent) and SE_FcIncreaseNumHits (421, flat numhits) on a buff the caster lands
    LimitUse,
    IncreaseNumHits,
    /// SE_FcTimerRefresh (389) and SE_FcTimerLockout (390): read from the casting spell's own effects, per memorized spell
    TimerRefresh,
    TimerLockout,
    /// SE_SympatheticProc (383): the focus passes its limits (the proc is the effect's limit value)
    SympatheticProc,
}

impl FocusKind {
    /// `Mob::IsFocusEffect`: the effects a focus kind is made of
    fn effects(self) -> &'static [i32] {
        match self {
            FocusKind::Damage => &[IMPROVED_DAMAGE, IMPROVED_DAMAGE2],
            FocusKind::Heal => &[IMPROVED_HEAL],
            FocusKind::Haste => &[INCREASE_SPELL_HASTE],
            FocusKind::Duration => &[INCREASE_SPELL_DURATION],
            FocusKind::Range => &[INCREASE_RANGE],
            FocusKind::ManaCost => &[REDUCE_MANA_COST],
            FocusKind::PetPower => &[167],
            FocusKind::SwarmPetDuration => &[398],
            FocusKind::FcDamageAmt => &[286],
            FocusKind::FcDamageAmt2 => &[462],
            FocusKind::FcAmplifyAmt => &[508],
            FocusKind::FcAmplifyMod => &[507],
            FocusKind::FcDamagePctCrit => &[302],
            FocusKind::FcDamageAmtCrit => &[303],
            FocusKind::Vulnerability => &[296],
            FocusKind::DamagePctIncomingPc => &[483],
            FocusKind::DamageAmtIncoming => &[297],
            FocusKind::DamageAmtIncomingPc => &[484],
            FocusKind::FcHealAmt => &[392],
            FocusKind::HealPctIncoming => &[393],
            FocusKind::HealAmtIncoming => &[394],
            FocusKind::HealPctCritIncoming => &[395],
            FocusKind::FcHealAmtCrit => &[396],
            FocusKind::Twincast => &[399],
            FocusKind::Mute => &[357],
            FocusKind::BlockNextSpell => &[335],
            FocusKind::ReagentCost => &[131],
            FocusKind::HateMod => &[130],
            FocusKind::DurByTic => &[287],
            FocusKind::CastTimeMod2 => &[500],
            FocusKind::CastTimeAmt => &[501],
            FocusKind::ResistRate => &[126],
            FocusKind::ResistIncoming => &[510],
            FocusKind::BaseEffects => &[413],
            FocusKind::ReduceRecast => &[310],
            FocusKind::StunTime => &[133],
            FocusKind::TriggerOnCast => &[339],
            FocusKind::CastSpellOnLand => &[481],
            FocusKind::LimitUse => &[420],
            FocusKind::IncreaseNumHits => &[421],
            FocusKind::TimerRefresh => &[389],
            FocusKind::TimerLockout => &[390],
            FocusKind::SympatheticProc => &[383],
        }
    }

    /// (Mob::CanFocusUseRandomEffectivenessByType)
    /// `CanFocusUseRandomEffectivenessByType`
    fn random_effectiveness(self) -> bool {
        matches!(
            self,
            FocusKind::Damage
                | FocusKind::Heal
                | FocusKind::ManaCost
                | FocusKind::ResistRate
                | FocusKind::FcDamagePctCrit
                | FocusKind::ReagentCost
                | FocusKind::HateMod
                | FocusKind::Vulnerability
                | FocusKind::DamagePctIncomingPc
                | FocusKind::HealPctIncoming
                | FocusKind::HealPctCritIncoming
        )
    }

    /// `Mob::IsTargetedFocusEffect`: the focus is read on the target of the spell (an NPC's buffs count for it
    /// whatever `Spells:NPC_UseFocusFromSpells` says).
    pub(crate) fn targeted(self) -> bool {
        matches!(
            self,
            FocusKind::Vulnerability
                | FocusKind::DamagePctIncomingPc
                | FocusKind::DamageAmtIncoming
                | FocusKind::DamageAmtIncomingPc
                | FocusKind::HealAmtIncoming
                | FocusKind::HealPctCritIncoming
                | FocusKind::HealPctIncoming
        )
    }

    /// The effect sets its base value outright (CalcFocusEffect's `value = base_value`), the last slot wins.
    fn assigns(self) -> bool {
        !matches!(
            self,
            FocusKind::Damage
                | FocusKind::Heal
                | FocusKind::Haste
                | FocusKind::Duration
                | FocusKind::Range
                | FocusKind::ManaCost
                | FocusKind::PetPower
                | FocusKind::SwarmPetDuration
                | FocusKind::ReagentCost
                | FocusKind::HateMod
                | FocusKind::BlockNextSpell
                | FocusKind::DurByTic
                | FocusKind::CastTimeMod2
                | FocusKind::CastTimeAmt
                | FocusKind::ResistRate
                | FocusKind::ResistIncoming
                | FocusKind::FcAmplifyMod
        )
    }

    /// The eqstr of the "your item ..." message (`Mob::GetFocusEffect`); `used` = the focus gave something.
    fn message(self, used: bool) -> u32 {
        match self {
            FocusKind::Haste => 12444,
            FocusKind::ManaCost => 1230,
            FocusKind::Duration => 1236,
            FocusKind::Damage if used => 1235,
            FocusKind::Damage => 1234,
            FocusKind::Range => 1231,
            FocusKind::Heal if used => 1232,
            FocusKind::Heal => 1233,
            FocusKind::HateMod => 9074,     // GLOWS_BLUE
            FocusKind::ReagentCost => 1238, // BEGINS_TO_SHINE
            // BEGINS_TO_GLOW, the default of the switch
            _ => 422,
        }
    }
}

/// `Mob::IsFocusEffect` for an AA effect: the effects that are a focus of some kind.
fn is_focus_effect(id: i32) -> bool {
    matches!(
        id,
        124 | 125
            | 127
            | 128
            | 129
            | 130
            | 131
            | 132
            | 133
            | 167
            | 286
            | 287
            | 296
            | 297
            | 302
            | 303
            | 310
            | 335
            | 339
            | 357
            | 383
            | 389
            | 390
            | 392
            ..=396
                | 398
                | 399
                | 413
                | 420
                | 421
                | 461
                | 462
                | 481
                | 483
                | 484
                | 500
                | 501
                | 507
                | 508
                | 510
                | 126
    )
}

/// A focus spell and the name of the item it comes from (None: a buff).
type Focus = (u16, Option<Vec<u8>>);

/// One effect slot of a focus spell or an AA rank: effect id, base value, limit value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusEff {
    pub id: i32,
    pub base: i32,
    pub limit: i32,
    /// the effect's max value (SE 415 reads it as the item slot mask)
    pub max: i32,
}

/// The effects of a spell as focus effects.
pub fn spell_effs(s: &SpellData) -> Vec<FocusEff> {
    (0..s.formula.effect_id.len())
        .map(|i| FocusEff {
            id: s.formula.effect_id[i],
            base: s.formula.base_value[i],
            limit: s.limit_value[i],
            max: s.formula.max_value[i],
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
    /// the focus is read for a cast from an item click: the item's (ItemType, SubType, Slots) when it is found
    pub item_click: Option<Option<(i32, i32, i32)>>,
    /// `GetLevel()` of the caster (SE 140 `LimitMinDur` works out the spell's duration for it)
    pub caster_level: i32,
    /// who cast the spell the focus is read for (id, class), when the call names them (the target-side foci)
    pub spell_caster: Option<(u16, u8)>,
    /// who cast the buff the focus comes from (0 for an item or an AA)
    pub buff_caster: u16,
    /// SE 511 `Ff_FocusTimerMin`: (the mob that owns the timer, the focus spell id, or the negative AA rank id)
    pub timer: Option<(u16, i32)>,
    /// (`IsCombatSkill`, `IsCombatProc`) of the target spell, for SE 311 `LimitCombatSkills`
    pub combat: (bool, bool),
}

const LIMIT_COMBAT_SKILLS: i32 = 311;
const LIMIT_MANA_MIN: i32 = 348;
const LIMIT_SPELL_GROUP: i32 = 385;
const LIMIT_MANA_MAX: i32 = 391;
const LIMIT_SPELL_CLASS: i32 = 403;
const LIMIT_SPELL_SUBCLASS: i32 = 404;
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
    use eq_formulas::Formulas as _;
    let t = &target.formula;
    // include limits of one kind: (exists, found)
    let mut inc = [(false, false); 9];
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
                if base >= 0 {
                    include(0, t.resist_type == base);
                } else if t.resist_type == -base {
                    return None;
                }
            }
            136 => {
                if base >= 0 {
                    include(1, t.target_type == base);
                } else if t.target_type == -base {
                    return None;
                }
            }
            137 => {
                let has = |x: i32| t.effect_id.contains(&x);
                // base 0 is SE_CurrentHP, an effect to include (a negative base excludes)
                if base >= 0 {
                    include(2, has(base));
                } else if has(-base) {
                    return None;
                }
            }
            138 => {
                // 0 = detrimental only, 1 = beneficial only (another value limits nothing)
                if (base == 0 && !t.detrimental) || (base == 1 && t.detrimental) {
                    return None;
                }
            }
            139 => {
                if base >= 0 {
                    include(3, i32::from(target.id) == base);
                } else if i32::from(target.id) == -base {
                    return None;
                }
            }
            // SE_LimitMinDur: the duration the spell has at the caster's level (`CalcBuffDuration_formula(GetLevel(), ..)`)
            140 if base
                > eq_formulas::Vanilla.calc_buff_duration_formula(
                    who.caster_level,
                    t.buff_duration_formula as i32,
                    t.buff_duration as i32,
                ) =>
            {
                return None;
            }
            141 => {
                // 0 = not on instant spells, 1 = only on instant spells
                if (base == 1 && !instant) || (base == 0 && instant) {
                    return None;
                }
            }
            142 if who.level.is_some_and(|level| level < base) => return None,
            // the C++ compares with `(uint16) base`
            143 if i64::from(t.cast_time) < i64::from(base as u16) => return None,
            144 if i64::from(t.cast_time) > i64::from(base as u16) => return None,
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
            // SE_LimitCombatSkills: 0 keeps disciplines and procs out, 1 keeps everything else out (the C++ tests
            // `!IsCombatSkill || !IsCombatProc` for it, so a 1 only lets a spell through that is both)
            LIMIT_COMBAT_SKILLS => {
                if (base == 0 && (who.combat.0 || who.combat.1))
                    || (base == 1 && (!who.combat.0 || !who.combat.1))
                {
                    return None;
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
            LIMIT_SPELL_CLASS => {
                if base < 0 {
                    if -base == target.spell_class {
                        return None;
                    }
                } else {
                    include(6, base == target.spell_class);
                }
            }
            LIMIT_SPELL_SUBCLASS => {
                if base < 0 {
                    if -base == target.spell_subclass {
                        return None;
                    }
                } else {
                    include(7, base == target.spell_subclass);
                }
            }
            // SE 415 FFItemClass: includes / excludes item clicks by ItemType and SubType
            415 => {
                match who.item_click {
                    Some(Some((item_type, sub_type, slots))) => {
                        if base < -1 {
                            let mut exclude = true;
                            if base != -1000 && base != -(item_type + 100) {
                                exclude = false;
                            }
                            if e.limit >= 0 && e.limit != sub_type {
                                exclude = false;
                            }
                            if e.max >= 0 && e.max != slots {
                                exclude = false;
                            }
                            if exclude {
                                return None;
                            }
                        } else {
                            let mut include = true;
                            if base >= 0 && base != item_type {
                                include = false;
                            }
                            if e.limit >= 0 && e.limit != sub_type {
                                include = false;
                            }
                            if e.max >= 0 && e.max != slots {
                                include = false;
                            }
                            inc[8].0 = true;
                            inc[8].1 |= include;
                        }
                    }
                    // an item click whose item is gone: no verdict
                    Some(None) => {}
                    // only item clicks may use this focus
                    None if base >= -1 => return None,
                    None => {}
                }
            }
            // SE_LimitUseMin / SE_LimitUseType: the spell's numhits and their type
            422 if base > target.numhits => return None,
            423 if base != target.numhits_type => return None,
            479 | 480 => {
                // the spell's first slot with the effect named by the limit value
                if let Some(i) = t.effect_id.iter().position(|&x| x == e.limit) {
                    let v = t.base_value[i];
                    if (e.id == 479 && v < base) || (e.id == 480 && v > base) {
                        return None;
                    }
                }
            }
            485 if who
                .spell_caster
                .is_some_and(|(_, c)| !pass_limit_class(base, c)) =>
            {
                return None;
            }
            486 if who.spell_caster.is_some_and(|(id, _)| {
                (base == 0 && who.buff_caster == id) || (base == 1 && who.buff_caster != id)
            }) =>
            {
                return None;
            }
            490 if i64::from(t.recast_time) < i64::from(base) => return None,
            491 if i64::from(t.recast_time) > i64::from(base) => return None,
            492 if t.endurance_cost < base => return None,
            493 if t.endurance_cost > base => return None,
            495 if i64::from(base) > i64::from(t.buff_duration) => return None,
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
        item_click: None,
        caster_level: 0,
        spell_caster: None,
        buff_caster: 0,
        timer: None,
        combat: (
            target.formula.mana == 0
                && (target.formula.endurance_cost != 0 || target.formula.endurance_upkeep != 0),
            false,
        ),
    };
    // class / race limits need the caster: tests of the other limits pass none
    let effs: Vec<FocusEff> = spell_effs(focus)
        .into_iter()
        .filter(|e| e.id != LIMIT_CLASS && e.id != LIMIT_RACE)
        .collect();
    focus_limits(&effs, target, &who).is_some()
}

/// (Mob::GetFocusRandomEffectivenessValue)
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

impl Server {
    /// One random int from the zone's generator (0 base without a zone).
    fn focus_rng(&mut self, lo: i32, hi: i32) -> i32 {
        self.zone
            .as_mut()
            .map_or(lo, |z| z.spawns.random.int(lo, hi))
    }

    /// (Mob::CalcFocusEffect / Mob::CalcAAFocus)
    /// `CalcFocusEffect` / `CalcAAFocus` for the effects of one focus: its value for `kind` when the
    /// limits pass.
    fn calc_focus(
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
        // an AA rank's limits are checked per focus effect (`aa_focus_value`)
        let level_modifier = if aa {
            100
        } else {
            let Some(m) = focus_limits(effs, target, who) else {
                return 0;
            };
            m
        };
        // Mob::IsFocusProcLimitTimerActive
        // SE 511 Ff_FocusTimerMin: the focus is off while its timer runs, and starts it when it applies
        let timer_ms = effs.iter().find(|e| e.id == 511).map_or(0, |e| e.limit);
        if let (Some((mob, key)), true) = (who.timer, effs.iter().any(|e| e.id == 511))
            && self.entity.mob_mut(mob).is_some_and(|m| {
                m.casting
                    .focus_timers
                    .get_mut(&key)
                    .is_some_and(|t| t.remaining() > 0)
            })
        {
            return 0;
        }
        // haste, cast time and recast foci of an item click need an SE 415 limit (`try_apply_to_item_click`)
        if who.item_click.is_some()
            && matches!(
                kind,
                FocusKind::Haste
                    | FocusKind::CastTimeMod2
                    | FocusKind::CastTimeAmt
                    | FocusKind::ReduceRecast
            )
            && !effs.iter().any(|e| e.id == 415)
            && effs.iter().any(|e| kind.effects().contains(&e.id))
        {
            return 0;
        }
        // SE_CastonFocusEffect (407): once the limits pass, the focus's owner casts the named spell on itself
        // (not the spell being focused); it waits for the next spell pass like the fade casts
        if let Some((mob, _)) = who.timer
            && let Some(cast) = effs.iter().rev().find(|e| e.id == 407 && e.base > 0)
            && u16::try_from(cast.base)
                .is_ok_and(|c| c != target.id && self.valid_spell(i32::from(c)))
        {
            self.fade_casts.push((mob, cast.base as u16));
        }
        // `CalcAAFocus`: an AA rank may hold several focus effects, each followed by its own limits
        let (value, level_modifier) = if aa {
            match self.aa_focus_value(kind, effs, target, who) {
                Some(v) => v,
                None => return 0,
            }
        } else {
            (
                self.focus_value(kind, effs, target, best_focus, false).0,
                level_modifier,
            )
        };
        // Mob::SetFocusProcLimitTimer
        // the best-focus pass only picks; the rolled pass that follows starts the timer
        if timer_ms > 0
            && !best_focus
            && let Some((mob, key)) = who.timer
            && let Some(m) = self.entity.mob_mut(mob)
        {
            m.casting
                .focus_timers
                .insert(key, crate::timer::Timer::new(timer_ms as u32));
        }
        (i64::from(value) * i64::from(level_modifier) / 100) as i32
    }

    /// The value of the `kind` effects among `effs` (the switch of `CalcFocusEffect` / `CalcAAFocus` without the
    /// limits), and whether an AA's SE_TriggerOnCast roll failed (`CalcAAFocus` then marks the limits failed).
    fn focus_value(
        &mut self,
        kind: FocusKind,
        effs: &[FocusEff],
        target: &SpellData,
        best_focus: bool,
        aa: bool,
    ) -> (i32, bool) {
        let mut value = 0i32;
        let mut failed = false;
        for e in effs {
            if !kind.effects().contains(&e.id) {
                continue;
            }
            match kind {
                FocusKind::Damage | FocusKind::Heal | FocusKind::ManaCost if !aa => {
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
                FocusKind::ManaCost => value = e.base,
                // the spell versions roll between the base and the limit (`GetFocusRandomEffectivenessValue`)
                FocusKind::ReagentCost
                | FocusKind::ResistRate
                | FocusKind::Vulnerability
                | FocusKind::DamagePctIncomingPc
                | FocusKind::HealPctIncoming
                | FocusKind::HealPctCritIncoming
                | FocusKind::HateMod
                    if !aa =>
                {
                    value = if kind == FocusKind::HateMod
                        && self.rules.b("Spells:UseClassicSpellFocus")
                    {
                        if best_focus {
                            e.base
                        } else {
                            self.focus_rng(1, e.base)
                        }
                    } else if kind == FocusKind::ReagentCost
                        && self.rules.b("Spells:UseClassicSpellFocus")
                    {
                        value.max(e.base)
                    } else {
                        random_effectiveness_value(e.base, e.limit, best_focus, |a, b| {
                            self.focus_rng(a, b)
                        })
                    };
                }
                // an AA rank's hate mod: the largest raise or the largest cut
                FocusKind::HateMod => {
                    if value == 0 || (value > 0 && e.base > value) || (value < 0 && e.base < value)
                    {
                        value = e.base;
                    }
                }
                FocusKind::BlockNextSpell => {
                    if self.roll_percent(i64::from(e.base)) {
                        value = 1;
                    }
                }
                // SE_TwinCastBlocker (39) in the spell takes the twincast away
                FocusKind::Twincast => {
                    if !target.formula.effect_id.contains(&39) {
                        value = e.base;
                    }
                }
                FocusKind::ReduceRecast => value = e.base / 1000,
                // CalcFocusEffect gives the focus spell's id: here only whether it passed
                FocusKind::SympatheticProc => value = 100,
                FocusKind::TriggerOnCast | FocusKind::CastSpellOnLand => {
                    if self.roll_percent(i64::from(e.base)) {
                        value = e.limit;
                    } else {
                        value = 0;
                        failed |= aa && kind == FocusKind::TriggerOnCast;
                    }
                }
                k if k.assigns() => value = e.base,
                _ => {
                    if e.base > value {
                        value = e.base;
                    }
                }
            }
        }
        (value, failed)
    }

    /// `CalcAAFocus`'s walk over the effects of one rank. Each focus effect starts a segment with the limits that
    /// follow it (the limits before the first focus belong to it). When a segment fails (a limit, or the
    /// SE_TriggerOnCast roll) the next segment starts afresh; the first segment that passes ends the walk, with its
    /// value, even if it holds nothing of `kind`. `None`: the focus gives nothing, else (value, level modifier).
    fn aa_focus_value(
        &mut self,
        kind: FocusKind,
        effs: &[FocusEff],
        target: &SpellData,
        who: &FocusWho,
    ) -> Option<(i32, i32)> {
        let starts: Vec<usize> = (1..effs.len())
            .filter(|&i| is_focus_effect(effs[i].id))
            .filter(|&i| effs[..i].iter().any(|e| is_focus_effect(e.id)))
            .collect();
        let mut bounds = vec![0usize];
        bounds.extend(starts);
        bounds.push(effs.len());
        let last = bounds.len() - 2;
        for k in 0..=last {
            let seg = &effs[bounds[k]..bounds[k + 1]];
            let (value, failed) = self.focus_value(kind, seg, target, false, true);
            let passes = focus_limits(seg, target, who);
            if let (Some(level_modifier), false) = (passes, failed) {
                return Some((value, level_modifier));
            }
            if k == last {
                return None;
            }
        }
        None
    }

    /// Mob::GetFocusEffect for a client: the best value of `kind` over the worn items and their
    /// augments (the item that gave it is named in a message), the caster's buffs and its AAs, added
    /// up. A bard song takes only the duration focus.
    pub(crate) fn focus_effect(&mut self, caster: u16, kind: FocusKind, spell: &SpellData) -> i32 {
        self.focus_effect_ex(caster, kind, spell, false)
    }

    /// `GetFocusEffect(type, spell_id, caster, from_buff_tic)`: a DoT tick (`from_tic`) leaves the numhits of
    /// the buff that focused alone.
    pub(crate) fn focus_effect_ex(
        &mut self,
        caster: u16,
        kind: FocusKind,
        spell: &SpellData,
        from_tic: bool,
    ) -> i32 {
        self.focus_effect_from(caster, kind, spell, from_tic, None)
    }

    /// (also NPC::GetFocusEffect: an NPC's buff foci and, with Spells:NPC_UseFocusFromItems, its items' foci)
    /// `GetFocusEffect(type, spell_id, caster)`: `spell_caster` is who cast the spell (the target-side foci).
    pub(crate) fn focus_effect_from(
        &mut self,
        caster: u16,
        kind: FocusKind,
        spell: &SpellData,
        from_tic: bool,
        spell_caster: Option<u16>,
    ) -> i32 {
        if crate::bard::is_bard_song(spell)
            && !matches!(
                kind,
                FocusKind::Duration | FocusKind::BaseEffects | FocusKind::ReduceRecast
            )
        {
            return 0;
        }
        let Some(m) = self.entity.mob_ref(caster) else {
            return 0;
        };
        let Some(mut who) = self.focus_who(caster, spell) else {
            return 0;
        };
        who.spell_caster = spell_caster.and_then(|c| self.entity.mob_ref(c).map(|m| (c, m.class_)));
        let client = self.entity.clients.get(&caster);
        // the worn items' focus spells (and those of their augments), with the item's name
        let mut item_foci: Vec<(u16, Vec<u8>)> = vec![];
        if let Some(c) = client
            && !self.rules.b("Items:DisableSpellFocusEffects")
        {
            for inst in c.items.inv.worn.values() {
                let name = inst.item.name().into_bytes();
                let id = { inst.item.Focus.Effect };
                if id > 1 {
                    item_foci.push((id as u16, name.clone()));
                }
                for i in 0..6u8 {
                    if let Some(a) = inst.augment(i) {
                        let id = { a.item.Focus.Effect };
                        if id > 1 {
                            item_foci.push((id as u16, name.clone()));
                        }
                    }
                }
            }
        }
        // NPC::GetFocusEffect: an NPC's equipped items with Spells:NPC_UseFocusFromItems (no augments)
        // (Merc::GetFocusEffect: a merc's items always focus, no rule asked)
        if let Some(n) = self.entity.npcs.get(&caster)
            && (self.rules.b("Spells:NPC_UseFocusFromItems") || n.merc.is_some())
        {
            for item in n.equipment.iter().flatten() {
                let id = { item.Focus.Effect };
                if id > 1 {
                    item_foci.push((id as u16, item.name().into_bytes()));
                }
            }
        }
        // the caster's buffs
        let buff_foci: Vec<(usize, u16, u16)> = if client.is_some()
            || kind.targeted()
            || self.rules.b("Spells:NPC_UseFocusFromSpells")
            || self
                .entity
                .npcs
                .get(&caster)
                .is_some_and(|n| n.merc.is_some())
        {
            m.buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id, b.caster)))
                .filter(|&(_, id, _)| id > 1)
                .collect()
        } else {
            vec![]
        };
        let aa_ranks: Vec<(i32, Vec<FocusEff>)> =
            match (client, self.zone.as_ref().map(|z| z.aa.clone())) {
                (Some(c), Some(data)) => {
                    c.aa.ranks
                        .iter()
                        .filter_map(|(&id, &(points, _))| data.ability_and_rank(id, points as i32))
                        .filter(|(_, r)| !r.effects.is_empty())
                        .map(|(_, r)| {
                            (
                                r.id,
                                r.effects
                                    .iter()
                                    .map(|e| FocusEff {
                                        id: e.effect_id,
                                        base: e.base_value,
                                        limit: e.limit_value,
                                        max: -1,
                                    })
                                    .collect(),
                            )
                        })
                        .collect()
                }
                _ => vec![],
            };
        // Spells:UseAdditiveFocusFromWornSlot[WithLimits]: the worn effects (Worn.Effect) of the equipment, and of its
        // augments, that count as foci. `worn_fx` are the ones the bonuses apply (`itembonuses.FocusEffectsWorn*`).
        let (worn_fx, worn_item_fx): (Vec<u16>, Vec<u16>) = client.map_or((vec![], vec![]), |c| {
            let mut all = vec![];
            for inst in c.items.inv.worn.values() {
                let id = { inst.item.Worn.Effect };
                if id > 0 {
                    all.push(id as u16);
                }
                for i in 0..6u8 {
                    if let Some(a) = inst.augment(i) {
                        let id = { a.item.Worn.Effect };
                        if id > 0 {
                            all.push(id as u16);
                        }
                    }
                }
            }
            (
                c.vitals.item.worn_effects.iter().map(|w| w.0).collect(),
                all,
            )
        });
        // LiveLikeFocusEffects: the best focus is picked without rolling, then rolled once
        let rand_effectiveness =
            self.rules.b("Spells:LiveLikeFocusEffects") && kind.random_effectiveness();

        let pick = |s: &mut Server, foci: &[Focus], casters: &[u16]| -> (i32, Option<Focus>) {
            let mut real = 0i32;
            let mut used: Option<Focus> = None;
            for (n, (id, name)) in foci.iter().enumerate() {
                let who = FocusWho {
                    buff_caster: casters.get(n).copied().unwrap_or(0),
                    timer: Some((caster, i32::from(*id))),
                    ..who
                };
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
                let who = FocusWho {
                    buff_caster: foci
                        .iter()
                        .position(|(i, _)| i == id)
                        .and_then(|n| casters.get(n).copied())
                        .unwrap_or(0),
                    timer: Some((caster, i32::from(*id))),
                    ..who
                };
                real = s.calc_focus(kind, &spell_effs(&fs), spell, &who, false, false);
            }
            (real, used)
        };
        let items: Vec<Focus> = item_foci.into_iter().map(|(i, n)| (i, Some(n))).collect();
        let (total_items, used_item) = pick(self, &items, &[]);
        let buffs: Vec<Focus> = buff_foci.iter().map(|&(_, i, _)| (i, None)).collect();
        let casters: Vec<u16> = buff_foci.iter().map(|&(_, _, c)| c).collect();
        let (total_buffs, used_buff) = pick(self, &buffs, &casters);
        // `CheckNumHitsRemaining(MatchingSpells, buff_tracker)`: the buff that focused loses a hit
        if !from_tic
            && let Some((id, _)) = used_buff
            && let Some(&(slot, _, _)) = buff_foci.iter().find(|&&(_, i, _)| i == id)
        {
            self.numhit_matching(caster, slot);
        }
        // "Your <item> feels alive with power."
        if let Some((_, Some(name))) = used_item
            && (rand_effectiveness || total_items != 0)
            && focus_read_now(kind)
        {
            let string = kind.message(total_items != 0);
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(FOCUS_EFFECT_COLOR, string, &[&name]);
            }
        }
        // AAs: the best (largest, or most negative) of the ranks
        let mut total_aa = 0i32;
        for (rank, effs) in &aa_ranks {
            let who = FocusWho {
                timer: Some((caster, -rank)),
                ..who
            };
            let v = self.calc_focus(kind, effs, spell, &who, false, true);
            if (v > 0 && total_aa >= 0 && v > total_aa) || (v < 0 && v < total_aa) {
                total_aa = v;
            }
        }
        // imbue / enchant / sacrifice spells are not touched by reagent conservation
        if kind == FocusKind::ReagentCost && spell.formula.effect_id.contains(&32) {
            return 0;
        }
        // a non-live feature: a focus placed in a worn effect slot adds up instead of competing
        let mut worn_bonus = 0i32;
        if self
            .rules
            .b("Spells:UseAdditiveFocusFromWornSlotWithLimits")
        {
            // `itembonuses.FocusEffectsWornWithLimits[type]`: some applied worn effect is a focus of this kind
            let is_focus = |sd: &SpellData| {
                sd.formula
                    .effect_id
                    .iter()
                    .any(|e| kind.effects().contains(e))
            };
            if worn_fx
                .iter()
                .any(|id| self.spells.get(*id).is_some_and(|sd| is_focus(sd)))
            {
                for id in &worn_item_fx {
                    let Some(fs) = self.spells.get(*id).cloned() else {
                        continue;
                    };
                    let who = FocusWho {
                        timer: Some((caster, i32::from(*id))),
                        ..who
                    };
                    worn_bonus += self.calc_focus(
                        kind,
                        &spell_effs(&fs),
                        spell,
                        &who,
                        rand_effectiveness,
                        false,
                    );
                }
            }
        } else if self.rules.b("Spells:UseAdditiveFocusFromWornSlot") {
            // `itembonuses.FocusEffectsWorn[type] += base_value` of each applied worn focus effect
            for id in &worn_fx {
                let Some(sd) = self.spells.get(*id) else {
                    continue;
                };
                for (i, e) in sd.formula.effect_id.iter().enumerate() {
                    if kind.effects().contains(e) {
                        worn_bonus += sd.formula.base_value[i];
                    }
                }
            }
        }
        total_items + total_buffs + total_aa + worn_bonus
    }

    /// Who the focus is for (`CalcFocusEffect`'s class, race and level limits) when `caster` casts `spell`.
    fn focus_who(&self, caster: u16, spell: &SpellData) -> Option<FocusWho> {
        let m = self.entity.mob_ref(caster)?;
        let client = self.entity.clients.get(&caster);
        let class = m.class_;
        // an NPC has no level limits
        let level = client.map(|_| {
            usize::from(class)
                .checked_sub(1)
                .and_then(|i| spell.formula.classes.get(i))
                .map_or(255, |&l| i32::from(l))
        });
        // `casting_spell_inventory_slot`: the spell is an item click
        let item_click = client.and_then(|c| c.casting.item_cast_slot).map(|slot| {
            client.and_then(|c| c.items.inv.get(slot)).map(|i| {
                (
                    i32::from(i.item.ItemType),
                    i.item.SubType,
                    i.item.Slots as i32,
                )
            })
        });
        Some(FocusWho {
            level,
            class,
            race: m.race,
            level_cap_applies: level.is_some_and(|l| l <= self.rules.i("Character:MaxLevel"))
                || !self.rules.b("Character:ItemCastsUseFocus"),
            item_click,
            caster_level: i32::from(m.level),
            spell_caster: None,
            buff_caster: 0,
            timer: None,
            combat: (
                spell.formula.mana == 0
                    && (spell.formula.endurance_cost != 0 || spell.formula.endurance_upkeep != 0),
                self.is_combat_proc(caster, spell.id),
            ),
        })
    }

    /// (Mob::TryTriggerOnCastFocusEffect)
    /// `TryTriggerOnCastFocusEffect`: the spells that the SE_TriggerOnCast foci of the caster's worn items, augments and
    /// buffs and the client's AA ranks fire after `spell` (a bard song fires none), with the buff slot that rolled it.
    pub(crate) fn trigger_on_cast_spells(&mut self, caster: u16, spell: &SpellData) -> Vec<u16> {
        if crate::bard::is_bard_song(spell) {
            return vec![];
        }
        let Some(m) = self.entity.mob_ref(caster) else {
            return vec![];
        };
        let mut foci: Vec<(u16, Option<usize>)> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.as_ref().map(|b| (b.row.spell_id, Some(i))))
            .collect();
        if let Some(c) = self.entity.clients.get(&caster) {
            for inst in c.items.inv.worn.values() {
                let own = { inst.item.Focus.Effect };
                let augs = (0..6u8)
                    .filter_map(|i| inst.augment(i))
                    .map(|a| a.item.Focus.Effect)
                    .collect::<Vec<_>>();
                foci.extend(
                    std::iter::once(own)
                        .chain(augs)
                        .filter(|&e| e > 1)
                        .map(|e| (e as u16, None)),
                );
            }
        }
        let mut out = vec![];
        for (focus_id, slot) in foci {
            let Some(fs) = self.spells.get(focus_id).cloned() else {
                continue;
            };
            if !fs.formula.effect_id.contains(&339) {
                continue;
            }
            let Some(who) = self.focus_who(caster, spell) else {
                continue;
            };
            let proc = self.calc_focus(
                FocusKind::TriggerOnCast,
                &spell_effs(&fs),
                spell,
                &who,
                false,
                false,
            );
            if proc > 0 && spell.id != focus_id && i32::from(spell.id) != proc {
                out.push(proc as u16);
                if let Some(slot) = slot {
                    self.numhit_matching(caster, slot);
                }
            }
        }
        // "Only use one of this focus per AA effect": every purchased rank of a client rolls `CalcAAFocus`; the proc
        // names no focus spell (`TryTriggerOnCastProc(0, ...)`). A bot holds no AA state here.
        let aa_ranks = self.client_aa_focus_ranks(caster);
        for (rank, effs) in aa_ranks {
            if !effs.iter().any(|e| e.id == 339) {
                continue;
            }
            let Some(who) = self.focus_who(caster, spell) else {
                continue;
            };
            let who = FocusWho {
                timer: Some((caster, -rank)),
                ..who
            };
            let proc = self.calc_focus(FocusKind::TriggerOnCast, &effs, spell, &who, false, true);
            if proc > 0 && i32::from(spell.id) != proc {
                out.push(proc as u16);
            }
        }
        out
    }

    /// The purchased AA ranks of a client that have effects, as `(rank id, effects)`: what `CalcAAFocus` walks (a bot holds
    /// no AA state here).
    fn client_aa_focus_ranks(&self, caster: u16) -> Vec<(i32, Vec<FocusEff>)> {
        match (
            self.entity.clients.get(&caster),
            self.zone.as_ref().map(|z| z.aa.clone()),
        ) {
            (Some(c), Some(data)) => {
                c.aa.ranks
                    .iter()
                    .filter_map(|(&id, &(points, _))| data.ability_and_rank(id, points as i32))
                    .filter(|(_, r)| !r.effects.is_empty())
                    .map(|(_, r)| {
                        let effs = r
                            .effects
                            .iter()
                            .map(|e| FocusEff {
                                id: e.effect_id,
                                base: e.base_value,
                                limit: e.limit_value,
                                max: -1,
                            })
                            .collect();
                        (r.id, effs)
                    })
                    .collect()
            }
            _ => vec![],
        }
    }

    /// (Mob::GetSympatheticFocusEffect, Mob::GetSympatheticSpellProcID, Mob::GetSympatheticSpellProcRate)
    /// `GetSympatheticFocusEffect`: the spell one SE_SympatheticProc focus of a client's worn items, augments or buffs
    /// fires after `spell` (a bard song none). Each focus that passes its limits rolls its own chance (an item's
    /// with its focus spell's first base value and its proc rate, a buff's with the effect's base value); one of
    /// those that rolled, at random, gives the proc: the effect's limit value.
    pub(crate) fn sympathetic_proc(&mut self, caster: u16, spell: &SpellData) -> Option<u16> {
        const MAX_SYMPATHETIC_PROCS: usize = 10;
        if crate::bard::is_bard_song(spell) {
            return None;
        }
        // (focus spell, item proc rate: None for a buff)
        let mut foci: Vec<(u16, Option<i32>)> = vec![];
        let buffs = if let Some(c) = self.entity.clients.get(&caster) {
            for inst in c.items.inv.worn.values() {
                let own = (inst.item.Focus.Effect, { inst.item.ProcRate });
                let augs = (0..6u8)
                    .filter_map(|i| inst.augment(i))
                    .map(|a| (a.item.Focus.Effect, { a.item.ProcRate }));
                foci.extend(
                    std::iter::once(own)
                        .chain(augs)
                        .filter(|&(e, _)| e > 0)
                        .map(|(e, r)| (e as u16, Some(r))),
                );
            }
            &c.mob.buffs
        } else {
            // `TrySympatheticProc` is for a client, bot or merc; a merc's items and AAs are read only for
            // `IsOfClientBot()` (`GetSympatheticFocusEffect`), so its buffs are all it has
            let n = self
                .entity
                .npcs
                .get(&caster)
                .filter(|n| n.merc.is_some() || n.bot.is_some())?;
            // shortcut: no AA foci for a bot (`aa_ranks` of `GetSympatheticFocusEffect`), bots hold no AA state; add them with it
            // a bot's worn items (`GetBotItem`) and their augments, like a client's
            if let Some(b) = &n.bot {
                for w in &b.worn {
                    let own = (w.item.Focus.Effect, { w.item.ProcRate });
                    let augs = (0..6u8)
                        .filter_map(|i| w.inst.as_ref().and_then(|x| x.augment(i)))
                        .map(|a| (a.item.Focus.Effect, { a.item.ProcRate }));
                    foci.extend(
                        std::iter::once(own)
                            .chain(augs)
                            .filter(|&(e, _)| e > 0)
                            .map(|(e, r)| (e as u16, Some(r))),
                    );
                }
            }
            &n.mob.buffs
        };
        foci.extend(buffs.slots.iter().flatten().map(|b| (b.row.spell_id, None)));
        let mut list = vec![];
        for (focus_id, item_rate) in foci {
            if list.len() > MAX_SYMPATHETIC_PROCS {
                break;
            }
            let Some(fs) = self.spells.get(focus_id).cloned() else {
                continue;
            };
            let Some(i) = fs.formula.effect_id.iter().position(|&e| e == 383) else {
                continue;
            };
            let Some(who) = self.focus_who(caster, spell) else {
                continue;
            };
            let effs = spell_effs(&fs);
            if self.calc_focus(FocusKind::SympatheticProc, &effs, spell, &who, false, false) <= 0 {
                continue;
            }
            let (rate, item_rate) = match item_rate {
                Some(r) => (fs.formula.base_value[0], r),
                None => (fs.formula.base_value[i], 0),
            };
            let chance = sympathetic_proc_chance(
                spell,
                rate,
                item_rate,
                self.rules.r("Spells:AvgSpellProcsPerMinute"),
            );
            let roll = self
                .zone
                .as_mut()
                .map_or(1.0, |z| z.spawns.random.real(0.0, 1.0));
            if roll <= f64::from(chance) {
                list.push(fs.limit_value[i]);
            }
        }
        // `aabonuses.FocusEffects` (spell_effects.cpp:6476): every purchased AA rank with an SE_SympatheticProc rolls its own chance
        // with the base value of the rank's first effect; the proc is the effect's limit value
        for (_, effs) in self.client_aa_focus_ranks(caster) {
            if list.len() > MAX_SYMPATHETIC_PROCS {
                break;
            }
            let Some(proc) = effs.iter().find(|e| e.id == 383).map(|e| e.limit) else {
                continue;
            };
            let Some(who) = self.focus_who(caster, spell) else {
                continue;
            };
            if self.calc_focus(FocusKind::SympatheticProc, &effs, spell, &who, false, true) <= 0 {
                continue;
            }
            let chance = sympathetic_proc_chance(
                spell,
                effs[0].base,
                0,
                self.rules.r("Spells:AvgSpellProcsPerMinute"),
            );
            let roll = self
                .zone
                .as_mut()
                .map_or(1.0, |z| z.spawns.random.real(0.0, 1.0));
            if roll <= f64::from(chance) {
                list.push(proc);
            }
        }
        if list.is_empty() {
            return None;
        }
        let pick = self.focus_rng(0, list.len() as i32 - 1) as usize;
        u16::try_from(list[pick]).ok()
    }

    /// `Mob::CastSpellOnLand`: the spells the SE_Fc_Cast_Spell_On_Land buffs of `target` fire (cast by the target) when
    /// `spell` of `caster` lands on it. Every such buff loses a hit, a roll that fails too.
    pub(crate) fn cast_spell_on_land_spells(
        &mut self,
        target: u16,
        caster: u16,
        spell: &SpellData,
    ) -> Vec<u16> {
        let Some(m) = self.entity.mob_ref(target) else {
            return vec![];
        };
        let buffs: Vec<(usize, u16, u16)> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id, b.caster)))
            .collect();
        let mut out = vec![];
        for (slot, id, buff_caster) in buffs {
            let Some(fs) = self.spells.get(id).cloned() else {
                continue;
            };
            if id == spell.id || !fs.formula.effect_id.contains(&481) {
                continue;
            }
            let Some(mut who) = self.focus_who(target, spell) else {
                continue;
            };
            who.buff_caster = buff_caster;
            who.spell_caster = self.entity.mob_ref(caster).map(|m| (caster, m.class_));
            let proc = self.calc_focus(
                FocusKind::CastSpellOnLand,
                &spell_effs(&fs),
                spell,
                &who,
                false,
                false,
            );
            if proc > 0 && i32::from(spell.id) != proc {
                out.push(proc as u16);
            }
            self.numhit_matching(target, slot);
        }
        out
    }

    /// `Mob::SpellEffect` SE_FcTimerRefresh / SE_FcTimerLockout (client only): `cast` (the spell holding the effect) clears
    /// the recast of each memorized spell its limits allow, or (`lockout`) puts it on a recast of the effect's
    /// milliseconds, but not the spell being cast. The mana is sent again as `SetMana(GetMana())` does.
    pub(crate) fn focus_timer_effect(&mut self, id: u16, cast: &SpellData, lockout: bool) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let gems = c.pp.mem_spells;
        let casting = c.casting.casting_spell_id();
        let kind = if lockout {
            FocusKind::TimerLockout
        } else {
            FocusKind::TimerRefresh
        };
        let effs = spell_effs(cast);
        for gem in gems {
            let Some(mem) = u16::try_from(gem)
                .ok()
                .and_then(|g| self.spells.get(g).cloned())
            else {
                continue;
            };
            let Some(who) = self.focus_who(id, &mem) else {
                continue;
            };
            let value = self.calc_focus(kind, &effs, &mem, &who, false, false);
            if value == 0 {
                continue;
            }
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            if !lockout {
                c.clear_spell_recast(mem.id);
            } else if casting != Some(mem.id) {
                c.start_spell_recast(mem.id, (value / 1000).max(0) as u32 * 1000, true);
            }
            if !lockout {
                self.clear_linked_spell_reuse(id, mem.id, false);
            }
        }
        self.send_spell_mana(id, 0, -1, true);
    }

    /// The caster's `Mob` for casting `spell`: the focus inputs the formulas read (cast time, duration, range, mana cost).
    /// (boxed: a `Mob` is 17.8 KB, and the callers hold it across the awaits of the spell path)
    pub(crate) fn spell_mob_for(&mut self, id: u16, spell: &SpellData) -> Option<Box<Mob>> {
        self.mob_ref(id)?;
        let f = |s: &mut Self, kind| match focus_read_now(kind) {
            true => i64::from(s.focus_effect(id, kind, spell)),
            false => 0,
        };
        let foci = [
            (focus::SPELL_HASTE, f(self, FocusKind::Haste)),
            (focus::SPELL_DURATION, f(self, FocusKind::Duration)),
            (focus::SPELL_DUR_BY_TIC, f(self, FocusKind::DurByTic)),
            (focus::RANGE, f(self, FocusKind::Range)),
            (focus::MANA_COST, f(self, FocusKind::ManaCost)),
            (focus::FC_CAST_TIME_MOD2, f(self, FocusKind::CastTimeMod2)),
            (focus::FC_CAST_TIME_AMT, f(self, FocusKind::CastTimeAmt)),
            (focus::RESIST_RATE, f(self, FocusKind::ResistRate)),
        ];
        // `HasBaseEffectFocus`: the caster owns an SE_FcBaseEffects at all
        let base_effect_focus = self.has_focus_kind(id, FocusKind::BaseEffects);
        let base = base_effect_focus.then(|| f(self, FocusKind::BaseEffects));
        let mut m = Box::new(self.spell_mob(id)?);
        for (k, v) in foci {
            m.focus[k] = v;
        }
        m.base_effect_focus = base_effect_focus;
        if m.is_bot {
            // Bot::GetActSpellDuration's AAs
            use crate::bot::aas::*;
            let points = |s: &Self, rank: i32| s.bot_get_aa(id, rank) as i32;
            if spell.is_beneficial() {
                let mastery = points(self, AA_SPELL_CASTING_REINFORCEMENT_MASTERY);
                m.bot_aa_dur_increase += match points(self, AA_SPELL_CASTING_REINFORCEMENT) {
                    1 => 5,
                    2 => 15,
                    3 => 30 + if mastery == 1 { 20 } else { 0 },
                    _ => 0,
                };
                if mastery != 0 {
                    m.bot_aa_dur_increase += 20;
                }
            }
            // IsMesmerizeSpell: SE_Mez (31)
            if spell.formula.effect_id.contains(&31) {
                m.bot_aa_dur_tics += points(self, AA_MESMERIZATION_MASTERY);
            }
        }
        if let Some(v) = base {
            m.focus[focus::FC_BASE_EFFECTS] = v;
        }
        Some(m)
    }

    /// Does a buff, worn focus item or AA rank of `id` carry any effect of `kind` (the `FocusEffects[type]`
    /// flags of the bonuses)?
    pub(crate) fn has_focus_kind(&self, id: u16, kind: FocusKind) -> bool {
        let effects = kind.effects();
        let has = |spell: u16| {
            self.spells
                .get(spell)
                .is_some_and(|s| s.formula.effect_id.iter().any(|e| effects.contains(e)))
        };
        let Some(m) = self.entity.mob_ref(id) else {
            return false;
        };
        if m.buffs.slots.iter().flatten().any(|b| has(b.row.spell_id)) {
            return true;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        let worn = c.items.inv.worn.values().any(|inst| {
            let focus = |i: &crate::item_instance::ItemInstance| {
                let e = { i.item.Focus.Effect };
                e > 1 && has(e as u16)
            };
            focus(inst) || (0..6u8).filter_map(|i| inst.augment(i)).any(focus)
        });
        worn || self.zone.as_ref().is_some_and(|z| {
            c.aa.ranks.iter().any(|(&aa, &(points, _))| {
                z.aa.ability_and_rank(aa, points as i32)
                    .is_some_and(|(_, r)| r.effects.iter().any(|e| effects.contains(&e.effect_id)))
            })
        })
    }

    /// What a buff's effects start with (`Mob::SpellEffect` with a buff slot): the rune amounts of SE_Rune and
    /// SE_AbsorbMagicAtt (their value), of the mitigation runes and the threshold guards (the effect's max
    /// value), the DoT rune, and the number of hits an SE_NegateAttacks buff takes. For such a buff, returns the count it
    /// had before the rune's replaced it (the spell's with the focuses): the one the client's window is sent with.
    pub(crate) fn init_buff_runes(
        &mut self,
        buff: &mut Buff,
        spell: &SpellData,
        target: &Mob,
        caster: u16,
        caster_mob: &Mob,
    ) -> Option<u32> {
        // `buffs[slot].hit_number = spells[spell].hit_number`, grown by the caster's FcLimitUse / FcIncreaseNumHits
        if spell.numhits > 0 {
            let mut hits = spell.numhits;
            if caster != 0 {
                hits += hits * self.focus_effect(caster, FocusKind::LimitUse, spell) / 100;
                hits += self.focus_effect(caster, FocusKind::IncreaseNumHits, spell);
            }
            buff.row.numhits = hits.max(0) as u32;
        }
        let announced = spell
            .formula
            .effect_id
            .contains(&NEGATE_ATTACKS)
            .then_some(buff.row.numhits);
        let Some(z) = self.zone.as_mut() else {
            return announced;
        };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        for (i, &e) in spell.formula.effect_id.iter().enumerate() {
            let max = spell.formula.max_value[i];
            match e {
                RUNE | ABSORB_MAGIC | NEGATE_ATTACKS => {
                    let v = crate::buffs::bonus_value(
                        self.rules.f(),
                        &self.rules.formula,
                        target,
                        spell.id,
                        &spell.formula,
                        i,
                        buff,
                        Some(caster_mob),
                        &[],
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
        announced
    }

    /// The buff of `id` that `spellbonuses.<effect>` names: of the buffs with `effect` the one with the
    /// highest value (`percent`), the first of equals (`keep_first`: the lowest slot wins whatever the
    /// value, as the rune and negate-attacks bonuses do).
    fn mitigation_buff(&mut self, id: u16, effect: i32, keep_first: bool) -> Option<Mitigation> {
        if !self.has_buff_effect(id, effect) {
            return None;
        }
        let mob = self.spell_mob(id)?;
        let casters = self.buff_casters(id);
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
                let percent = crate::buffs::bonus_value(
                    self.rules.f(),
                    &self.rules.formula,
                    &mob,
                    b.row.spell_id,
                    &sd.formula,
                    i,
                    b,
                    None,
                    &casters,
                    &mut rng,
                );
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
            if !self.try_fade_effect(id, m.slot) {
                self.fade_spell_buff(id, m.slot);
            }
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
        if !self.try_fade_effect(id, m.slot) {
            self.fade_spell_buff(id, m.slot);
        }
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
            (counted && b.row.numhits == 0, b.row.numhits > 0)
        };
        let (faded, left) = faded;
        if faded && !self.try_fade_effect(id, m.slot) {
            self.fade_spell_buff(id, m.slot);
        } else if left {
            self.send_buff_num_hit_packet(id, m.slot);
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
        let casters = self.buff_casters(id);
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
                let v = crate::buffs::bonus_value(
                    self.rules.f(),
                    &self.rules.formula,
                    &mob,
                    b.row.spell_id,
                    &sd.formula,
                    i,
                    b,
                    None,
                    &casters,
                    &mut rng,
                );
                if best.is_none_or(|(cur, _)| cur < v) {
                    best = Some((v, i64::from(sd.limit_value[i])));
                }
            }
        }
        best
    }

    /// `CheckNumHitsRemaining(NumHit::MatchingSpells, slot)`: one buff with a hit count loses a hit.
    pub(crate) fn numhit_matching(&mut self, id: u16, slot: usize) {
        let mut fade = None;
        if let Some(Some(b)) = self.buffs_mut(id).and_then(|b| b.slots.get_mut(slot))
            && b.row.numhits > 0
        {
            b.row.numhits -= 1;
            if b.row.numhits == 0 {
                fade = Some(b.row.spell_id);
            } else {
                self.send_buff_num_hit_packet(id, slot);
            }
        }
        if let Some(spell) = fade {
            self.fade_spell_buff(id, slot);
            // upstream quirk: this branch counts only the last hit, as `0 - 1`
            self.bot_buff_counter(id, spell, u32::MAX);
        }
    }

    /// The end of `Mob::CheckNumHitsRemaining`: a bot's owner with `^owneroption buffcounter` on sees a
    /// marquee with the hits left on the buff just counted.
    pub(crate) fn bot_buff_counter(&mut self, id: u16, spell: u16, left: u32) {
        let Some(owner) = self.bot_owner_by_entity_id(id) else {
            return;
        };
        let option = crate::bot::commands::manage::OPTION_BUFF_COUNTER;
        let Some(c) = self.entity.clients.get(&owner) else {
            return;
        };
        if self.bot_commands.owner_opts.get(&(c.character_id, option)) != Some(&true) {
            return;
        }
        let text = format!(
            "{} has [{left}] hit{} remaining on '{}'",
            eq_db_repos::latin1_decode(&self.clean_name(id)),
            if left == 1 { "" } else { "s" },
            self.spells.get(spell).map_or("", |s| s.name.as_str()),
        );
        // Chat::Yellow
        if let Some(p) = crate::czww::marquee_packet(15, 510, 0, 1000, 3000, &text)
            && let Some(c) = self.entity.clients.get_mut(&owner)
        {
            c.queue(eq_rof2::ops::OP_Marquee, p);
        }
    }

    /// `CheckNumHitsRemaining(type)`: every buff counted in `kind` loses one hit and fades at none left.
    pub(crate) fn check_numhits_type(&mut self, id: u16, kind: i32) {
        let counted: Vec<usize> = self
            .entity
            .mob_ref(id)
            .map(|m| {
                m.buffs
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
                    .collect()
            })
            .unwrap_or_default();
        let mut fade = vec![];
        let mut left = vec![];
        let mut told = None;
        if let Some(b) = self.buffs_mut(id) {
            for slot in counted {
                if let Some(Some(b)) = b.slots.get_mut(slot) {
                    b.row.numhits -= 1;
                    told = Some((b.row.spell_id, b.row.numhits));
                    if b.row.numhits == 0 {
                        fade.push(slot);
                    } else {
                        left.push(slot);
                    }
                }
            }
        }
        for slot in left {
            self.send_buff_num_hit_packet(id, slot);
        }
        for slot in fade {
            self.num_hits_spent(id, slot);
            if !self.try_fade_effect(id, slot) {
                self.fade_spell_buff(id, slot);
            }
        }
        if let Some((spell, left)) = told {
            self.bot_buff_counter(id, spell, left as u32);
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
                    // Mob::ReduceAllDamage (attack.cpp:3822) is Mob::SetMana: no report until the mana_timer tick
                    c.set_mana_raw(left);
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
                        if !self.try_fade_effect(target, g.slot) {
                            self.fade_spell_buff(target, g.slot);
                        }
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
                    + self.worn_effect_sum(target, MITIGATE_DOT)
                    + self.aa_effect_sum(target, MITIGATE_DOT);
                damage -= damage * shielding / 100;
                if let Some(m) = self.mitigation_buff(target, MITIGATE_DOT, false) {
                    damage = self.apply_mitigation_rune(target, &m, damage, RuneKind::Magic, true);
                }
            }
            DamageKind::Spell => {
                // spell shielding first, so that the runes do not take the raw damage
                let shielding = item.as_ref().map_or(0, |b| i64::from(b.spell_shield))
                    + self.worn_effect_sum(target, MITIGATE_SPELL)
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
                        if !self.try_fade_effect(target, g.slot) {
                            self.fade_spell_buff(target, g.slot);
                        }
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
        let casters = self.buff_casters(id);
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
                        total += crate::buffs::bonus_value(
                            self.rules.f(),
                            &self.rules.formula,
                            &mob,
                            b.row.spell_id,
                            &sd.formula,
                            i,
                            b,
                            None,
                            &casters,
                            &mut rng,
                        );
                        last = Some(b.row.spell_id);
                    }
                }
            }
        }
        (total, last)
    }

    /// `itembonuses.MitigateSpellRune / MitigateDotRune [PERCENT]`: worn effects of that SPA add up
    /// (`ApplySpellsBonuses` with a WornType).
    fn worn_effect_sum(&self, id: u16, effect: i32) -> i64 {
        self.entity.clients.get(&id).map_or(0, |c| {
            c.vitals
                .worn_fx
                .iter()
                .filter(|f| f.id == effect)
                .map(|f| i64::from(f.value))
                .sum()
        })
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

    /// `GetDamageShieldType`: the damage shield packet type of a spell: its `damageshieldtypes` row, else
    /// the guess from the resist type.
    fn damage_shield_type(&self, spell: Option<u16>) -> u32 {
        const DS_DECAY: u32 = 244;
        const DS_TORMENT: u32 = 247;
        const DS_BURN: u32 = 248;
        const DS_THORNS: u32 = 249;
        let s = spell.and_then(|s| self.spells.get(s));
        if let Some(t) = s.map(|s| s.damage_shield_type).filter(|&t| t != 0) {
            return u32::from(t);
        }
        match s.map(|s| s.formula.resist_type) {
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
    pub(crate) async fn damage_shield(
        &mut self,
        defender: u16,
        attacker: u16,
        spell_ds: bool,
        off_hand: bool,
    ) {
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
            // the worn items' spell damage shield (their worn spell effects)
            let worn: i32 = self.entity.clients.get(&defender).map_or(0, |c| {
                c.vitals
                    .worn_fx
                    .iter()
                    .filter(|f| f.id == SPELL_DAMAGE_SHIELD)
                    .map(|f| f.value)
                    .sum()
            });
            ds = d + i64::from(worn) + self.aa_effect_sum(defender, SPELL_DAMAGE_SHIELD);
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
                // (aabonuses + itembonuses + spellbonuses; attack.cpp:3353)
                let amount = self.aa_effect_sum(attacker, DS_MITIGATION_AMOUNT)
                    + self.worn_effect_sum(attacker, DS_MITIGATION_AMOUNT)
                    + self.buff_effect_sum(attacker, DS_MITIGATION_AMOUNT).0;
                ds -= amount;
                if ds >= 0 {
                    return;
                }
                // IsOffHandAtk: DSMitigationOffHand (Shielding Resistance) cuts a secondary hand hit's shield
                if off_hand {
                    let mitigation = i64::from(self.ds_mitigation_off_hand(attacker));
                    ds -= ds * mitigation / 100;
                }
                let mut percent = item(self, attacker).map_or(0, |b| i64::from(b.ds_mitigation));
                percent -= self.aa_effect_sum(attacker, DS_MITIGATION_PERCENT)
                    + self.worn_effect_sum(attacker, DS_MITIGATION_PERCENT)
                    + self.buff_effect_sum(attacker, DS_MITIGATION_PERCENT).0;
                ds -= ds * percent / 100;
            }
            self.apply_shield_damage(defender, attacker, -ds, spell_id)
                .await;
            // the damage shield packet to everybody near the shield
            if let Some(from) = self.combat_body(defender) {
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
                // QueueCloseClients' default distance (200), not Range:DamageMessages
                let range = 200.0_f32;
                for c in self.entity.clients.values_mut() {
                    if crate::combat::dist_squared((&*c).into(), from) < range * range {
                        c.queue(
                            eq_rof2::ops::OP_Damage,
                            eq_rof2::pod::bytes(&packet).to_vec(),
                        );
                    }
                }
                // CommonDamage: "<the mob hit> was hit by non-melee for N points of damage." goes to
                // the shield's owner (a pet's owner, under the spell damage filter), a client's own
                // under the damage shield filter (`Client::MessageString` drops a hidden one)
                let hit_name = self.clean_name(attacker);
                let amount = (-ds).to_string();
                let (to, kind) = match self.pet_owner_of(defender) {
                    Some(owner) => (owner, crate::worldserver::chat::NON_MELEE),
                    None => (defender, DAMAGE_SHIELD_COLOR),
                };
                if let Some(c) = self.entity.clients.get_mut(&to) {
                    c.message_string_args(
                        kind,
                        OTHER_HIT_NONMELEE,
                        &[&hit_name, amount.as_bytes()],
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

/// `Mob::GetSympatheticProcChances`: the chance (a fraction) that a sympathetic focus of `rate_mod` (100 is
/// the average) procs on `spell`, from its cast and recast (or recovery) time and the item's proc rate.
pub(crate) fn sympathetic_proc_chance(
    spell: &SpellData,
    rate_mod: i32,
    item_rate: i32,
    per_minute: f32,
) -> f32 {
    let f = &spell.formula;
    let total = f.recast_time.max(f.recovery_time) + f.cast_time;
    let cast_time_mod = if total > 0 && total <= 2500 {
        0.25
    } else if total > 2500 && total < 7000 {
        0.167 * ((total as f32 - 1000.0) / 1000.0)
    } else {
        total as f32 / 7000.0
    };
    (per_minute / 100.0)
        * (rate_mod as f32 / 10.0)
        * cast_time_mod
        * ((100 + item_rate) as f32 / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    /// A cast asks for its cast time focus as it begins and for the rest as it finishes (spells.cpp:372, 2518-2765): the
    /// message of a focus goes out at the moment its number is used, once.
    #[test]
    fn a_focus_message_goes_out_when_its_number_is_used() {
        assert!(focus_read_now(FocusKind::Duration), "outside a cast: all");
        with_focus_reads(true, CAST_TIME_FOCI, || {
            assert!(focus_read_now(FocusKind::Haste));
            assert!(!focus_read_now(FocusKind::Duration));
            assert!(!focus_read_now(FocusKind::ManaCost));
        });
        with_focus_reads(false, CAST_TIME_FOCI, || {
            assert!(!focus_read_now(FocusKind::Haste));
            assert!(focus_read_now(FocusKind::Range));
            assert!(focus_read_now(FocusKind::Duration));
        });
        assert!(focus_read_now(FocusKind::Haste), "restored");
    }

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

    /// GetDamageShieldType: the spell's `damageshieldtypes` row wins over the guess from the resist type.
    #[test]
    fn the_damage_shield_type_row_wins_over_the_resist_guess() {
        let (mut s, _, _) = world();
        let mut sp = SpellData::from_row(SpellsNew::default(), 900);
        sp.formula.resist_type = 2;
        s.spells.insert_for_test(sp.clone());
        assert_eq!(s.damage_shield_type(Some(900)), 248, "fire: DS_BURN");
        sp.damage_shield_type = 250;
        s.spells.insert_for_test(sp.clone());
        assert_eq!(s.damage_shield_type(Some(900)), 250);
        assert_eq!(
            crate::quest_spell_fields::spell_field(&sp, "DamageShieldType", 0),
            Some(eq_quest_lua::ItemVal::Int(250))
        );
        assert_eq!(s.damage_shield_type(None), 249, "DS_THORNS");
    }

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

    /// `ReduceDamage` has no hit point check (attack.cpp:3595): a rune absorbs a hit on an NPC at 0 hit points.
    #[tokio::test]
    async fn a_rune_absorbs_a_hit_on_an_npc_at_0_hit_points() {
        let (mut s, _client, npc) = world();
        s.spells.insert_for_test(ds_spell(900, RUNE, 300, 0));
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 0;
        put_buff(&mut s, npc, 900, |r| r.melee_rune = 300);
        assert_eq!(
            s.reduce_damage(npc, 20, DamageKind::Melee),
            DMG_RUNE,
            "the rune takes it whole"
        );
    }

    /// `Mob::CommonDamage` tests `damage > 0` on the damage before the runes: a melee hit that a rune takes whole still ends the
    /// target's sneaking (attack.cpp:4086, 4199-4207).
    #[tokio::test]
    async fn a_hit_that_a_rune_eats_whole_still_ends_sneaking() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(ds_spell(900, RUNE, 300, 0));
        put_buff(&mut s, client, 900, |r| r.melee_rune = 300);
        s.entity.clients.get_mut(&client).unwrap().combat.sneaking = true;
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            500,
            "the rune took it all"
        );
        assert!(!s.entity.clients[&client].combat.sneaking);
    }

    /// A spell that a client's rune takes whole: "%s tries to cast on YOU, but YOUR magical skin absorbs the spell." (attack.cpp:4191).
    #[tokio::test]
    async fn a_spell_the_magical_skin_absorbs_whole_is_told_to_the_client() {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(901, ABSORB_MAGIC, 1000, 0));
        put_buff(&mut s, client, 901, |r| r.magic_rune = 1000);
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.apply_spell_damage(npc, client, 40, 777, false).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500);
        let told = s.entity.clients[&client]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(10).any(|w| w == b"magical sk"));
        assert!(told, "the magical skin line");
    }

    /// The spell that kills sends "%1 hit %2 for %3 points of non-melee damage." (9073) to those near the victim, the caster
    /// included: its damage packet is never sent (attack.cpp:2517-2530); a NPC's spell says nothing.
    #[tokio::test]
    async fn a_killing_spell_tells_the_damage_to_everybody_near() {
        for by_client in [true, false] {
            let (mut s, client, npc) = world();
            s.spells.insert_for_test(sp(777));
            s.entity.clients.get_mut(&client).unwrap().outbox.clear();
            let (killer, victim) = if by_client {
                (client, npc)
            } else {
                (npc, client)
            };
            if !by_client {
                s.entity.clients.get_mut(&client).unwrap().set_combat_hp(10);
            }
            s.apply_spell_damage(killer, victim, 2000, 777, false).await;
            let told = s.entity.clients[&client].outbox.iter().any(|(o, b)| {
                *o == eq_rof2::ops::OP_FormattedMessage
                    && b.len() > 8
                    && u32::from_le_bytes(b[4..8].try_into().unwrap()) == 9073
            });
            assert_eq!(told, by_client, "killed by a client: {by_client}");
        }
    }

    /// The attacker's worn effects count in a damage shield's mitigation too (`itembonuses.DS_Mitigation_Amount` and `_Percentage`,
    /// attack.cpp:3353, 3369): a -7 shield with a worn -3 amount and a worn -50 percent takes 2 off the attacker.
    #[tokio::test]
    async fn worn_effects_mitigate_a_damage_shield() {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
        put_buff(&mut s, npc, 902, |_| {});
        let fx = |id: i32, value: i32| crate::spell_bonuses::Fx {
            id,
            value,
            ..Default::default()
        };
        s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx =
            vec![fx(DS_MITIGATION_AMOUNT, -3), fx(DS_MITIGATION_PERCENT, -50)];
        s.apply_melee_damage(client, npc, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 500 - 2);
    }

    /// The OP_Death of a kill by a buff tic names no spell (attack.cpp:1879-1890, 2580-2590); a direct spell's kill names it. This
    /// pins the packet of a tic kill through `apply_damage`; that a nested damage call (a spell on death, a trigger, a script) cannot
    /// change it is by construction (the tic state is a parameter of the death calls, not state of the server), not by this test.
    #[tokio::test]
    async fn the_death_packet_of_a_killing_tic_names_no_spell() {
        for (tic, wire_spell) in [(true, u32::MAX), (false, 777)] {
            let (mut s, client, npc) = world();
            s.spells.insert_for_test(sp(777));
            s.entity.clients.get_mut(&client).unwrap().outbox.clear();
            s.apply_spell_damage(client, npc, 5000, 777, tic).await;
            assert!(!s.entity.npcs.contains_key(&npc), "the NPC died");
            let death = s.entity.clients[&client]
                .outbox
                .iter()
                .find(|(op, _)| *op == eq_rof2::ops::OP_Death)
                .map(|(_, p)| p.clone())
                .expect("OP_Death");
            let word = |i: usize| u32::from_le_bytes(death[i * 4..i * 4 + 4].try_into().unwrap());
            assert_eq!(word(4), wire_spell, "spell_id of a tic: {tic}");
            if tic {
                assert_ne!(word(5), 0xe7, "a plain tic gives its skill's damage type");
            } else {
                assert_eq!(word(5), 0xe7);
            }
        }
    }

    /// A lifetap heals the caster by the damage before the rune (attack.cpp:4092-4098): a target whose spell rune absorbs it all
    /// still gives the caster the heal.
    #[tokio::test]
    async fn a_lifetap_heals_by_the_damage_before_the_rune() {
        let (mut s, client, npc) = world();
        let mut tap = sp(777);
        tap.formula.target_type = 13;
        s.spells.insert_for_test(tap);
        s.spells
            .insert_for_test(ds_spell(901, ABSORB_MAGIC, 1000, 0));
        put_buff(&mut s, npc, 901, |r| r.magic_rune = 1000);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .set_combat_hp(300);
        s.apply_spell_damage(client, npc, 100, 777, false).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000, "the rune took it all");
        assert_eq!(s.entity.clients[&client].combat_hp(), 400);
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

    /// A bystander 120 units from the shield's wearer sees the shield hit, as anyone within 200 does
    /// (Mob::DamageShield's QueueCloseClients). Before, only those within Range:DamageMessages (50) did.
    #[tokio::test]
    async fn a_bystander_within_200_sees_the_damage_shield() {
        let (mut s, client, npc) = world();
        let mut b = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        b.client_state = ClientState::Connected;
        b.conn_state = ConnState::ClientConnectFinished;
        b.position[0] = 120.0;
        let bystander = s.entity.add_client(b);
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 2));
        put_buff(&mut s, client, 902, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        let seen = damage_packets(&s, bystander)
            .into_iter()
            .filter(|p| p.spellid == 0 && p.source == client && p.target == npc)
            .count();
        assert_eq!(seen, 1);
    }

    /// `Mob::DamageShield(attacker, true)`: the spell damage shield counts the worn items' effects too. Before, only
    /// the buffs and the AAs did and a worn shield never answered a spell.
    #[tokio::test]
    async fn a_worn_spell_damage_shield_answers_a_spell() {
        let (mut s, client, npc) = world();
        s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx =
            vec![crate::spell_bonuses::Fx {
                id: SPELL_DAMAGE_SHIELD,
                value: -7,
                ..Default::default()
            }];
        let before = s.entity.npcs[&npc].current_hp;
        s.damage_shield(client, npc, true, false).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, before - 7);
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
        // Shielding Resistance (SE 305): the attacker's off-hand hit takes 50 percent off a -10 shield; a
        // primary hit takes none
        for (hand, left) in [(14, 1000 - 5), (13, 1000 - 10)] {
            let (mut s, client, npc) = world();
            s.spells
                .insert_for_test(ds_spell(907, DAMAGE_SHIELD, -10, 0));
            put_buff(&mut s, client, 907, |_| {});
            s.spells.insert_for_test(ds_spell(908, 305, 50, 0));
            let b = s.buffs_mut(npc).unwrap();
            b.slots.resize_with(4, || None);
            b.slots[0] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: 908,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
            let h = DamageHitInfo {
                damage_done: 10,
                hand,
                ..Default::default()
            };
            s.apply_melee_damage(npc, client, &h).await;
            assert_eq!(s.entity.npcs[&npc].current_hp, left, "hand {hand}");
        }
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

    /// DoCastSpell reads the cast time's focus after the refusals (spells.cpp:196-228): a stunned caster's press of a
    /// gem says no "feels alive with power" line. Before, the focus was read and named before the refusal.
    #[tokio::test]
    async fn a_refused_cast_names_no_focus() {
        let (mut s, client, npc) = world();
        let mut haste = sp(620);
        haste.formula.effect_id[0] = INCREASE_SPELL_HASTE;
        haste.formula.base_value[0] = 20;
        s.spells.insert_for_test(haste);
        let mut nuke = sp(12);
        nuke.formula.detrimental = true;
        nuke.formula.classes = [10; 16];
        nuke.formula.classes[7] = 255; // not a bard song
        nuke.formula.cast_time = 3000;
        nuke.formula.target_type = 5;
        s.spells.insert_for_test(nuke);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9003;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = 620;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells[0] = 12;
        c.pp.gm = 1;
        c.items.inv.put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
        let mut press: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        press.spell_id = 12;
        press.inventoryslot = 0xFFFF;
        press.target_id = u32::from(npc);
        let press = eq_rof2::pod::to_vec(&press);
        for stunned in [true, false] {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.combat.stun.disable();
            if stunned {
                c.combat.stun.start(5000);
            }
            c.outbox.clear();
            s.handle_cast_spell(client, &press).await;
            let named = s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_FormattedMessage);
            assert_eq!(named, !stunned, "stunned {stunned}");
        }
        // too little mana: DoCastSpell has read the cast time, and named its focus, by then (spells.cpp:381, :423)
        let mut dear = s.spells.get(12).unwrap().as_ref().clone();
        dear.formula.mana = 50;
        s.spells.insert_for_test(dear);
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.casting = Default::default();
        c.mana = 0;
        c.outbox.clear();
        s.handle_cast_spell(client, &press).await;
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_FormattedMessage),
            "no mana, the focus spoke"
        );
        // an AA's spell too: nothing of the focus while stunned
        let entry = s.spells.get(12).unwrap().clone();
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.casting = Default::default();
        c.combat.stun.start(5000);
        c.outbox.clear();
        assert!(!s.begin_aa_cast(client, entry, npc, 1, (1, 0)).await);
        assert!(
            !s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_FormattedMessage),
            "a refused AA"
        );
    }

    /// A range focus (SE 129) on a buff with three hits, a haste focus on another, and a nuke of range 100 at a target
    /// 130 units away.
    fn focused_caster(cast_time: u32) -> (Server, u16, u16) {
        let (mut s, client, npc) = world();
        s.zone.as_mut().unwrap().can_combat = true;
        for (id, effect) in [(621, INCREASE_RANGE), (622, INCREASE_SPELL_HASTE)] {
            let mut f = sp(id);
            f.formula.effect_id[0] = effect;
            f.formula.base_value[0] = 50;
            s.spells.insert_for_test(f);
        }
        let mut nuke = crate::spell_effects::tests::spell(12, 0, -10, 0, true);
        nuke.formula.classes = [10; 16];
        nuke.formula.classes[7] = 255;
        nuke.formula.cast_time = cast_time;
        nuke.formula.target_type = 5;
        nuke.formula.mana = 5;
        nuke.range = 100.0;
        nuke.npc_no_los = true;
        s.spells.insert_for_test(nuke);
        s.entity.npcs.get_mut(&npc).unwrap().position = [130.0, 0.0, 0.0, 0.0];
        let b = s.buffs_mut(client).unwrap();
        b.slots.resize_with(4, || None);
        for (slot, spell_id) in [(0, 621), (1, 622)] {
            b.slots[slot] = Some(Buff {
                row: CharacterBuffs {
                    spell_id,
                    caster_level: 30,
                    ticsremaining: 50,
                    numhits: 3,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.position = [0.0; 4];
        c.pp.gm = 1;
        c.pp.mem_spells[0] = 12;
        c.max_mana = 100;
        c.mana = 100;
        (s, client, npc)
    }

    /// `CastSpell` asks no range of an AA's spell (spells.cpp:196-228); `SpellFinished` does, with the focused range
    /// (:2505-2552). Before, a target beyond the spell's own range and inside the focused one was refused at once.
    #[tokio::test]
    async fn an_aa_reaches_as_far_as_the_range_focus_takes_it() {
        let (mut s, client, npc) = focused_caster(0);
        let entry = s.spells.get(12).unwrap().clone();
        assert!(s.begin_aa_cast(client, entry, npc, 1, (1, 0)).await);
        assert_eq!(s.entity.npcs[&npc].current_hp, 990);
    }

    /// A cast reads the cast time's foci as it begins, a timed spell's only (`if (cast_time)`, spells.cpp:377-382), and the
    /// others as it finishes, each once: a refused one uses no hit of the others' buffs, a finished one a hit of each.
    /// Before, an instant spell took a hit of the haste focus too.
    #[tokio::test]
    async fn a_cast_takes_one_hit_of_each_focus_buff() {
        for (cast_time, refused, finished) in [(3000, [3, 2], [2, 1]), (0, [3, 3], [2, 3])] {
            let (mut s, client, npc) = focused_caster(cast_time);
            let mut press: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            press.spell_id = 12;
            press.inventoryslot = 0xFFFF;
            press.target_id = u32::from(npc);
            let press = eq_rof2::pod::to_vec(&press);
            let hits = |s: &Server| {
                let slots = &s.entity.clients[&client].buffs.slots;
                [0, 1].map(|i| slots[i].as_ref().map_or(0, |b| b.row.numhits))
            };
            s.entity.clients.get_mut(&client).unwrap().mana = 0;
            s.handle_cast_spell(client, &press).await;
            assert_eq!(hits(&s), refused, "no mana, cast time {cast_time}");
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.casting = Default::default();
            c.mana = 100;
            s.handle_cast_spell(client, &press).await;
            crate::timer::set_for_test(20_000);
            s.process_client_spells().await;
            assert_eq!(hits(&s), finished, "a finished cast, cast time {cast_time}");
        }
    }

    /// `CastSpell` hastes a click's cast time (spells.cpp:385) by a focus whose limit (SE 415) takes item clicks.
    /// Before, the click's cast time was read without any focus.
    #[tokio::test]
    async fn a_clicks_cast_time_takes_a_haste_focus() {
        let (mut s, client, npc) = focused_caster(0);
        let mut f = (*s.spells.get(622).unwrap().clone()).clone();
        f.formula.effect_id[1] = 415;
        f.formula.base_value[1] = -1;
        f.limit_value[1] = -1;
        f.formula.max_value[1] = -1;
        s.spells.insert_for_test(f);
        let entry = s.spells.get(12).unwrap().clone();
        s.cast_spell_from_item_slot(client, npc, &entry, 23, 3000)
            .await;
        let left = s.entity.clients[&client]
            .casting
            .active
            .as_ref()
            .map(|c| c.timer.remaining());
        assert!(left.is_some_and(|ms| ms < 3000), "{left:?}");
    }

    /// `NPC::GetFocusEffect`: an NPC's equipped focus item counts with Spells:NPC_UseFocusFromItems only.
    #[test]
    fn an_npcs_focus_item_counts_under_the_rule() {
        let (mut s, _client, npc) = world();
        let mut focus = sp(610);
        focus.formula.effect_id[0] = IMPROVED_DAMAGE;
        focus.formula.base_value[0] = 25;
        s.spells.insert_for_test(focus);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9010;
        d.Focus.Effect = 610;
        s.entity.npcs.get_mut(&npc).unwrap().equipment[2] = Some(Arc::new(d));
        let mut nuke = sp(12);
        nuke.formula.detrimental = true;
        let level = s.entity.npcs[&npc].level;
        nuke.formula.classes = [level; 16];
        nuke.formula.classes[7] = 255; // not a bard song
        assert_eq!(
            s.focus_effect(npc, FocusKind::Damage, &nuke),
            0,
            "the rule is off"
        );
        s.rules.set("Spells:NPC_UseFocusFromItems", "true");
        assert_eq!(s.focus_effect(npc, FocusKind::Damage, &nuke), 25);
    }

    /// The real Burning Affliction II (2367): +100 % damage (limit 100), max level 44 (5 percent less per level
    /// over), detrimental only: a level 32 nuke of the caster's class gets the full 100.
    #[test]
    fn a_worn_damage_focus_with_a_level_limit_applies_to_a_nuke_of_the_casters_class() {
        let (mut s, client, _npc) = world();
        let class = s.entity.clients[&client].class_;
        let mut focus = sp(2367);
        focus.formula.effect_id[0] = IMPROVED_DAMAGE;
        focus.formula.base_value[0] = 100;
        focus.limit_value[0] = 100;
        focus.formula.effect_id[1] = 134;
        focus.formula.base_value[1] = 44;
        focus.limit_value[1] = 5;
        focus.formula.effect_id[2] = 138;
        focus.formula.base_value[2] = 0;
        s.spells.insert_for_test(focus);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1501;
        d.Slots = 4;
        d.Focus.Effect = 2367;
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
        let mut nuke = sp(71);
        nuke.formula.detrimental = true;
        nuke.formula.classes = [255; 16];
        nuke.formula.classes[usize::from(class) - 1] = 32;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke), 100);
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

    /// SE_CastonFocusEffect (407): a focus whose limits pass queues a self cast of the named spell, but not
    /// when it is the spell being focused, and not when a limit fails.
    #[test]
    fn caston_focus_effect_queues_the_named_spell() {
        let (mut s, client, _) = world();
        let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
        f.formula.effect_id[1] = 407;
        f.formula.base_value[1] = 777;
        s.spells.insert_for_test(f);
        s.spells.insert_for_test(sp(777));
        worn(&mut s, client, 2, 9001, 600, 0);
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 20);
        // LiveLikeFocusEffects reads the focus twice (the best pick, then the roll) and C++ casts on both
        assert!(!s.fade_casts.is_empty() && s.fade_casts.iter().all(|c| *c == (client, 777)));
        // the focused spell is the named one: no cast
        s.fade_casts.clear();
        let mut same = nuke();
        same.id = 777;
        s.focus_effect(client, FocusKind::Damage, &same);
        assert!(s.fade_casts.is_empty());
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

    /// GetSympatheticProcChances: (6 per minute / 100) x (rate / 10) x the cast time mod x the item rate;
    /// a buff with SE_SympatheticProc whose chance is sure gives its limit value as the proc.
    #[tokio::test]
    async fn a_sympathetic_focus_buff_procs_its_spell() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let mut nuke = spell(332, 0, -10, 0, true);
        nuke.formula.cast_time = 2000;
        assert!((sympathetic_proc_chance(&nuke, 100, 0, 6.0) - 0.15).abs() < 1e-6);
        assert!((sympathetic_proc_chance(&nuke, 100, 100, 6.0) - 0.30).abs() < 1e-6);
        nuke.formula.cast_time = 4000;
        assert!((sympathetic_proc_chance(&nuke, 100, 0, 6.0) - 0.6 * 0.501).abs() < 1e-4);

        let (mut s, caster, _) = zone_fixture();
        assert_eq!(s.sympathetic_proc(caster, &nuke), None);
        let mut focus = spell(330, 383, 1000, 10, false);
        focus.limit_value[0] = 331;
        s.spells.insert_for_test(focus.clone());
        s.spells.insert_for_test(nuke.clone());
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &m, &focus).await;
        assert_eq!(s.sympathetic_proc(caster, &nuke), Some(331));
    }

    /// `GetSympatheticFocusEffect` reads the AA ranks too (spell_effects.cpp:6476): a purchased AA rank with SE_SympatheticProc (the proc
    /// is the effect's limit value) procs after a spell it is not limited out of (here a minimum of 2 tics, SE_LimitMinDur).
    #[tokio::test]
    async fn a_sympathetic_aa_rank_procs_its_spell() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        use eq_db_repos::tables::{aa_ability::AaAbility, aa_rank_effects::AaRankEffects};
        let mut dot = spell(333, 0, -10, 10, true);
        dot.formula.cast_time = 2000;
        let mut nuke = spell(334, 0, -10, 0, true);
        nuke.formula.cast_time = 2000;
        let (mut s, caster, _) = zone_fixture();
        s.spells.insert_for_test(dot.clone());
        s.spells.insert_for_test(nuke.clone());
        let effect = |slot, effect_id, base1, base2| AaRankEffects {
            rank_id: 100,
            slot,
            effect_id,
            base1,
            base2,
        };
        let data = crate::aa::AaData::from_rows(
            vec![AaAbility {
                id: 10,
                first_rank_id: 100,
                classes: 65535,
                ..Default::default()
            }],
            vec![crate::aa_tests::rank(100, 1, 1, -1)],
            vec![effect(1, 383, 1000, 331), effect(2, 140, 2, 0)],
            vec![],
        );
        s.zone.as_mut().unwrap().aa = Arc::new(data);
        assert_eq!(s.sympathetic_proc(caster, &dot), None, "not bought");
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .aa
            .ranks
            .insert(10, (1, 0));
        assert_eq!(s.sympathetic_proc(caster, &dot), Some(331));
        assert_eq!(
            s.sympathetic_proc(caster, &nuke),
            None,
            "under the duration limit"
        );
    }

    /// `Mob::TrySympatheticProc` is for a client, bot or merc: a bot's worn item with a sympathetic focus procs.
    #[tokio::test]
    async fn a_bots_worn_item_procs_a_sympathetic_spell() {
        use crate::bot::spawn::bot_from_data;
        use crate::spell_effects::tests::spell;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        let mut nuke = spell(332, 0, -10, 0, true);
        nuke.formula.cast_time = 2000;
        let mut focus = spell(330, 383, 1000, 10, false);
        focus.limit_value[0] = 331;
        s.spells.insert_for_test(focus);
        s.spells.insert_for_test(nuke.clone());
        let row = BotData {
            bot_id: 3,
            owner_id: 42,
            name: "Zapper".into(),
            race: 1,
            class_: 12,
            level: 60,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(bot_from_data(&row, None));
        assert_eq!(s.sympathetic_proc(bot, &nuke), None, "no item, no buff");
        let mut item: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        item.Focus.Effect = 330;
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_mut()
            .unwrap()
            .worn
            .push(crate::bot::WornItem {
                slot: 1,
                item: std::sync::Arc::new(item),
                color: 0,
                inst: None,
                charges: 1,
            });
        assert_eq!(s.sympathetic_proc(bot, &nuke), Some(331));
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

    /// A threshold guard that is used up goes through Mob::TryFadeEffect (SE_CastOnRuneFadeEffect), melee
    /// and spell alike. Before, the buff faded and cast nothing.
    #[tokio::test]
    async fn a_used_up_threshold_guard_casts_its_fade_spell() {
        let (mut s, client, _npc) = world();
        s.spells.insert_for_test(ds_spell(931, RUNE, 10, 0));
        for (guard, kind) in [
            (MELEE_THRESHOLD_GUARD, DamageKind::Melee),
            (SPELL_THRESHOLD_GUARD, DamageKind::Spell),
        ] {
            let mut g = rune_spell(930, guard, 50, 1, 5);
            g.formula.effect_id[1] = 333; // SE_CastOnRuneFadeEffect
            g.formula.base_value[1] = 931;
            s.spells.insert_for_test(g);
            buff_at(&mut s, client, 0, 930, |r| {
                r.melee_rune = 5;
                r.magic_rune = 5;
            });
            assert_eq!(s.reduce_damage(client, 100, kind), 95);
            assert_eq!(std::mem::take(&mut s.fade_casts), vec![(client, 931)]);
        }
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
        // a worn SPA 161 / 450 is shielding too (AffectMagicalDamage's itembonuses.Mitigate*Rune). Before, it was ignored.
        s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx = vec![
            crate::spell_bonuses::Fx {
                id: MITIGATE_SPELL,
                value: 20,
                ..Default::default()
            },
            crate::spell_bonuses::Fx {
                id: MITIGATE_DOT,
                value: 10,
                ..Default::default()
            },
        ];
        assert_eq!(s.reduce_damage(client, 100, DamageKind::Spell), 60);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .vitals
            .worn_fx
            .clear();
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
        s.init_buff_runes(&mut buff, &spell, &mob, 0, &mob);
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
        // `Mob::CommonDamage` (attack.cpp:4173) counts an incoming hit success inside `if (damage > 0)` only: a
        // miss (0) or a dodge (-4) costs no counter
        for missed in [0, -4] {
            s.apply_melee_damage(npc, client, &hit(missed)).await;
        }
        let left = |s: &Server| {
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .map(|b| b.row.numhits)
        };
        assert_eq!(left(&s), Some(2), "no success, no counter");
        s.apply_melee_damage(npc, client, &hit(5)).await;
        assert_eq!(left(&s), Some(1));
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

    /// The attempt counters count every swing, hit or miss (`CommonDamage`: incoming on the defender, outgoing on
    /// the attacker); the outgoing success counter only a hit (`CommonOutgoingHitSuccess`).
    #[tokio::test]
    async fn swing_attempt_and_success_counters() {
        let (mut s, client, npc) = world();
        for (id, kind) in [
            (952, NUMHIT_INCOMING_HIT_ATTEMPTS),
            (953, NUMHIT_OUTGOING_HIT_ATTEMPTS),
            (954, NUMHIT_OUTGOING_HIT_SUCCESS),
        ] {
            let mut sp = ds_spell(id, 254, 0, 0);
            sp.numhits_type = kind;
            s.spells.insert_for_test(sp);
        }
        buff_at(&mut s, npc, 0, 952, |r| r.numhits = 5);
        buff_at(&mut s, client, 0, 953, |r| r.numhits = 5);
        buff_at(&mut s, client, 1, 954, |r| r.numhits = 5);
        let left = |s: &mut Server, id: u16, slot: usize| {
            s.buffs_mut(id).unwrap().slots[slot]
                .as_ref()
                .map(|b| b.row.numhits)
        };
        // a miss
        s.deliver_hit(client, npc, hit(0), None).await;
        assert_eq!(
            (
                left(&mut s, npc, 0),
                left(&mut s, client, 0),
                left(&mut s, client, 1)
            ),
            (Some(4), Some(4), Some(5))
        );
        // a hit
        s.deliver_hit(client, npc, hit(5), None).await;
        assert_eq!(
            (
                left(&mut s, npc, 0),
                left(&mut s, client, 0),
                left(&mut s, client, 1)
            ),
            (Some(3), Some(3), Some(4))
        );
    }

    /// `Mob::CommonDamage` (attack.cpp:4062-4066) counts the attempts of every hit that is no spell: the /shield
    /// share that `Damage` hands to the shielder and a script's `Damage` too, not only a swing's.
    #[tokio::test]
    async fn attempt_counters_count_the_shield_share_and_script_damage() {
        let (mut s, client, npc) = world();
        for (id, kind) in [
            (952, NUMHIT_INCOMING_HIT_ATTEMPTS),
            (953, NUMHIT_OUTGOING_HIT_ATTEMPTS),
        ] {
            let mut sp = ds_spell(id, 254, 0, 0);
            sp.numhits_type = kind;
            s.spells.insert_for_test(sp);
        }
        let shielder = s.add_npc(Npc::new(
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
        buff_at(&mut s, shielder, 0, 952, |r| r.numhits = 5);
        buff_at(&mut s, npc, 0, 953, |r| r.numhits = 5);
        let left = |s: &mut Server, id: u16| {
            s.buffs_mut(id).unwrap().slots[0]
                .as_ref()
                .map(|b| b.row.numhits)
        };
        s.entity.mob_mut(client).unwrap().combat.shield.shielder_id = shielder;
        s.entity
            .mob_mut(shielder)
            .unwrap()
            .combat
            .shield
            .shielder_max_distance = 100;
        // one hit on the shielded client is two damages: the shielder's share and the client's rest
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(
            (left(&mut s, shielder), left(&mut s, npc)),
            (Some(4), Some(3))
        );
        s.quest_damage(npc, shielder, 5, 0, 0).await;
        assert_eq!(
            (left(&mut s, shielder), left(&mut s, npc)),
            (Some(3), Some(2))
        );
        // `Client::Damage` returns for a dead player before anything (attack.cpp:1779)
        s.entity.clients.get_mut(&client).unwrap().combat.dead = true;
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(
            (left(&mut s, shielder), left(&mut s, npc)),
            (Some(3), Some(2))
        );
    }

    /// `Mob::Damage(this, amount, 0, SkillEvocation, false)` (a resource tap with a negative base, spell_effects.cpp:9747;
    /// SE_Duration_HP_Pct with a negative base, :4190): spell 0 is no spell, so it is a counted hit.
    #[tokio::test]
    async fn damage_to_oneself_of_no_spell_is_a_counted_hit() {
        let (mut s, client, _npc) = world();
        let mut counted = ds_spell(952, 254, 0, 0);
        counted.numhits_type = NUMHIT_INCOMING_HIT_ATTEMPTS;
        s.spells.insert_for_test(counted);
        let bleed = ds_spell(959, 524, -10, 0);
        s.spells.insert_for_test(bleed);
        buff_at(&mut s, client, 0, 952, |r| r.numhits = 5);
        let left = |s: &Server| {
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .map(|b| b.row.numhits)
        };
        let tap = ds_spell(958, 457, -500, 0);
        s.resource_tap(client, 100, &tap).await;
        assert_eq!(left(&s), Some(4), "resource tap");
        buff_at(&mut s, client, 1, 959, |_| {});
        crate::timer::set_for_test(20_000);
        s.process_spell_ticks().await;
        assert_eq!(left(&s), Some(3), "percent of hit points");
        // a melee lifetap of a negative percent (mob.cpp:6850-6866)
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .buffs
            .stats
            .melee_lifetap = -50;
        s.melee_life_tap(client, 100).await;
        assert_eq!(left(&s), Some(2), "negative melee lifetap");
    }

    /// A detrimental spell that lands or is resisted counts for the caster's outgoing and the target's incoming spells
    /// (`SpellOnTarget`, spells.cpp:4527, :4636); a beneficial one counts for neither.
    #[tokio::test]
    async fn detrimental_spells_count_for_the_spell_hit_counters() {
        for (detrimental, resisted, counted) in [
            (true, false, true),
            (true, true, true),
            (false, false, false),
        ] {
            let (mut s, client, npc) = world();
            for (id, kind) in [(955, NUMHIT_OUTGOING_SPELLS), (956, NUMHIT_INCOMING_SPELLS)] {
                let mut sp = ds_spell(id, 254, 0, 0);
                sp.numhits_type = kind;
                s.spells.insert_for_test(sp);
            }
            buff_at(&mut s, client, 0, 955, |r| r.numhits = 5);
            buff_at(&mut s, npc, 0, 956, |r| r.numhits = 5);
            let mut sp = crate::spell_effects::tests::spell(
                957,
                79,
                if detrimental { -5 } else { 5 },
                0,
                detrimental,
            );
            sp.formula.target_type = 5;
            if resisted {
                // a resist that cannot fail
                sp.formula.resist_type = 1;
                sp.formula.resist_difficulty = 10_000;
            }
            s.spells.insert_for_test(sp);
            s.spell_on_target(client, npc, 957).await;
            let left = |s: &mut Server, id: u16| {
                s.buffs_mut(id).unwrap().slots[0]
                    .as_ref()
                    .map(|b| b.row.numhits)
            };
            let want = if counted { Some(4) } else { Some(5) };
            assert_eq!(
                (left(&mut s, client), left(&mut s, npc)),
                (want, want),
                "detrimental {detrimental} resisted {resisted}"
            );
        }
    }

    #[test]
    fn spell_class_and_subclass_limits() {
        let mut n = nuke();
        n.spell_class = 5;
        n.spell_subclass = 2;
        assert!(focus_allows(&focus_spell(&[(403, 5)]), &n, 10));
        assert!(!focus_allows(&focus_spell(&[(403, 6)]), &n, 10));
        assert!(!focus_allows(&focus_spell(&[(403, -5)]), &n, 10));
        assert!(focus_allows(&focus_spell(&[(403, 4), (403, 5)]), &n, 10));
        assert!(focus_allows(&focus_spell(&[(404, 2)]), &n, 10));
        assert!(!focus_allows(&focus_spell(&[(404, -2)]), &n, 10));
        assert!(!focus_allows(&focus_spell(&[(404, 3)]), &n, 10));
    }

    /// The flat and percent focus kinds take the base value of their effect from a buff of the caster, honour the
    /// limits, and a matching buff with a hit count loses one hit per focused cast.
    #[test]
    fn fc_focus_kinds_read_buffs_and_count_hits() {
        let (mut s, client, _) = world();
        for (id, e, b) in [
            (600, 286, 50),
            (601, 392, 20),
            (602, 399, 25),
            (603, 357, 30),
            (604, 130, -20),
            (605, 131, 40),
        ] {
            s.spells.insert_for_test(focus_of(id, e, b, 0));
        }
        let n = nuke();
        let kinds = [
            (600, FocusKind::FcDamageAmt, 50),
            (601, FocusKind::FcHealAmt, 20),
            (602, FocusKind::Twincast, 25),
            (603, FocusKind::Mute, 30),
            (604, FocusKind::HateMod, -20),
            (605, FocusKind::ReagentCost, 40),
        ];
        for (i, (spell, kind, want)) in kinds.into_iter().enumerate() {
            buff_at(&mut s, client, i, spell, |_| {});
            assert_eq!(s.focus_effect(client, kind, &n), want, "{kind:?}");
            // a different kind finds nothing in that buff
            assert_eq!(s.focus_effect(client, FocusKind::Range, &n), 0);
            s.buffs_mut(client).unwrap().slots[i] = None;
        }
        // SE_TwinCastBlocker (39) in the spell takes the twincast away; a summon item spell no reagent focus
        buff_at(&mut s, client, 0, 602, |_| {});
        let mut blocked = nuke();
        blocked.formula.effect_id[1] = 39;
        assert_eq!(s.focus_effect(client, FocusKind::Twincast, &blocked), 0);
        buff_at(&mut s, client, 1, 605, |_| {});
        let mut summon = nuke();
        summon.formula.effect_id[1] = 32;
        assert_eq!(s.focus_effect(client, FocusKind::ReagentCost, &summon), 0);
        // the hit count of the focusing buff
        let (mut s, client, _) = world();
        s.spells.insert_for_test(focus_of(600, 286, 50, 0));
        buff_at(&mut s, client, 0, 600, |r| r.numhits = 2);
        assert_eq!(s.focus_effect(client, FocusKind::FcDamageAmt, &n), 50);
        assert_eq!(
            s.buffs_mut(client).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .row
                .numhits,
            1
        );
        // a DoT tick does not count
        assert_eq!(
            s.focus_effect_ex(client, FocusKind::FcDamageAmt, &n, true),
            50
        );
        assert_eq!(
            s.buffs_mut(client).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .row
                .numhits,
            1
        );
        assert_eq!(s.focus_effect(client, FocusKind::FcDamageAmt, &n), 50);
        assert!(
            s.buffs_mut(client).unwrap().slots[0].is_none(),
            "last hit fades the buff"
        );
    }

    /// A targeted focus (vulnerability, incoming damage) is read from the buffs of an NPC target.
    #[test]
    fn targeted_focus_reads_npc_buffs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(focus_of(600, 296, 50, 0));
        s.spells.insert_for_test(focus_of(601, 297, 30, 0));
        buff_at(&mut s, npc, 0, 600, |_| {});
        buff_at(&mut s, npc, 1, 601, |_| {});
        let n = nuke();
        assert_eq!(s.focus_effect(npc, FocusKind::Vulnerability, &n), 50);
        assert_eq!(s.focus_effect(npc, FocusKind::DamageAmtIncoming, &n), 30);
        // a caster focus is not read from an NPC's buffs unless the rule says so
        s.spells.insert_for_test(focus_of(602, 286, 9, 0));
        buff_at(&mut s, npc, 2, 602, |_| {});
        assert_eq!(s.focus_effect(npc, FocusKind::FcDamageAmt, &n), 9);
        s.rules.set("Spells:NPC_UseFocusFromSpells", "false");
        assert_eq!(s.focus_effect(npc, FocusKind::FcDamageAmt, &n), 0);
        let _ = client;
    }

    #[test]
    fn cast_spell_on_land_fires_from_the_targets_buffs() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(focus_of(600, 481, 100, 700));
        buff_at(&mut s, npc, 0, 600, |r| r.numhits = 2);
        assert_eq!(s.cast_spell_on_land_spells(npc, client, &nuke()), vec![700]);
        // the buff loses a hit per landing spell, and fades with the last
        assert_eq!(
            s.buffs_mut(npc).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .row
                .numhits,
            1
        );
        // its own spell never triggers it
        let mut own = nuke();
        own.id = 600;
        assert!(s.cast_spell_on_land_spells(npc, client, &own).is_empty());
        // a failed chance roll casts nothing but still costs the hit
        s.spells.insert_for_test(focus_of(601, 481, 0, 701));
        buff_at(&mut s, npc, 1, 601, |r| r.numhits = 3);
        assert!(s.cast_spell_on_land_spells(npc, client, &nuke()).len() <= 1);
        assert_eq!(
            s.buffs_mut(npc).unwrap().slots[1]
                .as_ref()
                .unwrap()
                .row
                .numhits,
            2
        );
        s.cast_spell_on_land_spells(npc, client, &nuke());
        assert!(s.buffs_mut(npc).unwrap().slots[0].is_none());
    }

    /// `Mob:CheckNumHitsRemaining(type, slot, spell)`: the spell's buff, the slot for Matching Spells (7), else
    /// every buff of the type loses a hit.
    #[test]
    fn script_check_numhits_remaining() {
        let (mut s, client, _) = world();
        let mut f = focus_of(600, 481, 100, 700);
        f.numhits_type = 3;
        s.spells.insert_for_test(f);
        buff_at(&mut s, client, 0, 600, |r| r.numhits = 5);
        buff_at(&mut s, client, 1, 600, |r| r.numhits = 5);
        let hits = |s: &mut crate::Server, slot: usize| {
            s.buffs_mut(client).unwrap().slots[slot]
                .as_ref()
                .map(|b| b.row.numhits)
        };
        let check = |s: &mut crate::Server, kind: f64, slot: f64, spell: f64| {
            s.quest_mob_set(client, "CheckNumHitsRemaining", [kind, slot, spell, 0.0]);
        };
        check(&mut s, 7.0, 1.0, 0.0);
        assert_eq!((hits(&mut s, 0), hits(&mut s, 1)), (Some(5), Some(4)));
        check(&mut s, 3.0, -1.0, 0.0);
        assert_eq!((hits(&mut s, 0), hits(&mut s, 1)), (Some(4), Some(3)));
        check(&mut s, 2.0, -1.0, 0.0);
        assert_eq!(
            (hits(&mut s, 0), hits(&mut s, 1)),
            (Some(4), Some(3)),
            "not its type"
        );
        check(&mut s, 3.0, -1.0, 600.0);
        assert_eq!((hits(&mut s, 0), hits(&mut s, 1)), (Some(3), Some(2)));
    }

    /// SE 420 / 421 grow the numhits of a buff the caster lands; SE 422 / 423 limit a focus to spells by numhits.
    #[test]
    fn use_foci_grow_numhits_and_limit_by_them() {
        let (mut s, client, _) = world();
        s.spells.insert_for_test(focus_of(600, 420, 50, 0));
        s.spells.insert_for_test(focus_of(601, 421, 2, 0));
        buff_at(&mut s, client, 0, 600, |_| {});
        buff_at(&mut s, client, 1, 601, |_| {});
        let mut spell = sp(930);
        spell.formula.classes = [10; 16];
        spell.formula.classes[7] = 255;
        spell.numhits = 4;
        spell.numhits_type = 3;
        let mob = s.spell_mob(client).unwrap();
        let mut buff = Buff {
            row: CharacterBuffs {
                spell_id: 930,
                ..Default::default()
            },
            caster: client,
        };
        s.init_buff_runes(&mut buff, &spell, &mob, client, &mob);
        // 4 + 4 * 50% + 2
        assert_eq!(buff.row.numhits, 8);
        let who = FocusWho {
            level: Some(10),
            class: 5,
            race: 1,
            level_cap_applies: false,
            item_click: None,
            caster_level: 0,
            spell_caster: None,
            buff_caster: 0,
            timer: None,
            combat: (false, false),
        };
        let eff = |id, base| FocusEff {
            id,
            base,
            limit: 0,
            max: -1,
        };
        assert!(focus_limits(&[eff(422, 4)], &spell, &who).is_some());
        assert!(focus_limits(&[eff(422, 5)], &spell, &who).is_none());
        assert!(focus_limits(&[eff(423, 3)], &spell, &who).is_some());
        assert!(focus_limits(&[eff(423, 2)], &spell, &who).is_none());
    }

    /// GetActDoTDamage: the landing of a DoT uses up a hit of the damage focus that counts it (SpellEffect's
    /// "dots with hit counters tic down on initial cast"); its ticks leave the count alone.
    #[test]
    fn a_dot_landing_uses_a_focus_hit_and_its_ticks_do_not() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(focus_of(600, 286, 50, 0));
        buff_at(&mut s, client, 0, 600, |r| r.numhits = 3);
        let mut dot = nuke();
        dot.formula.buff_duration = 10;
        dot.formula.buff_duration_formula = 3;
        let hits = |s: &mut Server| {
            s.buffs_mut(client).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .row
                .numhits
        };
        s.act_dot_damage_ex(client, &dot, -10, npc, false);
        assert_eq!(hits(&mut s), 2);
        s.act_dot_damage(client, &dot, -10, npc);
        assert_eq!(hits(&mut s), 2);
    }

    /// SE 511: a focus with a timer applies once per `limit` ms.
    #[test]
    fn focus_timer_min_limits_how_often_a_focus_applies() {
        let (mut s, client, _) = world();
        let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
        f.formula.effect_id[1] = 511;
        f.formula.base_value[1] = 1;
        f.limit_value[1] = 5000;
        s.spells.insert_for_test(f);
        buff_at(&mut s, client, 0, 600, |_| {});
        let n = nuke();
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 0);
        crate::timer::set_for_test(10_000 + 6000);
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
    }

    /// SE 389 clears the recast of the memorized spells it allows, SE 390 locks them out for its milliseconds
    /// (but not the spell being cast).
    #[test]
    fn timer_refresh_and_lockout_touch_the_memorized_spells() {
        let (mut s, client, _) = world();
        s.spells.insert_for_test(nuke());
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells = [u32::MAX; 12];
        c.pp.mem_spells[0] = 10;
        c.casting.start_recast(10, 60_000);
        let refresh = focus_of(600, 389, 1, 0);
        s.focus_timer_effect(client, &refresh, false);
        assert!(!s.entity.clients[&client].casting.recast.contains_key(&10));
        let lock = focus_of(601, 390, 12_000, 0);
        s.focus_timer_effect(client, &lock, true);
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert_eq!(c.casting.recast[&10].remaining(), 12_000);
    }

    /// The same two effects through `land_spell` (the dispatch list of the ids it walks names them).
    #[tokio::test]
    async fn timer_effects_run_when_a_spell_lands() {
        let (mut s, client, _) = world();
        s.spells.insert_for_test(nuke());
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.pp.mem_spells = [u32::MAX; 12];
        c.pp.mem_spells[0] = 10;
        c.casting.start_recast(10, 60_000);
        let mob = s.spell_mob(client).unwrap();
        let refresh = focus_of(600, 389, 1, 0);
        s.spells.insert_for_test(refresh.clone());
        s.land_spell(client, client, &mob, &refresh).await;
        assert!(!s.entity.clients[&client].casting.recast.contains_key(&10));
        let lock = focus_of(601, 390, 12_000, 0);
        s.spells.insert_for_test(lock.clone());
        s.land_spell(client, client, &mob, &lock).await;
        assert_eq!(
            s.entity.clients.get_mut(&client).unwrap().casting.recast[&10].remaining(),
            12_000
        );
    }

    /// `CheckHealAggroAmount`: 2/3 of the heal that is needed, a flat 9 for a buff, the hate focus on top.
    #[test]
    fn heal_aggro_follows_the_heal_and_the_hate_focus() {
        let (mut s, client, npc) = world();
        let mut heal = sp(940);
        heal.formula.effect_id[0] = 0;
        heal.formula.base_value[0] = 300;
        heal.formula.classes = [10; 16];
        heal.formula.classes[7] = 255;
        assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 150), 100);
        assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 0), 1);
        // capped at 800 against a target up to level 50
        heal.formula.base_value[0] = 5000;
        assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 9000), 800);
        // a hate focus scales it
        s.spells.insert_for_test(focus_of(600, 130, 50, 0));
        buff_at(&mut s, client, 0, 600, |_| {});
        assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 9000), 1200);
        // hate_added overrides, never below 0
        heal.hate_added = -5;
        assert_eq!(s.check_heal_aggro_amount(client, &heal, npc, 9000), 0);
    }

    #[test]
    fn trigger_on_cast_fires_the_limit_spell() {
        let (mut s, client, _) = world();
        s.spells.insert_for_test(focus_of(600, 339, 100, 700));
        buff_at(&mut s, client, 0, 600, |_| {});
        assert_eq!(s.trigger_on_cast_spells(client, &nuke()), vec![700]);
        // a focus never answers its own spell
        let mut own = nuke();
        own.id = 600;
        assert!(s.trigger_on_cast_spells(client, &own).is_empty());
        s.spells.insert_for_test(focus_of(601, 339, 0, 701));
        s.buffs_mut(client).unwrap().slots[0] = None;
        buff_at(&mut s, client, 1, 601, |_| {});
        assert!(s.trigger_on_cast_spells(client, &nuke()).is_empty());
    }

    /// `Mob::TryTriggerOnCastFocusEffect` also walks the client's purchased AA ranks (`CalcAAFocus` per rank, then
    /// `TryTriggerOnCastProc(0, ...)`): an AA rank with SE_TriggerOnCast (339) fires its limit spell after a cast.
    /// Before, only worn items, augments and buffs were walked.
    #[test]
    fn an_aa_rank_with_trigger_on_cast_fires_its_spell() {
        let (mut s, client, _) = world();
        assert!(s.trigger_on_cast_spells(client, &nuke()).is_empty());
        crate::aa_audit_tests::give(&mut s, client, &[(900, &[(1, 339, 100, 700)])]);
        assert_eq!(s.trigger_on_cast_spells(client, &nuke()), vec![700]);
        // never the spell that is the proc itself
        let mut own = nuke();
        own.id = 700;
        assert!(s.trigger_on_cast_spells(client, &own).is_empty());
        // a chance of 0 never rolls
        crate::aa_audit_tests::give(&mut s, client, &[(901, &[(1, 339, 0, 701)])]);
        assert!(s.trigger_on_cast_spells(client, &nuke()).is_empty());
    }

    /// `CalcFocusEffect` limits (spell_effects.cpp:5457): SE 140 `LimitMinDur` compares with the duration the spell has
    /// at the caster's level (not its maximum), SE 138 / 141 with another base limit nothing, SE 143 / 144 take
    /// `(uint16)base`, SE 415 reads the item's slot mask. Before, each of them read otherwise.
    #[test]
    fn focus_limit_quirks_follow_calc_focus_effect() {
        let eff = |id, base, limit, max| FocusEff {
            id,
            base,
            limit,
            max,
        };
        let mut n = sp(10);
        n.formula.detrimental = true;
        n.formula.buff_duration = 100;
        n.formula.buff_duration_formula = 0; // worked out as no duration
        let who = FocusWho {
            level: Some(10),
            class: 5,
            race: 1,
            level_cap_applies: true,
            item_click: None,
            caster_level: 30,
            spell_caster: None,
            buff_caster: 0,
            timer: None,
            combat: (false, false),
        };
        assert!(focus_limits(&[eff(140, 50, 0, -1)], &n, &who).is_none());
        assert!(focus_limits(&[eff(140, 0, 0, -1)], &n, &who).is_some());
        assert!(focus_limits(&[eff(138, 2, 0, -1)], &n, &who).is_some());
        assert!(focus_limits(&[eff(138, 1, 0, -1)], &n, &who).is_none());
        n.formula.buff_duration = 0;
        assert!(focus_limits(&[eff(141, 2, 0, -1)], &n, &who).is_some());
        // (uint16) -1 is 65535: no cast time is above it
        n.formula.cast_time = 3000;
        assert!(focus_limits(&[eff(144, -1, 0, -1)], &n, &who).is_some());
        // an item click of an item in slot mask 4 only passes a limit that asks for slot 4
        let click = FocusWho {
            item_click: Some(Some((10, 0, 4))),
            ..who
        };
        assert!(focus_limits(&[eff(415, -1, -1, 4)], &n, &click).is_some());
        assert!(focus_limits(&[eff(415, -1, -1, 8)], &n, &click).is_none());
        // excluding every item click from slot 4
        assert!(focus_limits(&[eff(415, -1000, -1, 4)], &n, &click).is_none());
        assert!(focus_limits(&[eff(415, -1000, -1, 8)], &n, &click).is_some());
    }

    #[test]
    fn extra_focus_limits_and_item_click_rules() {
        let mut n = nuke();
        n.formula.recast_time = 5000;
        n.formula.buff_duration = 10;
        n.formula.base_value[1] = 40;
        n.formula.effect_id[1] = 0;
        // reuse time window, duration max, value min / max of the slot with the effect named by the limit
        assert!(focus_allows(
            &focus_spell(&[(490, 5000), (491, 6000), (495, 10)]),
            &n,
            10
        ));
        assert!(!focus_allows(&focus_spell(&[(491, 4000)]), &n, 10));
        assert!(!focus_allows(&focus_spell(&[(495, 11)]), &n, 10));
        let mut f = focus_spell(&[(479, 50)]);
        f.limit_value[0] = 0;
        assert!(!focus_allows(&f, &n, 10), "base 40 under the minimum 50");
        let mut f = focus_spell(&[(480, 50)]);
        f.limit_value[0] = 0;
        assert!(focus_allows(&f, &n, 10));
        // an item-click only focus fails for a plain cast
        let who = FocusWho {
            level: Some(10),
            class: 0,
            race: 0,
            level_cap_applies: true,
            item_click: None,
            caster_level: 0,
            spell_caster: None,
            buff_caster: 0,
            timer: None,
            combat: (false, false),
        };
        let effs = [FocusEff {
            id: 415,
            base: 10,
            limit: -1,
            max: -1,
        }];
        assert!(focus_limits(&effs, &n, &who).is_none());
        let click = FocusWho {
            item_click: Some(Some((10, 0, 0))),
            ..who
        };
        assert!(focus_limits(&effs, &n, &click).is_some());
        let other = FocusWho {
            item_click: Some(Some((11, 0, 0))),
            ..who
        };
        assert!(focus_limits(&effs, &n, &other).is_none());
        // exclude every click
        let ex = [FocusEff {
            id: 415,
            base: -1000,
            limit: -1,
            max: -1,
        }];
        assert!(focus_limits(&ex, &n, &click).is_none());
        assert!(focus_limits(&ex, &n, &who).is_some());
        // SE 311 LimitCombatSkills: 0 keeps disciplines and procs out; 1 (as the C++ tests it) needs both
        let combat = |base| {
            [FocusEff {
                id: 311,
                base,
                limit: 0,
                max: -1,
            }]
        };
        let with = |combat: (bool, bool)| FocusWho { combat, ..who };
        assert!(focus_limits(&combat(0), &n, &with((false, false))).is_some());
        assert!(focus_limits(&combat(0), &n, &with((true, false))).is_none());
        assert!(focus_limits(&combat(0), &n, &with((false, true))).is_none());
        assert!(focus_limits(&combat(1), &n, &with((false, false))).is_none());
        assert!(focus_limits(&combat(1), &n, &with((true, false))).is_none());
        assert!(focus_limits(&combat(1), &n, &with((true, true))).is_some());
        // same caster (486): 0 fails when the buff was cast by the spell's caster
        let same = FocusWho {
            spell_caster: Some((7, 1)),
            buff_caster: 7,
            timer: None,
            combat: (false, false),
            ..who
        };
        let e0 = [FocusEff {
            id: 486,
            base: 0,
            limit: 0,
            max: -1,
        }];
        assert!(focus_limits(&e0, &n, &same).is_none());
        let e1 = [FocusEff {
            id: 486,
            base: 1,
            limit: 0,
            max: -1,
        }];
        assert!(focus_limits(&e1, &n, &same).is_some());
    }

    /// Spells:UseAdditiveFocusFromWornSlot[WithLimits]: an improved damage focus on an item's worn effect is no
    /// focus of its own, unless a rule makes the worn slot add up (the plain one by the base value, the other
    /// through the focus limits).
    #[test]
    fn a_focus_in_the_worn_effect_slot_adds_up_only_under_the_rules() {
        let (mut s, client, _) = world();
        let mut f = focus_of(700, IMPROVED_DAMAGE, 15, 0);
        f.formula.effect_id[1] = 138; // detrimental spells only
        s.spells.insert_for_test(f);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9101;
        d.Slots = 0x7f_ffff;
        d.Worn.Effect = 700;
        d.Worn.Type = 2;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
        c.vitals.item.worn_effects = vec![(700, 0, false)];
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 0);
        s.rules.set("Spells:UseAdditiveFocusFromWornSlot", "true");
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 15);
        assert_eq!(s.focus_effect(client, FocusKind::Heal, &nuke()), 0);
        // with limits the focus checks pass for the spell: the same amount, and the detrimental limit counts
        s.rules.set("Spells:UseAdditiveFocusFromWornSlot", "false");
        s.rules
            .set("Spells:UseAdditiveFocusFromWornSlotWithLimits", "true");
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke()), 15);
        let mut heal = nuke();
        heal.formula.detrimental = false;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &heal), 0);
    }
}
