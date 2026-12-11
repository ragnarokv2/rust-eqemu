//! `namespace BotSpellTypes` (common/spdat.h:655) and the predicates on it (common/spdat_bot.cpp).

#![allow(non_upper_case_globals)]

macro_rules! types {
    ($($name:ident = $v:expr,)*) => { $(pub const $name: u16 = $v;)* };
}

types! {
    NUKE = 0, REGULAR_HEAL = 1, ROOT = 2, BUFF = 3, ESCAPE = 4, PET = 5, LIFETAP = 6, SNARE = 7, DOT = 8,
    DISPEL = 9, IN_COMBAT_BUFF = 10, MEZ = 11, CHARM = 12, SLOW = 13, DEBUFF = 14, CURE = 15,
    RESURRECT = 16, HATE_REDUX = 17, IN_COMBAT_BUFF_SONG = 18, OUT_OF_COMBAT_BUFF_SONG = 19,
    PRE_COMBAT_BUFF = 20, PRE_COMBAT_BUFF_SONG = 21, FEAR = 22, STUN = 23, HATE_LINE = 24,
    GROUP_CURES = 25, COMPLETE_HEAL = 26, FAST_HEALS = 27, VERY_FAST_HEALS = 28, GROUP_HEALS = 29,
    GROUP_COMPLETE_HEALS = 30, GROUP_HOT_HEALS = 31, HOT_HEALS = 32, AE_NUKES = 33, AE_RAINS = 34,
    AE_MEZ = 35, AE_STUN = 36, AE_DEBUFF = 37, AE_SLOW = 38, AE_SNARE = 39, AE_FEAR = 40,
    AE_DISPEL = 41, AE_ROOT = 42, AE_DOT = 43, AE_LIFETAP = 44, AE_HATE_LINE = 45, PBAE_NUKE = 46,
    PET_BUFFS = 47, PET_REGULAR_HEALS = 48, PET_COMPLETE_HEALS = 49, PET_FAST_HEALS = 50,
    PET_VERY_FAST_HEALS = 51, PET_HOT_HEALS = 52, PET_CURES = 53, DAMAGE_SHIELDS = 54,
    RESIST_BUFFS = 55, PET_DAMAGE_SHIELDS = 56, PET_RESIST_BUFFS = 57,
    // Command Spell Types
    TELEPORT = 100, LULL = 101, SUCCOR = 102, BIND_AFFINITY = 103, IDENTIFY = 104, LEVITATE = 105,
    RUNE = 106, WATER_BREATHING = 107, SIZE = 108, INVISIBILITY = 109, MOVEMENT_SPEED = 110,
    SEND_HOME = 111, SUMMON_CORPSE = 112, AE_LULL = 113,
    // Discipline Types
    DISCIPLINE = 200, DISC_AGGRESSIVE = 201, DISC_DEFENSIVE = 202, DISC_UTILITY = 203,
    START = NUKE, END = PET_RESIST_BUFFS, COMMANDED_START = LULL, COMMANDED_END = AE_LULL,
    DISCIPLINE_START = DISCIPLINE, DISCIPLINE_END = DISC_UTILITY,
    // the last id of the original bot spell types; the rest are sub types
    PARENT_TYPE_END = PRE_COMBAT_BUFF_SONG,
}

/// `IsBotSpellTypeDetrimental` (spdat_bot.cpp:22)
pub fn is_detrimental(t: u16) -> bool {
    matches!(
        t,
        NUKE | ROOT
            | LIFETAP
            | SNARE
            | DOT
            | DISPEL
            | MEZ
            | CHARM
            | SLOW
            | DEBUFF
            | HATE_REDUX
            | FEAR
            | STUN
            | AE_NUKES
            | AE_RAINS
            | AE_MEZ
            | AE_STUN
            | AE_DEBUFF
            | AE_SLOW
            | AE_SNARE
            | AE_FEAR
            | AE_DISPEL
            | AE_ROOT
            | AE_DOT
            | AE_LIFETAP
            | PBAE_NUKE
            | LULL
            | AE_LULL
            | HATE_LINE
            | AE_HATE_LINE
    )
}

