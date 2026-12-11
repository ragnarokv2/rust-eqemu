//! The per spell type setting commands (zone/bot_commands/bot_spell_{holds,delays,min_thresholds,
//! max_thresholds,resist_limits,aggro_checks,min_mana_pct,max_mana_pct,min_hp_pct,max_hp_pct,idle_priority,
//! engaged_priority,pursue_priority,target_count,announce_cast}.cpp). The C++ files are one shape with their own
//! texts, so one function runs them with a [`Spec`] each; every message and check is the file's own.
//!
//! The help text is generated from the C++ (`help_text`). The priority commands are `Bot::SetSpellTypePriority` and
//! `Bot::GetSpellTypePriority` (bot.h:624) over `set_type_setting` and `SpellSettings::get`.
//! TODO(B6): the settings a client has for itself (`^spelldelays` and the thresholds with the owner targeted) need
//! `Client::m_bot_spell_settings`; the commands answer that it is not ported.

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::spells::names::{
    spell_type_id_by_short_name, spell_type_name, spell_type_short_name,
};
use crate::bot::spells::settings::category as cat;
use crate::bot::spells::types as t;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_rest::CommandHelp;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Holds,
    Delays,
    MinThresholds,
    MaxThresholds,
    ResistLimits,
    AggroChecks,
    MinManaPct,
    MaxManaPct,
    MinHpPct,
    MaxHpPct,
    IdlePriority,
    EngagedPriority,
    PursuePriority,
    TargetCount,
    AnnounceCast,
}

/// How a value reads in a message
#[derive(Clone, Copy)]
enum Fmt {
    Plain,
    EnabledDisabled,
    /// `value / 1000.00`
    Seconds,
}

fn fmt_value(f: Fmt, v: i64) -> String {
    match f {
        Fmt::Plain => v.to_string(),
        Fmt::EnabledDisabled => if v != 0 { "enabled" } else { "disabled" }.to_string(),
        Fmt::Seconds => format!("{}", v as f64 / 1000.0),
    }
}

/// What each file differs in
struct Spec {
    func: &'static str,
    alias: &'static str,
    note: &'static str,
    category: u8,
    /// the allowed values and the message when it is outside
    lo: u32,
    hi: u32,
    range_msg: String,
    cur: &'static str,
    single: &'static str,
    multi: &'static str,
    /// how the bot's value reads in `cur` and `single`; `multi_fmt` how the given value reads in `multi`
    fmt: Fmt,
    multi_fmt: Fmt,
    /// the file sets `actionable_arg` to "target" when it is empty
    default_target: bool,
    /// the file reads `Client::m_bot_spell_settings` when the owner is targeted
    client_aware: bool,
    /// the file skips bots in the passive stance
    passive: bool,
    /// the file takes `list`
    priority: Option<u8>,
    /// aggro_checks says the invalid type with a link
    link_invalid_type: bool,
}

