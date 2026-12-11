//! Bot spell AI (`zone/botspellsai.cpp` and the spell parts of `zone/bot.cpp`): the spell types, a bot's spell
//! list, the casting chances, and (later) the choice of a spell per type and the cast itself.
//!
//! - `types.rs`: `namespace BotSpellTypes` and the predicates of `common/spdat_bot.cpp`.
//! - `settings.rs`: the spell type settings of a bot and their defaults.
//! - `timers.rs`: a bot's spell recast timers (`bot_timers`).
//! - `state.rs`: what a bot holds of its spell AI, and loading it.
//! - `spdat.rs`: the `common/spdat.cpp` predicates the bot AI uses and `Bot::IsValidSpellTypeBySpellID`.
//! - `chances.rs`: `LoadBotSpellCastingChances`.
//! - `names.rs`: the names of the spell types, setting categories and base settings.
//! - `casting.rs`: the casting checks of a bot (`CastChecks` and what it calls).
//! - `list.rs`: the list a bot casts from (`GetBotSpells`, `AI_AddBotSpells`), the `bot_spell_settings` of a
//!   bot and `GetChanceToCastBySpellType`.

pub mod ai_cast;
pub mod ai_check;
pub mod cast;
pub mod casting;
pub mod chances;
pub mod checks;
pub mod cure;
pub mod immunity;
pub mod list;
pub mod mez;
pub mod min_levels;
pub mod names;
pub mod nukes;
pub mod prioritized;
pub mod selectors;
pub mod settings;
pub mod spdat;
pub mod state;
pub mod targets;
pub mod timers;
pub mod types;
pub mod ultimate;