/// `IsBotSpellTypeBeneficial` (spdat_bot.cpp:62)
pub fn is_beneficial(t: u16) -> bool {
    matches!(
        t,
        REGULAR_HEAL
            | COMPLETE_HEAL
            | GROUP_COMPLETE_HEALS
            | FAST_HEALS
            | VERY_FAST_HEALS
            | GROUP_HEALS
            | GROUP_HOT_HEALS
            | HOT_HEALS
            | PET_REGULAR_HEALS
            | PET_COMPLETE_HEALS
            | PET_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | PET_HOT_HEALS
            | BUFF
            | CURE
            | GROUP_CURES
            | PET_CURES
            | DAMAGE_SHIELDS
            | IN_COMBAT_BUFF_SONG
            | OUT_OF_COMBAT_BUFF_SONG
            | PET
            | PET_BUFFS
            | PRE_COMBAT_BUFF
            | PRE_COMBAT_BUFF_SONG
            | PET_DAMAGE_SHIELDS
            | PET_RESIST_BUFFS
            | RESIST_BUFFS
            | RESURRECT
            | TELEPORT
            | SUCCOR
            | BIND_AFFINITY
            | IDENTIFY
            | LEVITATE
            | RUNE
            | WATER_BREATHING
            | SIZE
            | INVISIBILITY
            | MOVEMENT_SPEED
            | SEND_HOME
            | SUMMON_CORPSE
    )
}

/// `BotSpellTypeUsesTargetSettings` (spdat_bot.cpp:112)
pub fn uses_target_settings(t: u16) -> bool {
    matches!(
        t,
        REGULAR_HEAL
            | COMPLETE_HEAL
            | GROUP_COMPLETE_HEALS
            | FAST_HEALS
            | VERY_FAST_HEALS
            | GROUP_HEALS
            | GROUP_HOT_HEALS
            | HOT_HEALS
            | PET_REGULAR_HEALS
            | PET_COMPLETE_HEALS
            | PET_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | PET_HOT_HEALS
            | BUFF
            | CURE
            | GROUP_CURES
            | PET_CURES
            | DAMAGE_SHIELDS
            | PET_DAMAGE_SHIELDS
            | PET_BUFFS
            | RESIST_BUFFS
            | PET_RESIST_BUFFS
            | TELEPORT
            | SUCCOR
            | BIND_AFFINITY
            | IDENTIFY
            | LEVITATE
            | RUNE
            | WATER_BREATHING
            | SIZE
            | INVISIBILITY
            | MOVEMENT_SPEED
            | SEND_HOME
            | SUMMON_CORPSE
    )
}

/// `IsBotSpellTypeInnate` (spdat_bot.cpp:156): the types a class list gives with priority 0
pub fn is_innate(t: u16) -> bool {
    matches!(
        t,
        AE_NUKES
            | AE_RAINS
            | PBAE_NUKE
            | NUKE
            | AE_DISPEL
            | DISPEL
            | AE_ROOT
            | ROOT
            | AE_SLOW
            | SLOW
            | CHARM
            | AE_DEBUFF
            | DEBUFF
            | AE_DOT
            | DOT
            | AE_LIFETAP
            | LIFETAP
            | AE_STUN
            | STUN
            | AE_MEZ
            | MEZ
            | LULL
            | AE_LULL
            | HATE_LINE
            | AE_HATE_LINE
    )
}

/// `IsAEBotSpellType` (spdat_bot.cpp:191)
pub fn is_ae(t: u16) -> bool {
    matches!(
        t,
        AE_DEBUFF
            | AE_FEAR
            | AE_MEZ
            | AE_NUKES
            | AE_RAINS
            | AE_SLOW
            | AE_SNARE
            | AE_STUN
            | AE_DISPEL
            | AE_DOT
            | PBAE_NUKE
            | AE_LIFETAP
            | AE_ROOT
            | AE_HATE_LINE
            | AE_LULL
    )
}

/// `IsGroupBotSpellType` (spdat_bot.cpp:216)
pub fn is_group(t: u16) -> bool {
    matches!(
        t,
        GROUP_CURES | GROUP_COMPLETE_HEALS | GROUP_HEALS | GROUP_HOT_HEALS
    )
}

/// `IsGroupTargetOnlyBotSpellType` (spdat_bot.cpp:230)
pub fn is_group_target_only(t: u16) -> bool {
    matches!(t, GROUP_CURES | GROUP_COMPLETE_HEALS | GROUP_HEALS)
}

/// `IsPetBotSpellType` (spdat_bot.cpp:243)
pub fn is_pet(t: u16) -> bool {
    matches!(
        t,
        PET_BUFFS
            | PET_REGULAR_HEALS
            | PET_COMPLETE_HEALS
            | PET_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | PET_HOT_HEALS
            | PET_DAMAGE_SHIELDS
            | PET_RESIST_BUFFS
            | PET_CURES
    )
}

