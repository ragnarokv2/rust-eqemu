//! The names of the bot spell types, setting categories and base settings (common/spdat.h `spell_type_names`,
//! `spell_type_short_names`, zone/bot.h `bot_setting_category_names`, `botBaseSettings_names`) and the lookups of
//! bot.cpp:12907-12980.

use super::settings::{base, category};
use super::types as t;

/// `spell_type_names`
const SPELL_TYPE_NAMES: &[(u16, &str)] = &[
    (t::NUKE, "Nuke"),
    (t::REGULAR_HEAL, "Regular Heal"),
    (t::ROOT, "Root"),
    (t::BUFF, "Buff"),
    (t::ESCAPE, "Escape"),
    (t::PET, "Pet"),
    (t::LIFETAP, "Lifetap"),
    (t::SNARE, "Snare"),
    (t::DOT, "DoT"),
    (t::DISPEL, "Dispel"),
    (t::IN_COMBAT_BUFF, "In-Combat Buff"),
    (t::MEZ, "Mez"),
    (t::CHARM, "Charm"),
    (t::SLOW, "Slow"),
    (t::DEBUFF, "Debuff"),
    (t::CURE, "Cure"),
    (t::GROUP_CURES, "Group Cure"),
    (t::PET_CURES, "Pet Cure"),
    (t::RESURRECT, "Resurrect"),
    (t::HATE_REDUX, "Hate Reduction"),
    (t::IN_COMBAT_BUFF_SONG, "In-Combat Buff Song"),
    (t::OUT_OF_COMBAT_BUFF_SONG, "Out-of-Combat Buff Song"),
    (t::PRE_COMBAT_BUFF, "Pre-Combat Buff"),
    (t::PRE_COMBAT_BUFF_SONG, "Pre-Combat Buff Song"),
    (t::FEAR, "Fear"),
    (t::STUN, "Stun"),
    (t::COMPLETE_HEAL, "Complete Heal"),
    (t::FAST_HEALS, "Fast Heal"),
    (t::VERY_FAST_HEALS, "Very Fast Heal"),
    (t::GROUP_HEALS, "Group Heal"),
    (t::GROUP_COMPLETE_HEALS, "Group Complete Heal"),
    (t::GROUP_HOT_HEALS, "Group HoT Heal"),
    (t::HOT_HEALS, "HoT Heal"),
    (t::AE_NUKES, "AE Nuke"),
    (t::AE_RAINS, "AE Rain"),
    (t::AE_MEZ, "AE Mez"),
    (t::AE_STUN, "AE Stun"),
    (t::AE_DEBUFF, "AE Debuff"),
    (t::AE_SLOW, "AE Slow"),
    (t::AE_SNARE, "AE Snare"),
    (t::AE_FEAR, "AE Fear"),
    (t::AE_DISPEL, "AE Dispel"),
    (t::AE_ROOT, "AE Root"),
    (t::AE_DOT, "AE DoT"),
    (t::AE_LIFETAP, "AE Lifetap"),
    (t::PBAE_NUKE, "PBAE Nuke"),
    (t::PET_BUFFS, "Pet Buff"),
    (t::PET_REGULAR_HEALS, "Pet Regular Heal"),
    (t::PET_COMPLETE_HEALS, "Pet Complete Heal"),
    (t::PET_FAST_HEALS, "Pet Fast Heal"),
    (t::PET_VERY_FAST_HEALS, "Pet Very Fast Heal"),
    (t::PET_HOT_HEALS, "Pet HoT Heal"),
    (t::DAMAGE_SHIELDS, "Damage Shield"),
    (t::RESIST_BUFFS, "Resist Buff"),
    (t::PET_DAMAGE_SHIELDS, "Pet Damage Shield"),
    (t::PET_RESIST_BUFFS, "Pet Resist Buff"),
    (t::HATE_LINE, "Hate Line"),
    (t::AE_HATE_LINE, "AE Hate Line"),
    (t::LULL, "Lull"),
    (t::TELEPORT, "Teleport"),
    (t::SUCCOR, "Succor"),
    (t::BIND_AFFINITY, "Bind Affinity"),
    (t::IDENTIFY, "Identify"),
    (t::LEVITATE, "Levitate"),
    (t::RUNE, "Rune"),
    (t::WATER_BREATHING, "Water Breathing"),
    (t::SIZE, "Size"),
    (t::INVISIBILITY, "Invisibility"),
    (t::MOVEMENT_SPEED, "Movement Speed"),
    (t::SEND_HOME, "Send Home"),
    (t::SUMMON_CORPSE, "Summon Corpse"),
    (t::AE_LULL, "AE Lull"),
];

