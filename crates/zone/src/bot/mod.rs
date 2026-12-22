//! Bots (`zone/bot.cpp`, `bot_database.cpp`). The C++ `Bot` derives from `NPC`; here a bot is an
//! [`Npc`](crate::npc::Npc) whose `bot` field is `Some(BotState)`, so the combat, movement and spell
//! code of NPCs serves it and the bot code only holds what a bot adds.
//!
//! Layout (one place per concern, so two workers do not collide):
//! - `mod.rs`: [`BotState`], the stance constants.
//! - `db.rs`: `bot_data` / `bot_stances` reads and writes (`BotDatabase`).
//! - `base_stats.rs`: `Bot::GenerateBaseStats`.
//! - `spawn.rs`: `Bot::FillNPCTypeStruct`, `LoadBot`, `Spawn`, `Camp`, `Depop`, `Save` on `Server`.
//! - `spells/`: the bot spell AI (`botspellsai.cpp`).
//! - `commands/` (the `^` parser and the bot commands) is added by the commands worker.
//!
//! With `Bots:Enabled` false nothing here runs: no `Npc` ever gets a `BotState`.

pub mod aas;
pub mod ai;
pub mod apply_spell;
pub mod attack_rounds;
pub mod auto_defend;
pub mod base_stats;
pub mod blocked_buffs;
pub mod buffs;
pub mod calc;
pub mod class_attacks;
pub mod click;
pub mod client_settings;
pub mod commands;
pub mod db;
pub mod endurance;
pub mod evade;
pub mod group;
pub mod heal_rotation;
pub mod items;
pub mod level;
pub mod lua_ops;
pub mod owner;
pub mod pet_db;
pub mod pets;
pub mod process;
pub mod raid;
pub mod ranged;
pub mod spawn;
pub mod spells;
pub mod trade;
pub mod vitals;
pub mod zoned;

/// `namespace Stance` (common/emu_constants.h:722).
pub mod stance {
    pub const UNKNOWN: u8 = 0;
    pub const PASSIVE: u8 = 1;
    pub const BALANCED: u8 = 2;
    pub const EFFICIENT: u8 = 3;
    pub const REACTIVE: u8 = 4;
    pub const AGGRESSIVE: u8 = 5;
    pub const ASSIST: u8 = 6;
    pub const BURN: u8 = 7;
    pub const EFFICIENT2: u8 = 8;
    pub const AE_BURN: u8 = 9;
}

/// One item of a bot's `m_inv`: what the spawn packet and the stats read.
#[derive(Clone)]
pub struct WornItem {
    pub slot: i16,
    pub item: std::sync::Arc<eq_rof2::structs::emu::ItemData>,
    /// `inst_color`, 0 for none (then the item's own color)
    pub color: u32,
    /// the instance as `m_inv` holds it (charges, attunement, augments), for what is given back
    pub inst: Option<std::sync::Arc<crate::item_instance::ItemInstance>>,
    /// the charges of the instance (`LoadItems`: 65535 -> -1, 0 of a stack -> 1); ammo is spent from here
    pub charges: i16,
}

/// What a `Bot` has beyond an `NPC` (zone/bot.h). Grows with the phases; the fields are the C++ names
/// without the underscore.
#[derive(Clone)]
pub struct BotState {
    /// `_botID`
    pub bot_id: u32,
    /// `_botOwnerCharacterID`
    pub owner_character_id: u32,
    /// `_botOwner`: the owner's entity id while the owner is in the zone
    pub owner: Option<u16>,
    /// `npc_spells_id` (`SetBotSpellID`)
    pub spells_id: u32,
    /// `_lastZoneId`
    pub last_zone_id: u16,
    /// `_lastTotalPlayTime` (seconds) and `_startTotalPlayTime` (unix time of the load)
    pub last_total_play_time: f64,
    pub start_total_play_time: i64,
    /// `_baseRace`, `_baseGender`: what an illusion does not change
    pub base_race: u16,
    pub base_gender: u8,
    /// `_surname`, `m_suffix`/`m_title` (`SetSurname`, `SetTitle`, `SetSuffix`)
    pub surname: String,
    pub title: String,
    pub suffix: String,
    /// `_baseSTR` ... `_baseCorrup`, `_baseATK`: what `Save` writes (`GenerateBaseStats` does not change them)
    pub base: base_stats::Stats,
    /// `_baseAC`
    pub base_ac: i32,
    /// `m_inv`: the worn items (`BotDatabase::LoadItems`, slots 0..=22 only), by slot
    pub worn: Vec<WornItem>,
    /// slots whose last write nobody can tell the outcome of (`db::Moved::Unknown`): nothing is given to or
    /// taken from them until the bot is loaded again
    pub closed_slots: Vec<i16>,
    /// what `Bot::Process` keeps (process.rs)
    pub process: process::ProcessState,
    /// `_botStance`
    pub stance: u8,
    /// `_showHelm`: true by default (`GetDefaultBotBaseSetting`)
    pub show_helm: bool,
    /// `_spawnStatus` (`SetSpawnStatus`)
    pub spawn_status: bool,
    /// `SetExpansionBitmask`
    pub expansion_bitmask: i32,
    /// the bot's `HeroicBonusBucket` data buckets (`Mob::CheckHeroicBonusesDataBuckets`), read when it spawns with
    /// `Character:HeroicStatsUseDataBucketsToScale` on
    pub heroic_buckets: std::collections::HashMap<String, f32>,
    /// `m_guard_flag`, `m_hold_flag`, `m_attack_flag`, `m_manual_follow` (the `^guard`, `^hold`, `^attack` and
    /// `^follow` orders; commands/orders.rs)
    pub orders: commands::orders::Orders,
    /// the spell AI data: `AIBot_spells`, the spell type settings (spells/state.rs)
    pub spell_ai: spells::state::BotSpellAi,
    /// `_botInspectMessage`: the text the bot's inspect window shows (`BotDatabase::LoadInspectMessage`)
    pub inspect_message: String,
    /// `bot_blocked_buffs`: the beneficial spells that may not land on the bot or its pet
    pub blocked_buffs: Vec<blocked_buffs::BlockedBuff>,
    /// the base settings besides `show_helm` and the enforce flag (spells/settings.rs)
    pub base_settings: spells::settings::BaseSettings,
    /// `m_raid_grouped` (`SetRaidGrouped`), `m_stored_raid` (the raid's id), `m_verified_raid`
    pub raid: RaidLink,
    /// what `CalcBonuses` leaves (calc.rs)
    pub calc: calc::BotCalc,
}

/// What a bot keeps of its raid (`IsRaidGrouped`, `GetStoredRaid`, `GetVerifiedRaid`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RaidLink {
    pub grouped: bool,
    pub stored_raid: Option<u32>,
    pub verified: bool,
}

impl BotState {
    /// `Bot::SetDefaultBotStance`: aggressive for a warrior, else balanced (bot.cpp:7939).
    pub fn default_stance(class: u8) -> u8 {
        if class == 1 {
            stance::AGGRESSIVE
        } else {
            stance::BALANCED
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// bot.cpp:7939-7941 `Bot::SetDefaultBotStance`.
    #[test]
    fn warriors_default_to_aggressive_everyone_else_balanced() {
        assert_eq!(BotState::default_stance(1), stance::AGGRESSIVE);
        assert_eq!(BotState::default_stance(2), stance::BALANCED);
        assert_eq!(BotState::default_stance(16), stance::BALANCED);
    }
}