/// `IsClientBotSpellType` (spdat_bot.cpp:262)
pub fn is_client(t: u16) -> bool {
    matches!(
        t,
        REGULAR_HEAL
            | COMPLETE_HEAL
            | GROUP_COMPLETE_HEALS
            | FAST_HEALS
            | VERY_FAST_HEALS
            | GROUP_HEALS
            | GROUP_HOT_HEALS
            | HOT_HEALS
            | PET_REGULAR_HEALS
            | PET_COMPLETE_HEALS
            | PET_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | PET_HOT_HEALS
            | BUFF
            | CURE
            | GROUP_CURES
            | PET_CURES
            | DAMAGE_SHIELDS
            | PET_DAMAGE_SHIELDS
            | PET_BUFFS
            | RESIST_BUFFS
            | PET_RESIST_BUFFS
    )
}

/// `IsHealBotSpellType` (spdat_bot.cpp:294)
pub fn is_heal(t: u16) -> bool {
    matches!(
        t,
        VERY_FAST_HEALS
            | FAST_HEALS
            | REGULAR_HEAL
            | GROUP_HEALS
            | COMPLETE_HEAL
            | GROUP_COMPLETE_HEALS
            | HOT_HEALS
            | GROUP_HOT_HEALS
            | PET_REGULAR_HEALS
            | PET_COMPLETE_HEALS
            | PET_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | PET_HOT_HEALS
    )
}

/// `BotSpellTypeRequiresLoS` (spdat_bot.cpp:317)
pub fn requires_los(t: u16) -> bool {
    if is_ae(t) {
        // these gather their own targets later
        return false;
    }
    !matches!(
        t,
        REGULAR_HEAL
            | GROUP_COMPLETE_HEALS
            | COMPLETE_HEAL
            | FAST_HEALS
            | VERY_FAST_HEALS
            | GROUP_HEALS
            | GROUP_HOT_HEALS
            | HOT_HEALS
            | PET_REGULAR_HEALS
            | PET_COMPLETE_HEALS
            | PET_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | PET_HOT_HEALS
            | IN_COMBAT_BUFF
    )
}

/// `BotSpellTypeRequiresTarget` (spdat_bot.cpp:345)
pub fn requires_target(t: u16) -> bool {
    !matches!(t, PET | SUCCOR)
}

/// `BotSpellTypeRequiresAEChecks` (spdat_bot.cpp:357)
pub fn requires_ae_checks(t: u16) -> bool {
    t != AE_MEZ
}

/// `RequiresStackCheck` (spdat_bot.cpp:368)
pub fn requires_stack_check(t: u16) -> bool {
    !matches!(
        t,
        VERY_FAST_HEALS
            | PET_VERY_FAST_HEALS
            | FAST_HEALS
            | PET_FAST_HEALS
            | REGULAR_HEAL
            | PET_REGULAR_HEALS
            | COMPLETE_HEAL
            | PET_COMPLETE_HEALS
            | GROUP_COMPLETE_HEALS
            | RESURRECT
    )
}

/// `IsCommandedBotSpellType` (spdat_bot.cpp:388)
pub fn is_commanded(t: u16) -> bool {
    matches!(
        t,
        CHARM
            | AE_FEAR
            | FEAR
            | RESURRECT
            | AE_LULL
            | LULL
            | TELEPORT
            | SUCCOR
            | BIND_AFFINITY
            | IDENTIFY
            | LEVITATE
            | RUNE
            | WATER_BREATHING
            | SIZE
            | INVISIBILITY
            | MOVEMENT_SPEED
            | SEND_HOME
            | SUMMON_CORPSE
    )
}

/// `IsPullingBotSpellType` (spdat_bot.cpp:416)
pub fn is_pulling(t: u16) -> bool {
    matches!(
        t,
        NUKE | LIFETAP | SNARE | DOT | DISPEL | SLOW | DEBUFF | STUN | HATE_LINE
    )
}

/// `GetPetBotSpellType` (spdat_bot.cpp:464), and `Bot::GetPetBotSpellType` (bot.cpp:12880), which is the same table
pub fn pet_type(t: u16) -> u16 {
    match t {
        BUFF => PET_BUFFS,
        REGULAR_HEAL => PET_REGULAR_HEALS,
        COMPLETE_HEAL => PET_COMPLETE_HEALS,
        FAST_HEALS => PET_FAST_HEALS,
        VERY_FAST_HEALS => PET_VERY_FAST_HEALS,
        HOT_HEALS => PET_HOT_HEALS,
        CURE => PET_CURES,
        DAMAGE_SHIELDS => PET_DAMAGE_SHIELDS,
        RESIST_BUFFS => PET_RESIST_BUFFS,
        _ => t,
    }
}

/// `IsBotBuffSpellType` (spdat_bot.cpp:491)
pub fn is_buff(t: u16) -> bool {
    matches!(
        t,
        BUFF | PET_BUFFS | RESIST_BUFFS | PET_RESIST_BUFFS | DAMAGE_SHIELDS | PET_DAMAGE_SHIELDS
    )
}