/// `spell_type_short_names`
const SPELL_TYPE_SHORT_NAMES: &[(u16, &str)] = &[
    (t::NUKE, "nukes"),
    (t::REGULAR_HEAL, "regularheals"),
    (t::ROOT, "roots"),
    (t::BUFF, "buffs"),
    (t::ESCAPE, "escapes"),
    (t::PET, "pets"),
    (t::LIFETAP, "lifetaps"),
    (t::SNARE, "snares"),
    (t::DOT, "dots"),
    (t::DISPEL, "dispels"),
    (t::IN_COMBAT_BUFF, "incombatbuffs"),
    (t::MEZ, "mez"),
    (t::CHARM, "charms"),
    (t::SLOW, "slows"),
    (t::DEBUFF, "debuffs"),
    (t::CURE, "cures"),
    (t::GROUP_CURES, "groupcures"),
    (t::PET_CURES, "petcures"),
    (t::RESURRECT, "resurrects"),
    (t::HATE_REDUX, "hateredux"),
    (t::IN_COMBAT_BUFF_SONG, "incombatbuffsongs"),
    (t::OUT_OF_COMBAT_BUFF_SONG, "outofcombatbuffsongs"),
    (t::PRE_COMBAT_BUFF, "precombatbuffs"),
    (t::PRE_COMBAT_BUFF_SONG, "precombatbuffsongs"),
    (t::FEAR, "fears"),
    (t::STUN, "stuns"),
    (t::COMPLETE_HEAL, "completeheals"),
    (t::FAST_HEALS, "fastheals"),
    (t::VERY_FAST_HEALS, "veryfastheals"),
    (t::GROUP_HEALS, "groupheals"),
    (t::GROUP_COMPLETE_HEALS, "groupcompleteheals"),
    (t::GROUP_HOT_HEALS, "grouphotheals"),
    (t::HOT_HEALS, "hotheals"),
    (t::AE_NUKES, "aenukes"),
    (t::AE_RAINS, "aerains"),
    (t::AE_MEZ, "aemez"),
    (t::AE_STUN, "aestuns"),
    (t::AE_DEBUFF, "aedebuffs"),
    (t::AE_SLOW, "aeslows"),
    (t::AE_SNARE, "aesnares"),
    (t::AE_FEAR, "aefears"),
    (t::AE_DISPEL, "aedispels"),
    (t::AE_ROOT, "aeroots"),
    (t::AE_DOT, "aedots"),
    (t::AE_LIFETAP, "aelifetaps"),
    (t::PBAE_NUKE, "pbaenukes"),
    (t::PET_BUFFS, "petbuffs"),
    (t::PET_REGULAR_HEALS, "petregularheals"),
    (t::PET_COMPLETE_HEALS, "petcompleteheals"),
    (t::PET_FAST_HEALS, "petfastheals"),
    (t::PET_VERY_FAST_HEALS, "petveryfastheals"),
    (t::PET_HOT_HEALS, "pethotheals"),
    (t::DAMAGE_SHIELDS, "damageshields"),
    (t::RESIST_BUFFS, "resistbuffs"),
    (t::PET_DAMAGE_SHIELDS, "petdamageshields"),
    (t::PET_RESIST_BUFFS, "petresistbuffs"),
    (t::HATE_LINE, "hatelines"),
    (t::AE_HATE_LINE, "aehatelines"),
    (t::LULL, "lull"),
    (t::TELEPORT, "teleport"),
    (t::SUCCOR, "succor"),
    (t::BIND_AFFINITY, "bindaffinity"),
    (t::IDENTIFY, "identify"),
    (t::LEVITATE, "levitate"),
    (t::RUNE, "rune"),
    (t::WATER_BREATHING, "waterbreathing"),
    (t::SIZE, "size"),
    (t::INVISIBILITY, "invisibility"),
    (t::MOVEMENT_SPEED, "movementspeed"),
    (t::SEND_HOME, "sendhome"),
    (t::SUMMON_CORPSE, "summoncorpse"),
    (t::AE_LULL, "aelull"),
];

