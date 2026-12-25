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
pub(crate) const DAMAGE_SHIELD_COLOR: u32 = 329;
/// OTHER_HIT_NONMELEE
pub(crate) const OTHER_HIT_NONMELEE: u32 = 434;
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
            self.bot_buff_counter(id, spell, left);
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
mod tests;