/// `Bot::GetParentSpellType` (bot.cpp:11567): the type a spell list is indexed by for this type.
pub fn parent_type(t: u16) -> u16 {
    match t {
        AE_NUKES | AE_RAINS | AE_STUN | PBAE_NUKE | NUKE | STUN => NUKE,
        REGULAR_HEAL | COMPLETE_HEAL | GROUP_COMPLETE_HEALS | FAST_HEALS | VERY_FAST_HEALS
        | GROUP_HEALS | GROUP_HOT_HEALS | HOT_HEALS | PET_REGULAR_HEALS | PET_COMPLETE_HEALS
        | PET_FAST_HEALS | PET_VERY_FAST_HEALS | PET_HOT_HEALS => REGULAR_HEAL,
        BUFF | PET_BUFFS | DAMAGE_SHIELDS | PET_DAMAGE_SHIELDS | RESIST_BUFFS
        | PET_RESIST_BUFFS | BIND_AFFINITY | IDENTIFY | LEVITATE | RUNE | WATER_BREATHING
        | SIZE | INVISIBILITY | MOVEMENT_SPEED => BUFF,
        AE_MEZ | MEZ => MEZ,
        AE_DEBUFF | DEBUFF => DEBUFF,
        AE_SLOW | SLOW => SLOW,
        AE_SNARE | SNARE => SNARE,
        AE_FEAR | FEAR => FEAR,
        GROUP_CURES | CURE | PET_CURES => CURE,
        AE_ROOT | ROOT => ROOT,
        AE_DISPEL | DISPEL => DISPEL,
        AE_DOT | DOT => DOT,
        AE_LIFETAP | LIFETAP => LIFETAP,
        AE_LULL | LULL => LULL,
        HATE_LINE | AE_HATE_LINE => HATE_LINE,
        _ => t,
    }
}

/// `Bot::IsValidBotSpellType` (bot.cpp:11659)
pub fn is_valid_bot_spell_type(t: u16) -> bool {
    (START..=END).contains(&t) || (COMMANDED_START..=COMMANDED_END).contains(&t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// common/spdat.h:655-728: the ids of the types are what `bot_spells_entries.type` holds.
    #[test]
    fn the_ids_are_the_cpp_ids() {
        assert_eq!((NUKE, REGULAR_HEAL, PRE_COMBAT_BUFF_SONG), (0, 1, 21));
        assert_eq!((PET_RESIST_BUFFS, TELEPORT, AE_LULL), (57, 100, 113));
        assert_eq!((DISCIPLINE, DISC_UTILITY, PARENT_TYPE_END), (200, 203, 21));
    }

    /// spdat_bot.cpp:22-110, 156-190: a nuke is detrimental and innate (priority 0 in a list), a heal is neither.
    #[test]
    fn detrimental_beneficial_and_innate() {
        assert!(is_detrimental(NUKE) && is_innate(NUKE) && !is_beneficial(NUKE));
        assert!(
            is_beneficial(REGULAR_HEAL)
                && !is_detrimental(REGULAR_HEAL)
                && !is_innate(REGULAR_HEAL)
        );
        assert!(is_innate(AE_LULL) && !is_innate(FEAR) && !is_innate(PET));
    }

    /// spdat_bot.cpp:191-345, 368-387: the AE, group and pet groups; a heal needs no stack check or sight.
    #[test]
    fn groups_and_requirements() {
        assert!(is_ae(PBAE_NUKE) && !is_ae(NUKE));
        assert!(is_group(GROUP_HOT_HEALS) && !is_group_target_only(GROUP_HOT_HEALS));
        assert!(is_pet(PET_CURES) && !is_pet(CURE));
        assert!(!requires_los(FAST_HEALS) && !requires_los(AE_NUKES) && requires_los(NUKE));
        assert!(!requires_target(PET) && requires_target(NUKE));
        assert!(
            !requires_ae_checks(AE_MEZ)
                && !requires_stack_check(RESURRECT)
                && requires_stack_check(BUFF)
        );
        assert_eq!(pet_type(CURE), PET_CURES);
        assert_eq!(pet_type(NUKE), NUKE);
        // bot.cpp:11567: the parent type of a spell list index
        assert_eq!(parent_type(PBAE_NUKE), NUKE);
        assert_eq!(parent_type(GROUP_HOT_HEALS), REGULAR_HEAL);
        assert_eq!(parent_type(AE_LULL), LULL);
        assert_eq!(parent_type(CHARM), CHARM);
        assert!(is_valid_bot_spell_type(PET_RESIST_BUFFS) && is_valid_bot_spell_type(LULL));
        assert!(!is_valid_bot_spell_type(DISCIPLINE) && !is_valid_bot_spell_type(TELEPORT));
    }
}