/// `bot_setting_category_names`
const CATEGORY_NAMES: &[&str] = &[
    "Base Setting",
    "Spell Holds",
    "Spell Delays",
    "Spell Minimum Thresholds",
    "Spell Maximum Thresholds",
    "Spell Resist Limits",
    "Spell Aggro Checks",
    "Spell Min Mana Percent",
    "Spell Max Mana Percent",
    "Spell Min HP Percent",
    "Spell Max HP Percent",
    "Spell Idle Priority",
    "Spell Engaged Priority",
    "Spell Pursue Priority",
    "Spell Target Counts",
    "Spell Announce Casts",
];

/// `bot_setting_category_short_names`
const CATEGORY_SHORT_NAMES: &[&str] = &[
    "BaseSetting",
    "SpellHolds",
    "SpellDelays",
    "SpellMinThresholds",
    "SpellMaxThresholds",
    "SpellResistLimits",
    "SpellAggroChecks",
    "SpellMinManaPct",
    "SpellMaxManaPct",
    "SpellMinHPPct",
    "SpellMaxHPPct",
    "SpellIdlePriority",
    "SpellEngagedPriority",
    "SpellPursuePriority",
    "SpellTargetCounts",
    "SpellAnnounceCasts",
];

/// `botBaseSettings_names` (ids 1 to 13)
const BASE_SETTING_NAMES: &[&str] = &[
    "ShowHelm",
    "FollowDistance",
    "StopMeleeLevel",
    "EnforceSpellSettings",
    "RangedSetting",
    "PetSetTypeSetting",
    "BehindMob",
    "DistanceRanged",
    "IllusionBlock",
    "MaxMeleeRange",
    "MedInCombat",
    "SitHPPct",
    "SitManaPct",
];

/// `Bot::GetSpellTypeNameByID` (bot.cpp:12968)
pub fn spell_type_name(spell_type: u16) -> &'static str {
    if !t::is_valid_bot_spell_type(spell_type) {
        return "UNKNOWN SPELLTYPE";
    }
    SPELL_TYPE_NAMES
        .iter()
        .find(|(id, _)| *id == spell_type)
        .map_or("", |(_, n)| n)
}

/// `Bot::GetSpellTypeShortNameByID` (bot.cpp:12964)
pub fn spell_type_short_name(spell_type: u16) -> &'static str {
    if !t::is_valid_bot_spell_type(spell_type) {
        return "UNKNOWN SPELLTYPE";
    }
    SPELL_TYPE_SHORT_NAMES
        .iter()
        .find(|(id, _)| *id == spell_type)
        .map_or("", |(_, n)| n)
}

/// `Bot::GetSpellTypeIDByShortName` (bot.cpp:12907): the type whose short name the text (lowercased) is; the
/// original types first, then the commanded ones; `u16::MAX` for none.
pub fn spell_type_id_by_short_name(text: &str) -> u16 {
    let lower = text.to_lowercase();
    (t::START..=t::END)
        .chain(t::COMMANDED_START..=t::COMMANDED_END)
        .find(|&i| lower == spell_type_short_name(i))
        .unwrap_or(u16::MAX)
}