fn spec(kind: Kind) -> Spec {
    let pct = |what: &str| format!("You must enter a value between 0-100 (0% to 100% of {what}).");
    let on_off = "You must enter either 0 for disabled or 1 for enabled.".to_string();
    let prio = format!(
        "You must enter a value between {} and {}.",
        t::START,
        t::END
    );
    let base = Spec {
        func: "",
        alias: "",
        note: "",
        category: 0,
        lo: 0,
        hi: 0,
        range_msg: String::new(),
        cur: "",
        single: "",
        multi: "",
        fmt: Fmt::Plain,
        multi_fmt: Fmt::Plain,
        default_target: false,
        client_aware: false,
        passive: true,
        priority: None,
        link_invalid_type: false,
    };
    match kind {
        Kind::Holds => Spec {
            func: "bot_command_spell_holds",
            alias: "spellholds",
            note: "Toggles whether or not bots can cast certain spell types.",
            category: cat::SPELL_HOLD,
            hi: 1,
            range_msg: on_off,
            cur: "{name} says, 'My [{ty}] spell hold is currently [{v}].'",
            single: "{name} says, 'My [{ty}] spell hold was [{v}].'",
            multi: "{n} of your bots [{tv}] their [{ty}] spell hold.",
            fmt: Fmt::EnabledDisabled,
            multi_fmt: Fmt::EnabledDisabled,
            passive: false,
            ..base
        },
        Kind::Delays => Spec {
            func: "bot_command_spell_delays",
            alias: "spelldelays",
            note: "Controls how long a bot will wait between casts of different spell types.",
            category: cat::SPELL_DELAY,
            lo: 100,
            hi: 60000,
            range_msg: "You must enter a value between 100-60000 (100ms to 60s).".into(),
            cur: "{name} says, 'My [{ty}] spell delay is currently [{v}] seconds.'",
            single: "{name} says, 'My [{ty}] spell delay was set to [{v}] seconds.'",
            multi: "{n} of your bots set their [{ty}] spell delay to [{tv}] seconds.",
            fmt: Fmt::Seconds,
            multi_fmt: Fmt::Seconds,
            default_target: true,
            client_aware: true,
            ..base
        },
        Kind::MinThresholds => Spec {
            func: "bot_command_spell_min_thresholds",
            alias: "spellminthresholds",
            note: "Controls at what target HP % the bot will stop casting different spell types.",
            category: cat::SPELL_MIN_THRESHOLD,
            hi: 100,
            range_msg: pct("health"),
            cur: "{name} says, 'My [{ty}] minimum threshold is currently [{v}%].'",
            single: "{name} says, 'My [{ty}] minimum threshold was set to [{v}%].'",
            multi: "{n} of your bots set their [{ty}] minimum threshold to [{tv}%].",
            default_target: true,
            client_aware: true,
            ..base
        },
        Kind::MaxThresholds => Spec {
            func: "bot_command_spell_max_thresholds",
            alias: "spellmaxthresholds",
            note: "Controls at what target HP % the bot will start casting different spell types.",
            category: cat::SPELL_MAX_THRESHOLD,
            hi: 100,
            range_msg: pct("health"),
            cur: "{name} says, 'My [{ty}] maximum threshold is currently [{v}%].'",
            single: "{name} says, 'My [{ty}] maximum threshold was set to [{v}%].'",
            multi: "{n} of your bots set their [{ty}] maximum threshold to [{tv}%].",
            default_target: true,
            client_aware: true,
            ..base
        },
        Kind::ResistLimits => Spec {
            func: "bot_command_spell_resist_limits",
            alias: "spellresistlimits",
            note: "Sets the limit of a target's resists to where a bot won't attempt to cast due to resist chances.",
            category: cat::SPELL_TYPE_RESIST_LIMIT,
            hi: 1000,
            range_msg: "You must enter a value between 1-1000.".into(),
            cur: "{name} says, 'My [{ty}] resist limit is currently [{v}].'",
            single: "{name} says, 'My [{ty}] resist limit was set to [{v}].'",
            multi: "{n} of your bots set their [{ty}] resist limit to [{tv}].",
            ..base
        },
        Kind::AggroChecks => Spec {
            func: "bot_command_spell_aggro_checks",
            alias: "spellaggrochecks",
            note: "Toggles whether or not bots will cast a spell type if they think it will get them aggro.",
            category: cat::SPELL_TYPE_AGGRO_CHECK,
            hi: 1,
            range_msg: on_off,
            cur: "{name} says, 'My [{ty}] aggro check is currently [{v}].'",
            single: "{name} says, 'My [{ty}] aggro check was [{v}].'",
            // upstream: the spell type name stands where the verb is and the value where the type is
            multi: "{n} of your bots [{ty}] their [{tv}] aggro check.",
            fmt: Fmt::EnabledDisabled,
            multi_fmt: Fmt::EnabledDisabled,
            link_invalid_type: true,
            ..base
        },
        Kind::MinManaPct => Spec {
            func: "bot_command_spell_min_mana_pct",
            alias: "spellminmanapct",
            note: "Controls at what mana percentage a bot will stop casting different spell types.",
            category: cat::SPELL_TYPE_MIN_MANA_PCT,
            hi: 100,
            range_msg: pct("mana"),
            cur: "{name} says, 'My [{ty}] minimum mana is currently [{v}%].'",
            single: "{name} says, 'My [{ty}] minimum mana was set to [{v}%].'",
            multi: "{n} of your bots set their [{ty}] minimum mana to [{tv}%].",
            ..base
        },
        Kind::MaxManaPct => Spec {
            func: "bot_command_spell_max_mana_pct",
            alias: "spellmaxmanapct",
            note: "Controls at what mana percentage a bot will stop casting different spell types.",
            category: cat::SPELL_TYPE_MAX_MANA_PCT,
            hi: 100,
            range_msg: pct("mana"),
            cur: "{name} says, 'My [{ty}] maximum mana is currently [{v}%].'",
            single: "{name} says, 'My [{ty}] maximum mana was set to [{v}%].'",
            multi: "{n} of your bots set their [{ty}] maximum mana to [{tv}%].",
            ..base
        },
        Kind::MinHpPct => Spec {
            func: "bot_command_spell_min_hp_pct",
            alias: "spellminhppct",
            note: "Controls at what health percentage a bot will stop casting different spell types.",
            category: cat::SPELL_TYPE_MIN_HP_PCT,
            hi: 100,
            // upstream: says mana
            range_msg: pct("mana"),
            cur: "{name} says, 'My [{ty}] minimum HP is currently [{v}%].'",
            single: "{name} says, 'My [{ty}] minimum HP was set to [{v}%].'",
            multi: "{n} of your bots set their [{ty}] minimum HP to [{tv}%].",
            ..base
        },
        Kind::MaxHpPct => Spec {
            func: "bot_command_spell_max_hp_pct",
            alias: "spellmaxhppct",
            note: "Controls at what health percentage a bot will start casting different spell types.",
            category: cat::SPELL_TYPE_MAX_HP_PCT,
            hi: 100,
            range_msg: pct("health"),
            cur: "{name} says, 'My [{ty}] maximum HP is currently [{v}%].'",
            single: "{name} says, 'My [{ty}] maximum HP was set to [{v}%].'",
            multi: "{n} of your bots set their [{ty}] maximum HP to [{tv}%].",
            ..base
        },
        Kind::TargetCount => Spec {
            func: "bot_command_spell_target_count",
            alias: "spelltargetcount",
            note: "Decides how many eligible targets are required for an AE or group spell to cast by spell type.",
            category: cat::SPELL_TYPE_AE_OR_GROUP_TARGET_COUNT,
            lo: 1,
            hi: 100,
            range_msg: "You must enter a value between 1-100.".into(),
            cur: "{name} says, 'My [{ty}] target count is currently [{v}].'",
            single: "{name} says, 'My [{ty}] target count was set to [{v}].'",
            multi: "{n} of your bots set their [{ty}] target count to [{tv}].",
            ..base
        },
        Kind::IdlePriority => Spec {
            func: "bot_command_spell_idle_priority",
            alias: "spellidlepriority",
            note: "Sets the order of spell casts when not in combat by spell type.",
            category: cat::SPELL_TYPE_IDLE_PRIORITY,
            hi: u32::from(t::END),
            range_msg: prio,
            cur: "{name} says, 'My [{ty}] idle cast priority is currently [{v}].'",
            single: "{name} says, 'My [{ty}] idle cast priority was set to [{v}].'",
            multi: "{n} of your bots set their [{ty}] idle cast priority to [{tv}].",
            priority: Some(crate::bot::spells::settings::priority::IDLE),
            ..base
        },
        Kind::EngagedPriority => Spec {
            func: "bot_command_spell_engaged_priority",
            alias: "spellengagedpriority",
            note: "Sets the order of spell casts when engaged in combat by spell type.",
            category: cat::SPELL_TYPE_ENGAGED_PRIORITY,
            hi: u32::from(t::END),
            range_msg: prio,
            cur: "{name} says, 'My [{ty}] engaged cast priority is currently [{v}].'",
            single: "{name} says, 'My [{ty}] engaged cast priority was set to [{v}].'",
            multi: "{n} of your bots set their [{ty}] engaged cast priority to [{tv}].",
            priority: Some(crate::bot::spells::settings::priority::ENGAGED),
            ..base
        },
        Kind::PursuePriority => Spec {
            func: "bot_command_spell_pursue_priority",
            alias: "spellpursuepriority",
            note: "Sets the order of spell casts when the mob is fleeing in combat by spell type.",
            category: cat::SPELL_TYPE_PURSUE_PRIORITY,
            hi: u32::from(t::END),
            range_msg: prio,
            cur: "{name} says, 'My [{ty}] pursue cast priority is currently [{v}].'",
            single: "{name} says, 'My [{ty}] pursue cast priority was set to [{v}].'",
            multi: "{n} of your bots set their [{ty}] pursue cast priority to [{tv}].",
            priority: Some(crate::bot::spells::settings::priority::PURSUE),
            ..base
        },
        Kind::AnnounceCast => Spec {
            func: "bot_command_spell_announce_cast",
            alias: "spellannouncecasts",
            note: "Allows you to enable or disable cast announcements for bots by spell type.",
            category: cat::SPELL_TYPE_ANNOUNCE_CAST,
            hi: 1,
            range_msg: "You must enter either 0 for [Disabled] or 1 for [Enabled].".into(),
            ..base
        },
    }
}

/// The help window of the command (the C++'s `BotCommandHelpParams`)
fn help_text(kind: Kind, arg0: &str) -> CommandHelp {
    #[allow(clippy::field_reassign_with_default)]
    let mut p = CommandHelp::default();
    match kind {
        Kind::Holds => {
            p.description =
                vec!["Toggles whether or not bots can cast certain spell types.".to_string()];
            p.notes = vec![
                "- All pet types are based off the pet owner's setting when a pet is the target"
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to hold DoTs:".to_string(),
                format!("{} {} 1 spawned", arg0, spell_type_short_name(t::DOT)),
                format!("{} {} 1 spawned", arg0, t::DOT),
            ];
            p.examples_two = vec![
                "To check the current DoT settings on all bots:".to_string(),
                format!("{} {} current spawned", arg0, spell_type_short_name(t::DOT)),
                format!("{} {} current spawned", arg0, t::DOT),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::Delays => {
            p.description = vec![
                "Controls how long a bot will wait between casts of different spell types."
                    .to_string(),
            ];
            p.notes = vec!["- Targeting yourself for this command will allow you to control your own settings for how bots cast on you".to_string(), "- All pet types are based off the pet's owner's setting".to_string(), "- Any remaining types use the owner's setting when a pet is the target".to_string(), "- All Heals, Cures, Buffs (DS and resists included) are based off the target's setting, not the caster".to_string(), "- e.g., BotA is healing BotB using BotB's settings".to_string()];
            p.example_format = vec![
                format!(
                    "{} [Type Shortname] [value] [actionable, default: target]",
                    arg0
                ),
                format!("{} [Type ID] [value] [actionable, default: target]", arg0),
            ];
            p.examples_one = vec![
                "To set all Necromancers to an 8s DoT delay:".to_string(),
                format!(
                    "{} {} 8000 byclass {}",
                    arg0,
                    spell_type_short_name(t::DOT),
                    11
                ),
                format!("{} {} 8000 byclass {}", arg0, t::DOT, 11),
            ];
            p.examples_two = vec![
                "To set all Warriors to receive Fast Heals every 2.5s:".to_string(),
                format!(
                    "{} {} 2500 byclass {}",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS),
                    1
                ),
                format!("{} {} 2500 byclass {}", arg0, t::FAST_HEALS, 1),
            ];
            p.examples_three = vec![
                "To check the current Nuke delay on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::NUKE)
                ),
                format!("{} {} current spawned", arg0, t::NUKE),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::MinThresholds => {
            p.description = vec![
                "Controls at what target HP % the bot will stop casting different spell types."
                    .to_string(),
            ];
            p.notes = vec!["- Targeting yourself for this command will allow you to control your own settings for how bots cast on you".to_string(), "- All pet types are based off the pet's owner's setting".to_string(), "- Any remaining types use the owner's setting when a pet is the target".to_string(), "- All Heals, Cures, Buffs (DS and resists included) are based off the target's setting, not the caster".to_string(), "- e.g., BotA is healing BotB using BotB's settings".to_string()];
            p.example_format = vec![
                format!(
                    "{} [Type Shortname] [value] [actionable, default: target]",
                    arg0
                ),
                format!("{} [Type ID] [value] [actionable, default: target]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to stop debuffing at 10%:".to_string(),
                format!("{} {} 10 spawned", arg0, spell_type_short_name(t::DEBUFF)),
                format!("{} {} 10 spawned", arg0, t::DEBUFF),
            ];
            p.examples_two = vec![
                "To set all Druids to stop casting DoTs at 15%:".to_string(),
                format!(
                    "{} {} 15 byclass {}",
                    arg0,
                    spell_type_short_name(t::DOT),
                    6
                ),
                format!("{} {} 15 byclass {}", arg0, t::DOT, 6),
            ];
            p.examples_three = vec![
                "To check the current Fast Heal min threshold on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS)
                ),
                format!("{} {} current spawned", arg0, t::FAST_HEALS),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::MaxThresholds => {
            p.description = vec![
                "Controls at what target HP % the bot will start casting different spell types."
                    .to_string(),
            ];
            p.notes = vec!["- Targeting yourself for this command will allow you to control your own settings for how bots cast on you".to_string(), "- All pet types are based off the pet's owner's setting".to_string(), "- Any remaining types use the owner's setting when a pet is the target".to_string(), "- All Heals, Cures, Buffs (DS and resists included) are based off the target's setting, not the caster".to_string(), "- e.g., BotA is healing BotB using BotB's settings".to_string()];
            p.example_format = vec![
                format!(
                    "{} [Type Shortname] [value] [actionable, default: target]",
                    arg0
                ),
                format!("{} [Type ID] [value] [actionable, default: target]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to start snaring at 99%:".to_string(),
                format!("{} {} 99 spawned", arg0, spell_type_short_name(t::SNARE)),
                format!("{} {} 99 spawned", arg0, t::SNARE),
            ];
            p.examples_two = vec![
                "To set bot Enchbot to start casting Debuffs at 99%:".to_string(),
                format!(
                    "{} {} 99 byname Enchbot",
                    arg0,
                    spell_type_short_name(t::DEBUFF)
                ),
                format!("{} {} 99 byname Enchbot", arg0, t::DEBUFF),
            ];
            p.examples_three = vec![
                "To check the current Nuke max threshold on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::NUKE)
                ),
                format!("{} {} current spawned", arg0, t::NUKE),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::ResistLimits => {
            p.description = vec!["Sets the limit of a target's resists to where a bot won't attempt to cast due to resist chances.".to_string()];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots' slow resist limit to 250:".to_string(),
                format!("{} {} 250 spawned", arg0, spell_type_short_name(t::SLOW)),
                format!("{} {} 250 spawned", arg0, t::SLOW),
            ];
            p.examples_two = vec![
                "To set Magicians to limit their resist to 175 for nukes:".to_string(),
                format!(
                    "{} {} 175 byclass {}",
                    arg0,
                    spell_type_short_name(t::NUKE),
                    13
                ),
                format!("{} {} 175 byclass {}", arg0, t::NUKE, 13),
            ];
            p.examples_three = vec![
                "To check the current debuff resist limit on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::DEBUFF)
                ),
                format!("{} {} current spawned", arg0, t::DEBUFF),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::AggroChecks => {
            p.description = vec!["Toggles whether or not bots will cast a spell type if they think it will get them aggro.".to_string()];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to check aggro on nukes:".to_string(),
                format!("{} {} 1 spawned", arg0, spell_type_short_name(t::NUKE)),
                format!("{} {} 1 spawned", arg0, t::NUKE),
            ];
            p.examples_two = vec![
                "To set Shadowknights to ignore aggro checks on snares:".to_string(),
                format!(
                    "{} {} 0 byclass {}",
                    arg0,
                    spell_type_short_name(t::SNARE),
                    5
                ),
                format!("{} {} 0 byclass {}", arg0, t::SNARE, 5),
            ];
            p.examples_three = vec![
                "To check the current DoT aggro check on all bots:".to_string(),
                format!("{} {} current spawned", arg0, spell_type_short_name(t::DOT)),
                format!("{} {} current spawned", arg0, t::DOT),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::MinManaPct => {
            p.description = vec![
                "Controls at what mana percentage a bot will stop casting different spell types."
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to stop snaring when their mana is below 10% HP:".to_string(),
                format!("{} {} 10 spawned", arg0, spell_type_short_name(t::SNARE)),
                format!("{} {} 10 spawned", arg0, t::SNARE),
            ];
            p.examples_two = vec![
                "To set BotA to stop casting fast heals at 30% mana:".to_string(),
                format!(
                    "{} {} 30 byname BotA",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS)
                ),
                format!("{} {} 30 byname BotA", arg0, t::FAST_HEALS),
            ];
            p.examples_three = vec![
                "To check the current Stun min mana percent on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::STUN)
                ),
                format!("{} {} current spawned", arg0, t::STUN),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::MaxManaPct => {
            p.description = vec![
                "Controls at what mana percentage a bot will stop casting different spell types."
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to allow snaring when their mana is at or below 100% HP:"
                    .to_string(),
                format!("{} {} 10 spawned", arg0, spell_type_short_name(t::SNARE)),
                format!("{} {} 10 spawned", arg0, t::SNARE),
            ];
            p.examples_two = vec![
                "To set BotA to allow casting of fast heals at 90% mana:".to_string(),
                format!(
                    "{} {} 90 byname BotA",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS)
                ),
                format!("{} {} 90 byname BotA", arg0, t::FAST_HEALS),
            ];
            p.examples_three = vec![
                "To check the current Stun max mana percent on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::STUN)
                ),
                format!("{} {} current spawned", arg0, t::STUN),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::MinHpPct => {
            p.description = vec![
                "Controls at what health percentage a bot will stop casting different spell types."
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to stop snaring when their health is below 10% HP:".to_string(),
                format!("{} {} 10 spawned", arg0, spell_type_short_name(t::SNARE)),
                format!("{} {} 10 spawned", arg0, t::SNARE),
            ];
            p.examples_two = vec![
                "To set BotA to stop casting fast heals at 30% HP:".to_string(),
                format!(
                    "{} {} 30 byname BotA",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS)
                ),
                format!("{} {} 30 byname BotA", arg0, t::FAST_HEALS),
            ];
            p.examples_three = vec![
                "To check the current Stun min HP percent on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::STUN)
                ),
                format!("{} {} current spawned", arg0, t::STUN),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::MaxHpPct => {
            p.description = vec!["Controls at what health percentage a bot will start casting different spell types.".to_string()];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to allow snaring when their health is at or below 100% HP:"
                    .to_string(),
                format!("{} {} 100 spawned", arg0, spell_type_short_name(t::SNARE)),
                format!("{} {} 10 spawned", arg0, t::SNARE),
            ];
            p.examples_two = vec![
                "To set BotA to allow casting of fast heals at 30% HP:".to_string(),
                format!(
                    "{} {} 30 byname BotA",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS)
                ),
                format!("{} {} 30 byname BotA", arg0, t::FAST_HEALS),
            ];
            p.examples_three = vec![
                "To check the current Stun max HP percent on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::STUN)
                ),
                format!("{} {} current spawned", arg0, t::STUN),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::IdlePriority => {
            p.description =
                vec!["Sets the order of spell casts when not in combat by spell type.".to_string()];
            p.notes = vec![
                "- Setting a spell type to 0 will prevent that type from being cast.".to_string(),
                "- If 2 or more are set to the same priority they will sort by spell type ID."
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To list your targeted bot's priorities:".to_string(),
                format!("{} list", arg0),
            ];
            p.examples_two = vec![
                "To set all Clerics to cast fast heals third:".to_string(),
                format!(
                    "{} {} 3 byclass {}",
                    arg0,
                    spell_type_short_name(t::FAST_HEALS),
                    2
                ),
                format!("{} {} 3 byclass {}", arg0, t::FAST_HEALS, 2),
            ];
            p.examples_three = vec![
                "To check the current idle priority of buffs on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::BUFF)
                ),
                format!("{} {} current spawned", arg0, t::BUFF),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::EngagedPriority => {
            p.description = vec![
                "Sets the order of spell casts when engaged in combat by spell type.".to_string(),
            ];
            p.notes = vec![
                "- Setting a spell type to 0 will prevent that type from being cast.".to_string(),
                "- If 2 or more are set to the same priority they will sort by spell type ID."
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To list your targeted bot's priorities:".to_string(),
                format!("{} list", arg0),
            ];
            p.examples_two = vec![
                "To set all Shaman to cast slows first:".to_string(),
                format!(
                    "{} {} 1 byclass {}",
                    arg0,
                    spell_type_short_name(t::SLOW),
                    10
                ),
                format!("{} {} 1 byclass {}", arg0, t::SLOW, 10),
            ];
            p.examples_three = vec![
                "To check the current engaged priority of dispels on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::DISPEL)
                ),
                format!("{} {} current spawned", arg0, t::DISPEL),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::PursuePriority => {
            p.description = vec![
                "Sets the order of spell casts when the mob is fleeing in combat by spell type."
                    .to_string(),
            ];
            p.notes = vec![
                "- Setting a spell type to 0 will prevent that type from being cast.".to_string(),
                "- If 2 or more are set to the same priority they will sort by spell type ID."
                    .to_string(),
            ];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To list your targeted bot's priorities:".to_string(),
                format!("{} list", arg0),
            ];
            p.examples_two = vec![
                "To set all Shaman to not cast cures:".to_string(),
                format!(
                    "{} {} 0 byclass {}",
                    arg0,
                    spell_type_short_name(t::CURE),
                    10
                ),
                format!("{} {} 0 byclass {}", arg0, t::CURE, 10),
            ];
            p.examples_three = vec![
                "To check the current pursue priority of buffs on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::BUFF)
                ),
                format!("{} {} current spawned", arg0, t::BUFF),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::TargetCount => {
            p.description = vec!["Decides how many eligible targets are required for an AE or group spell to cast by spell type.".to_string()];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to AEMez with 5 or more targets:".to_string(),
                format!("{} {} 5 spawned", arg0, spell_type_short_name(t::AE_MEZ)),
                format!("{} {} 5 spawned", arg0, t::AE_MEZ),
            ];
            p.examples_two = vec![
                "To set Wizards to require 5 targets for AENukes:".to_string(),
                format!(
                    "{} {} byclass {}",
                    arg0,
                    spell_type_short_name(t::AE_NUKES),
                    12
                ),
                format!("{} {} byclass {}", arg0, t::AE_NUKES, 12),
            ];
            p.examples_three = vec![
                "To check the current AESlow count on all bots:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::AE_SLOW)
                ),
                format!("{} {} current spawned", arg0, t::AE_SLOW),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
        Kind::AnnounceCast => {
            p.description = vec![
                "Allows you to enable or disable cast announcements for bots by spell type."
                    .to_string(),
            ];
            p.notes = vec![format!(
                "- You can use the 'all' argument to change all spell types at once. IE '{} all 0' or '{} all 0 spawned' to disable for the targeted bot or all bots.",
                arg0, arg0
            )];
            p.example_format = vec![
                format!("{} [Type Shortname] [value] [actionable]", arg0),
                format!("{} [Type ID] [value] [actionable]", arg0),
            ];
            p.examples_one = vec![
                "To set all bots to stop announcing dispels:".to_string(),
                format!("{} {} 0 spawned", arg0, spell_type_short_name(t::DISPEL)),
                format!("{} {} 0 spawned", arg0, t::DISPEL),
            ];
            p.examples_two = vec![
                "To set Wizards to not announce nukes:".to_string(),
                format!(
                    "{} {} 0 byclass {}",
                    arg0,
                    spell_type_short_name(t::NUKE),
                    12
                ),
                format!("{} {} 0 byclass {}", arg0, t::NUKE, 12),
            ];
            p.examples_three = vec![
                "To check the current announcement setting for debuffs:".to_string(),
                format!(
                    "{} {} current spawned",
                    arg0,
                    spell_type_short_name(t::DEBUFF)
                ),
                format!("{} {} current spawned", arg0, t::DEBUFF),
            ];
            p.actionables = vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".to_string()];
        }
    }
    p
}

fn fmt_is_plain(f: Fmt) -> bool {
    matches!(f, Fmt::Plain)
}

fn s_category(kind: Kind) -> u8 {
    spec(kind).category
}

fn replace(template: &str, pairs: &[(&str, String)]) -> String {
    let mut out = template.to_string();
    for (k, v) in pairs {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

impl Server {
    fn bot_type_setting(&self, bot: u16, spell_type: u16, category: u8) -> i64 {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.type_setting(spell_type))
            .and_then(|s| s.get(category))
            .map_or(0, i64::from)
    }

    /// One of the `bot_command_spell_*` commands of `kind`
    #[allow(clippy::field_reassign_with_default)]
    pub(super) async fn bot_command_spell_family(&mut self, id: u16, sep: &Sep, kind: Kind) {
        let s = spec(kind);
        if self.bot_alias_fail(id, s.func, &sep.a(0), s.alias) {
            self.bot_msg(id, chat::WHITE, &format!("note: {}", s.note));
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let text = self.command_help_window(&help_text(kind, &arg0));
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            self.send_spell_type_prompts(id, false, false).await;
            if s.client_aware {
                self.send_spell_type_prompts(id, false, true).await;
            }
            self.bot_class_race_hint(id).await;
            return;
        }
        let arg1 = sep.a(1);
        let arg2 = sep.a(2);
        let mut ab_arg = 2;
        let (mut current_check, mut list_check, mut all_types) = (false, false, false);
        let (mut spell_type, mut type_value) = (0u16, 0u32);
        let mut ab_mask = abm::TYPE1;
        let client_setting = s.client_aware && self.cmd_target(id) == Some(id);
        let announce = kind == Kind::AnnounceCast;

        // String/Int type checks
        if sep.is_number(1) {
            spell_type = to_int(&arg1) as u16;
            let ok = if client_setting {
                t::is_client(spell_type)
            } else {
                (t::START..=t::END).contains(&spell_type)
            };
            if !ok {
                if s.client_aware {
                    let what = if client_setting {
                        "You must choose a valid client spell type"
                    } else {
                        "You must choose a valid spell type"
                    };
                    let link = crate::data_bucket::saylink_text(
                        &self.db,
                        &format!("{arg0} help"),
                        true,
                        &format!("{arg0} help"),
                    )
                    .await;
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        &format!("{what}. Use {link} for information regarding this command."),
                    );
                    if client_setting {
                        self.send_spell_type_prompts(id, false, true).await;
                    }
                } else if s.link_invalid_type {
                    let link = crate::data_bucket::saylink_text(
                        &self.db,
                        &format!("{arg0} help"),
                        true,
                        &format!("{arg0} help"),
                    )
                    .await;
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        &format!("You must choose a valid spell type. Use {link} for information regarding this command."),
                    );
                } else {
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        &format!(
                            "You must choose a valid spell type. Spell types range from {} to {}",
                            t::START,
                            t::END
                        ),
                    );
                }
                return;
            }
        } else if announce && arg1 == "all" {
            all_types = true;
        } else if s.priority.is_some() && arg1 == "list" {
            ab_arg += 1;
            list_check = true;
            ab_mask = abm::TARGET;
            let own_bot = self.cmd_target(id).is_some_and(|tg| {
                self.entity
                    .npcs
                    .get(&tg)
                    .and_then(|n| n.bot.as_deref())
                    .is_some_and(|b| b.owner == Some(id))
            });
            if !own_bot {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "You must target your own bot to list priorities.",
                );
                return;
            }
        } else {
            let found = spell_type_id_by_short_name(&arg1);
            if found != u16::MAX {
                spell_type = found;
                if client_setting && !t::is_client(spell_type) {
                    self.bot_msg(id, chat::YELLOW, "Invalid spell type for clients.");
                    self.send_spell_type_prompts(id, false, true).await;
                    return;
                }
            } else {
                self.bot_incorrect_argument(id, &arg0).await;
                return;
            }
        }

        if sep.is_number(2) {
            type_value = to_int(&arg2) as u32;
            ab_arg += 1;
            let bad = if announce {
                type_value != 0 && type_value != 1
            } else {
                type_value < s.lo || type_value > s.hi
            };
            if bad {
                self.bot_msg(id, chat::YELLOW, &s.range_msg);
                return;
            }
        } else if arg2 == "current" {
            if announce && all_types {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "You must specify a single type to check the current state of.",
                );
                return;
            }
            ab_arg += 1;
            current_check = true;
        } else if !list_check {
            self.bot_incorrect_argument(id, &arg0).await;
            return;
        }

        let mut actionable = sep.a(ab_arg);
        if s.default_target && actionable.is_empty() {
            actionable = "target".into();
        }
        if client_setting {
            // the owner targets themself: the settings are the client's own (`Client::m_bot_spell_settings`)
            if let Some(c) = self.cl(id)
                && c.bot_spell_settings.is_empty()
            {
                c.bot_spell_settings = crate::bot::client_settings::default_settings(c.class_);
            }
            let (what, fmt) = match kind {
                Kind::Delays => ("spell delay", Fmt::Seconds),
                Kind::MinThresholds => ("minimum threshold", Fmt::Plain),
                _ => ("maximum threshold", Fmt::Plain),
            };
            let pct = if fmt_is_plain(fmt) { "%" } else { "" };
            let ty_name = spell_type_name(spell_type);
            let value_of = |s: &Self| {
                s.entity
                    .clients
                    .get(&id)
                    .and_then(|c| c.bot_spell_settings.get(usize::from(spell_type)))
                    .and_then(|x| x.get(s_category(kind)))
                    .map_or(0, i64::from)
            };
            if current_check {
                let v = fmt_value(fmt, value_of(self));
                let unit = if pct.is_empty() { " seconds" } else { "" };
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!("Your [{ty_name}] {what} is currently [{v}{pct}]{unit}."),
                );
            } else {
                if let Some(x) = self
                    .cl(id)
                    .and_then(|c| c.bot_spell_settings.get_mut(usize::from(spell_type)))
                {
                    x.set(s_category(kind), type_value as i32);
                }
                let v = fmt_value(fmt, value_of(self));
                let unit = if pct.is_empty() { " seconds" } else { "" };
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!("Your [{ty_name}] {what} was set to [{v}{pct}]{unit}."),
                );
            }
            return;
        }
        let class_race = actionable == "byclass" || actionable == "byrace";
        let next = sep.a(ab_arg + 1);
        let (ty, sbl) = self.bot_populate_sbl(
            id,
            &actionable,
            ab_mask,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if ty == AbType::None {
            return;
        }
        let (mut first_found, mut success) = (None, 0u32);
        for &bot in &sbl {
            if s.passive && self.bot_passive_check(bot) {
                continue;
            }
            let name = self.bot_name_of(bot);
            first_found.get_or_insert(bot);
            if current_check {
                let text = if announce {
                    format!(
                        "{name} says, 'I currently {} announce [{}] casts.'",
                        if self.bot_type_setting(bot, spell_type, s.category) != 0 {
                            "do"
                        } else {
                            "do not"
                        },
                        spell_type_name(spell_type)
                    )
                } else {
                    replace(
                        s.cur,
                        &[
                            ("name", name),
                            ("ty", spell_type_name(spell_type).to_string()),
                            (
                                "v",
                                fmt_value(
                                    s.fmt,
                                    self.bot_type_setting(bot, spell_type, s.category),
                                ),
                            ),
                        ],
                    )
                };
                self.bot_msg(id, chat::GREEN, &text);
            } else if list_check {
                let order = self.bot_spell_types_prioritized(bot, s.priority.unwrap_or(0));
                let mut p = CommandHelp::default();
                p.description = vec![
                    "Anything not listed is currently disabled (0)".into(),
                    "----------".into(),
                    "Spell Type - Priority".into(),
                ];
                p.notes = order
                    .iter()
                    .map(|c| {
                        format!(
                            "{}s - {}",
                            spell_type_name(c.spell_type),
                            if c.priority == 0 {
                                "disabled (0)".to_string()
                            } else {
                                c.priority.to_string()
                            }
                        )
                    })
                    .collect();
                let text = self.command_help_window(&p);
                self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
                return;
            } else {
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    if all_types {
                        for i in t::START..=t::END {
                            b.spell_ai
                                .set_type_setting(s.category, i, type_value as i32);
                        }
                    } else {
                        b.spell_ai
                            .set_type_setting(s.category, spell_type, type_value as i32);
                    }
                }
                success += 1;
            }
        }
        if current_check {
            return;
        }
        if announce {
            let now = if type_value != 0 { "now" } else { "no longer" };
            if let (1, Some(f)) = (success, first_found) {
                let name = self.bot_name_of(f);
                let which = if all_types {
                    "all"
                } else {
                    spell_type_name(spell_type)
                };
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!("{name} says, 'I will {now} announce [{which}] casts.'"),
                );
            } else {
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!(
                        "{success} of your bots will {now} announce [{}] casts.",
                        spell_type_name(spell_type)
                    ),
                );
            }
            return;
        }
        if let (1, Some(f)) = (success, first_found) {
            let text = replace(
                s.single,
                &[
                    ("name", self.bot_name_of(f)),
                    ("ty", spell_type_name(spell_type).to_string()),
                    (
                        "v",
                        fmt_value(s.fmt, self.bot_type_setting(f, spell_type, s.category)),
                    ),
                ],
            );
            self.bot_msg(id, chat::GREEN, &text);
        } else {
            let text = replace(
                s.multi,
                &[
                    ("n", success.to_string()),
                    ("ty", spell_type_name(spell_type).to_string()),
                    ("tv", fmt_value(s.multi_fmt, i64::from(type_value))),
                ],
            );
            self.bot_msg(id, chat::GREEN, &text);
        }
    }

    /// "Incorrect argument, use {link} for information regarding this command."
    async fn bot_incorrect_argument(&mut self, id: u16, arg0: &str) {
        let link = crate::data_bucket::saylink_text(
            &self.db,
            &format!("{arg0} help"),
            true,
            &format!("{arg0} help"),
        )
        .await;
        self.bot_msg(
            id,
            chat::YELLOW,
            &format!("Incorrect argument, use {link} for information regarding this command."),
        );
    }
}