/// `Bot::IsValidBotSpellCategory` (bot.cpp:12923)
pub fn is_valid_category(setting_type: u8) -> bool {
    setting_type <= category::SPELL_TYPE_ANNOUNCE_CAST
}

/// `Bot::GetBotSpellCategoryName` (bot.cpp:12928)
pub fn category_name(setting_type: u8) -> &'static str {
    if is_valid_category(setting_type) {
        CATEGORY_NAMES[usize::from(setting_type)]
    } else {
        "UNKNOWN CATEGORY"
    }
}

/// `Bot::GetBotSpellCategoryShortName` (bot.cpp:12932)
pub fn category_short_name(setting_type: u8) -> &'static str {
    if is_valid_category(setting_type) {
        CATEGORY_SHORT_NAMES[usize::from(setting_type)]
    } else {
        "UNKNOWN CATEGORY"
    }
}

/// `Bot::GetBotSpellCategoryIDByShortName` (bot.cpp:12936): case blind; `u16::MAX` for none.
pub fn category_id_by_short_name(text: &str) -> u16 {
    let lower = text.to_lowercase();
    (0..=u16::from(category::SPELL_TYPE_ANNOUNCE_CAST))
        .find(|&i| lower == category_short_name(i as u8).to_lowercase())
        .unwrap_or(u16::MAX)
}

/// `Bot::IsValidBotBaseSetting` (bot.cpp:12946)
pub fn is_valid_base_setting(setting_type: u16) -> bool {
    (base::START..=base::END).contains(&setting_type)
}

/// `Bot::GetBotSettingCategoryName` (bot.cpp:12950): the name of a base setting
pub fn base_setting_name(setting_type: u16) -> &'static str {
    if is_valid_base_setting(setting_type) {
        BASE_SETTING_NAMES[usize::from(setting_type - base::START)]
    } else {
        "UNKNOWN SETTING"
    }
}

/// `Bot::GetBaseSettingIDByShortName` (bot.cpp:12955): the C++ lowercases the text and compares it with the
/// base setting names, which all have capitals, so nothing ever matches (kept): `u16::MAX`.
pub fn base_setting_id_by_name(text: &str) -> u16 {
    let lower = text.to_lowercase();
    (0..=u16::from(category::SPELL_TYPE_ANNOUNCE_CAST))
        .find(|&i| lower == base_setting_name(i))
        .unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// common/spdat.h:763-900, bot.cpp:12907-12980: the names and the lookups.
    #[test]
    fn names_and_lookups() {
        assert_eq!(spell_type_name(t::NUKE), "Nuke");
        assert_eq!(spell_type_name(t::GROUP_HOT_HEALS), "Group HoT Heal");
        assert_eq!(spell_type_name(t::AE_LULL), "AE Lull");
        assert_eq!(
            spell_type_name(t::TELEPORT),
            "UNKNOWN SPELLTYPE",
            "not a bot or commanded type"
        );
        assert_eq!(spell_type_short_name(t::PET_HOT_HEALS), "pethotheals");
        assert_eq!(spell_type_id_by_short_name("AENukes"), t::AE_NUKES);
        assert_eq!(spell_type_id_by_short_name("lull"), t::LULL);
        assert_eq!(spell_type_id_by_short_name("nothing"), u16::MAX);
        assert_eq!(category_short_name(category::SPELL_DELAY), "SpellDelays");
        assert_eq!(category_name(16), "UNKNOWN CATEGORY");
        assert_eq!(category_id_by_short_name("spellholds"), 1);
        assert_eq!(base_setting_name(base::FOLLOW_DISTANCE), "FollowDistance");
        assert_eq!(base_setting_name(0), "UNKNOWN SETTING");
        assert_eq!(
            base_setting_id_by_name("ShowHelm"),
            u16::MAX,
            "the lookup never matches (kept)"
        );
    }
}
