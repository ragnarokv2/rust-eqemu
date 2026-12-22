//! A bot's spell list: `ZoneDatabase::GetBotSpells` (botspellsai.cpp:2538), `Bot::AI_AddBotSpells`
//! (botspellsai.cpp:2187), `Bot::AddSpellToBotList` / `Bot::AddSpellToBotEnforceList`, `Bot::LoadBotSpellSettings`
//! (bot.cpp:8474) and `Bot::GetChanceToCastBySpellType` (botspellsai.cpp:2106).
//!
//! The functions here are pure on their inputs (the database rows, the bot's level, the rules), so the
//! caller owns the cache (`bot_spells_cache`, `bot_spells_loadtried`) and the bot's own fields.

use std::collections::HashMap;

use eq_db_repos::tables::bot_spell_settings::BotSpellSettings;
use eq_db_repos::tables::bot_spells_entries::BotSpellsEntries;
use eq_db_repos::tables::npc_spells::NpcSpells;

use super::types;
use crate::db::Db;
use crate::rules::Rules;

/// `DBbotspells_entries_Struct`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotSpellEntry {
    pub spellid: u16,
    pub r#type: u32,
    pub minlevel: u8,
    pub maxlevel: u8,
    pub manacost: i16,
    pub recast_delay: i32,
    pub priority: i16,
    pub min_hp: i16,
    pub max_hp: i16,
    pub resist_adjust: i32,
    pub bucket_name: String,
    pub bucket_value: String,
    pub bucket_comparison: u8,
}

/// `DBbotspells_Struct`: the `npc_spells` row of a bot spell list and its `bot_spells_entries`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotSpellList {
    pub parent_list: u32,
    pub attack_proc: i16,
    pub proc_chance: i8,
    pub range_proc: i16,
    pub rproc_chance: i16,
    pub defensive_proc: i16,
    pub dproc_chance: i16,
    pub fail_recast: u32,
    pub engaged_no_sp_recast_min: u32,
    pub engaged_no_sp_recast_max: u32,
    pub engaged_beneficial_self_chance: u8,
    pub engaged_beneficial_other_chance: u8,
    pub engaged_detrimental_chance: u8,
    pub pursue_no_sp_recast_min: u32,
    pub pursue_no_sp_recast_max: u32,
    pub pursue_detrimental_chance: u8,
    pub idle_no_sp_recast_min: u32,
    pub idle_no_sp_recast_max: u32,
    pub idle_beneficial_chance: u8,
    pub entries: Vec<BotSpellEntry>,
}

/// `BotSpells`: one spell of the list a bot casts from (`AIBot_spells`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotSpell {
    pub priority: i16,
    pub spellid: u16,
    pub r#type: u32,
    pub manacost: i16,
    pub recast_delay: i32,
    /// `time_cancast`: the time (ms) it may be cast again
    pub time_cancast: u64,
    pub resist_adjust: i32,
    pub minlevel: u8,
    pub maxlevel: u8,
    pub min_hp: i16,
    pub max_hp: i16,
    pub bucket_name: String,
    pub bucket_value: String,
    pub bucket_comparison: u8,
}

/// `BotSpellSetting` (`bot_spell_settings`): what `^spellsettings` changed for a spell of one bot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BotSpellSetting {
    pub priority: i16,
    pub min_hp: i16,
    pub max_hp: i16,
    pub is_enabled: bool,
}

/// `AISpellVar`: the AI casting variables of a spell list (or the rules' defaults).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiSpellVar {
    pub fail_recast: u32,
    pub engaged_no_sp_recast_min: u32,
    pub engaged_no_sp_recast_max: u32,
    pub engaged_beneficial_self_chance: u8,
    pub engaged_beneficial_other_chance: u8,
    pub engaged_detrimental_chance: u8,
    pub pursue_no_sp_recast_min: u32,
    pub pursue_no_sp_recast_max: u32,
    pub pursue_detrimental_chance: u8,
    pub idle_no_sp_recast_min: u32,
    pub idle_no_sp_recast_max: u32,
    pub idle_beneficial_chance: u8,
}

/// The procs of the list (`attack_proc_spell` ...), for the caller to put on the bot (`AddProcToWeapon`,
/// `AddRangedProc`, `AddDefensiveProc`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotProcs {
    pub attack_proc: i32,
    pub proc_chance: i32,
    pub range_proc: i32,
    pub rproc_chance: i32,
    pub defensive_proc: i32,
    pub dproc_chance: i32,
}

/// What `AI_AddBotSpells` leaves on the bot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BotSpellLists {
    /// `AIBot_spells`, sorted by priority, highest first
    pub spells: Vec<BotSpell>,
    /// `AIBot_spells_enforced`: the spells `^spells` shows with `^enforce` on
    pub enforced: Vec<BotSpell>,
    pub spell_var: AiSpellVar,
    pub procs: BotProcs,
    /// the spell of every entry of the bot's own list (`GetBotSpells(GetBotSpellID())`, not the parent's), whatever the
    /// entry's levels: what `Bot::HasBotSpellEntry` looks through
    pub entry_ids: Vec<u16>,
}

impl BotSpellLists {
    /// `AIautocastspell_timer->Disable()` when the list is empty, else `Trigger()`.
    pub fn has_spells(&self) -> bool {
        !self.spells.is_empty()
    }
}

/// `ZoneDatabase::GetBotSpells`: the list `bot_spell_id` of `npc_spells` with its `bot_spells_entries`; None when
/// the id is 0 or has no row (the caller remembers the tries, `bot_spells_loadtried`).
/// `resist_difficulty` is `spells[id].resist_difficulty` of a valid spell (None for an invalid one).
pub async fn load_bot_spell_list(
    db: &Db,
    bot_spell_id: u32,
    resist_difficulty: &(dyn Fn(u16) -> Option<i32> + Sync),
) -> Option<BotSpellList> {
    if bot_spell_id == 0 {
        return None;
    }
    let mut c = db.conn().await.ok()?;
    let n = db
        .repo::<NpcSpells>()
        .find_one(&mut c, bot_spell_id)
        .await
        .ok()?;
    if n.id == 0 {
        return None;
    }
    let rows = db
        .repo::<BotSpellsEntries>()
        .get_where(&mut c, &format!("npc_spells_id = {bot_spell_id}"))
        .await
        .unwrap_or_default();
    Some(bot_spell_list(&n, &rows, resist_difficulty))
}

/// The conversion of `GetBotSpells`: the entries' priority and resist adjust fixes.
pub fn bot_spell_list(
    n: &NpcSpells,
    rows: &[BotSpellsEntries],
    resist_difficulty: &dyn Fn(u16) -> Option<i32>,
) -> BotSpellList {
    let entries = rows
        .iter()
        .map(|e| {
            let mut priority = e.priority;
            // some spell types don't make much sense with priority 0, so fix that
            if !types::is_innate(e.r#type as u16) && priority == 0 {
                priority = 1;
            }
            let resist_adjust = if e.resist_adjust != 0 {
                e.resist_adjust
            } else {
                resist_difficulty(e.spell_id).unwrap_or(e.resist_adjust)
            };
            BotSpellEntry {
                spellid: e.spell_id,
                r#type: e.r#type,
                minlevel: e.minlevel,
                maxlevel: e.maxlevel,
                manacost: e.manacost,
                recast_delay: e.recast_delay,
                priority,
                min_hp: e.min_hp,
                max_hp: e.max_hp,
                resist_adjust,
                bucket_name: e.bucket_name.clone(),
                bucket_value: e.bucket_value.clone(),
                bucket_comparison: e.bucket_comparison,
            }
        })
        .collect();
    BotSpellList {
        parent_list: n.parent_list,
        attack_proc: n.attack_proc,
        proc_chance: n.proc_chance,
        range_proc: n.range_proc,
        rproc_chance: n.rproc_chance,
        defensive_proc: n.defensive_proc,
        dproc_chance: n.dproc_chance,
        fail_recast: n.fail_recast,
        engaged_no_sp_recast_min: n.engaged_no_sp_recast_min,
        engaged_no_sp_recast_max: n.engaged_no_sp_recast_max,
        engaged_beneficial_self_chance: n.engaged_b_self_chance,
        engaged_beneficial_other_chance: n.engaged_b_other_chance,
        engaged_detrimental_chance: n.engaged_d_chance,
        pursue_no_sp_recast_min: n.pursue_no_sp_recast_min,
        pursue_no_sp_recast_max: n.pursue_no_sp_recast_max,
        pursue_detrimental_chance: n.pursue_d_chance,
        idle_no_sp_recast_min: n.idle_no_sp_recast_min,
        idle_no_sp_recast_max: n.idle_no_sp_recast_max,
        idle_beneficial_chance: n.idle_b_chance,
        entries,
    }
}

/// `Bot::LoadBotSpellSettings` (bot.cpp:8474): the `bot_spell_settings` rows of a bot by spell id.
pub async fn load_bot_spell_settings(db: &Db, bot_id: u32) -> HashMap<u16, BotSpellSetting> {
    let Ok(mut c) = db.conn().await else {
        return HashMap::new();
    };
    let rows = db
        .repo::<BotSpellSettings>()
        .get_where(&mut c, &format!("bot_id = {bot_id}"))
        .await
        .unwrap_or_default();
    bot_spell_settings(&rows)
}

/// The conversion of `LoadBotSpellSettings`.
pub fn bot_spell_settings(rows: &[BotSpellSettings]) -> HashMap<u16, BotSpellSetting> {
    rows.iter()
        .map(|e| {
            (
                e.spell_id as u16,
                BotSpellSetting {
                    priority: e.priority,
                    min_hp: e.min_hp,
                    max_hp: e.max_hp,
                    is_enabled: e.is_enabled != 0,
                },
            )
        })
        .collect()
}

/// What `AI_AddBotSpells` reads of the bot and the world besides the lists.
pub struct BuildInput<'a> {
    /// `GetLevel()`
    pub level: u8,
    /// `Mob::maxlevel`, which `AddSpellToBotEnforceList` stores as the max level of an entry (botspellsai.cpp:2663:
    /// `t.maxlevel = maxlevel` names the member, not the parameter)
    pub mob_maxlevel: u8,
    /// `GetBotEnforceSpellSetting()` (`_enforceSpellSettings`)
    pub enforce: bool,
    /// `GetBotSpellSetting(spell_id)`
    pub settings: &'a HashMap<u16, BotSpellSetting>,
    /// `CheckDataBucket(name, value, comparison)`
    pub check_bucket: &'a dyn Fn(&str, &str, u8) -> bool,
    /// `IsValidSpell`
    pub is_valid_spell: &'a dyn Fn(u16) -> bool,
    pub rules: &'a Rules,
}

/// `Bot::AI_AddBotSpells` after the lists are read: `spell_list` is the bot's list, `parent` its parent list.
pub fn build_lists(
    input: &BuildInput,
    spell_list: &BotSpellList,
    parent: Option<&BotSpellList>,
) -> BotSpellLists {
    let mut spells = Vec::new();
    let mut enforced = Vec::new();
    let mut v = AiSpellVar {
        ..Default::default()
    };
    // the casting variables of the parent, then of the list when it defines any
    if let Some(p) = parent {
        v = AiSpellVar {
            fail_recast: p.fail_recast,
            engaged_no_sp_recast_min: p.engaged_no_sp_recast_min,
            engaged_no_sp_recast_max: p.engaged_no_sp_recast_max,
            engaged_beneficial_self_chance: p.engaged_beneficial_self_chance,
            engaged_beneficial_other_chance: p.engaged_beneficial_other_chance,
            engaged_detrimental_chance: p.engaged_detrimental_chance,
            pursue_no_sp_recast_min: p.pursue_no_sp_recast_min,
            pursue_no_sp_recast_max: p.pursue_no_sp_recast_max,
            pursue_detrimental_chance: p.pursue_detrimental_chance,
            idle_no_sp_recast_min: p.idle_no_sp_recast_min,
            idle_no_sp_recast_max: p.idle_no_sp_recast_max,
            idle_beneficial_chance: p.idle_beneficial_chance,
        };
        for e in &p.entries {
            if (e.minlevel..=e.maxlevel).contains(&input.level)
                && e.spellid != 0
                && !is_spell_in_bot_list(spell_list, e.spellid)
            {
                add_entry(input, e, &mut spells, &mut enforced);
            }
        }
    }
    let l = spell_list;
    // If any casting variables are defined in the current list, ignore those in the parent list.
    if l.fail_recast != 0
        || l.engaged_no_sp_recast_min != 0
        || l.engaged_no_sp_recast_max != 0
        || l.engaged_beneficial_self_chance != 0
        || l.engaged_beneficial_other_chance != 0
        || l.engaged_detrimental_chance != 0
        || l.pursue_no_sp_recast_min != 0
        || l.pursue_no_sp_recast_max != 0
        || l.pursue_detrimental_chance != 0
        || l.idle_no_sp_recast_min != 0
        || l.idle_no_sp_recast_max != 0
        || l.idle_beneficial_chance != 0
    {
        v = AiSpellVar {
            fail_recast: l.fail_recast,
            engaged_no_sp_recast_min: l.engaged_no_sp_recast_min,
            engaged_no_sp_recast_max: l.engaged_no_sp_recast_max,
            engaged_beneficial_self_chance: l.engaged_beneficial_self_chance,
            engaged_beneficial_other_chance: l.engaged_beneficial_other_chance,
            engaged_detrimental_chance: l.engaged_detrimental_chance,
            pursue_no_sp_recast_min: l.pursue_no_sp_recast_min,
            pursue_no_sp_recast_max: l.pursue_no_sp_recast_max,
            pursue_detrimental_chance: l.pursue_detrimental_chance,
            idle_no_sp_recast_min: l.idle_no_sp_recast_min,
            idle_no_sp_recast_max: l.idle_no_sp_recast_max,
            idle_beneficial_chance: l.idle_beneficial_chance,
        };
    }
    for e in &l.entries {
        if (e.minlevel..=e.maxlevel).contains(&input.level) && e.spellid != 0 {
            add_entry(input, e, &mut spells, &mut enforced);
        }
    }
    spells.sort_by_key(|s| std::cmp::Reverse(s.priority));
    // the procs are the list's own (the parent's are overwritten)
    let procs = BotProcs {
        attack_proc: i32::from(l.attack_proc),
        proc_chance: i32::from(l.proc_chance),
        range_proc: i32::from(l.range_proc),
        rproc_chance: i32::from(l.rproc_chance),
        defensive_proc: i32::from(l.defensive_proc),
        dproc_chance: i32::from(l.dproc_chance),
    };
    // the AI casting variables: the list's (or parent's) value, else the rule
    let r = |name: &str| input.rules.i(name);
    let pick = |v: u32, name: &str| if v != 0 { v } else { r(name) as u32 };
    let pick8 = |v: u8, name: &str| if v != 0 { v } else { r(name) as u8 };
    let spell_var = AiSpellVar {
        fail_recast: pick(v.fail_recast, "Spells:AI_SpellCastFinishedFailRecast"),
        engaged_no_sp_recast_min: pick(
            v.engaged_no_sp_recast_min,
            "Spells:AI_EngagedNoSpellMinRecast",
        ),
        engaged_no_sp_recast_max: pick(
            v.engaged_no_sp_recast_max,
            "Spells:AI_EngagedNoSpellMaxRecast",
        ),
        engaged_beneficial_self_chance: pick8(
            v.engaged_beneficial_self_chance,
            "Spells:AI_EngagedBeneficialSelfChance",
        ),
        engaged_beneficial_other_chance: pick8(
            v.engaged_beneficial_other_chance,
            "Spells:AI_EngagedBeneficialOtherChance",
        ),
        engaged_detrimental_chance: pick8(
            v.engaged_detrimental_chance,
            "Spells:AI_EngagedDetrimentalChance",
        ),
        pursue_no_sp_recast_min: pick(
            v.pursue_no_sp_recast_min,
            "Spells:AI_PursueNoSpellMinRecast",
        ),
        pursue_no_sp_recast_max: pick(
            v.pursue_no_sp_recast_max,
            "Spells:AI_PursueNoSpellMaxRecast",
        ),
        pursue_detrimental_chance: pick8(
            v.pursue_detrimental_chance,
            "Spells:AI_PursueDetrimentalChance",
        ),
        idle_no_sp_recast_min: pick(v.idle_no_sp_recast_min, "Spells:AI_IdleNoSpellMinRecast"),
        idle_no_sp_recast_max: pick(v.idle_no_sp_recast_max, "Spells:AI_IdleNoSpellMaxRecast"),
        idle_beneficial_chance: pick8(v.idle_beneficial_chance, "Spells:AI_IdleBeneficialChance"),
    };
    BotSpellLists {
        spells,
        enforced,
        spell_var,
        procs,
        entry_ids: spell_list.entries.iter().map(|e| e.spellid).collect(),
    }
}

/// `IsSpellInBotList` (botspellsai.cpp:2489): the list has an entry for the spell.
pub fn is_spell_in_bot_list(list: &BotSpellList, spell_id: u16) -> bool {
    list.entries.iter().any(|s| s.spellid == spell_id)
}

/// One entry of a list: the data bucket, the bot's own spell setting (which beats the entry), then the list
/// (or, with `^enforce`, the enforced list) it goes to.
fn add_entry(
    input: &BuildInput,
    e: &BotSpellEntry,
    spells: &mut Vec<BotSpell>,
    enforced: &mut Vec<BotSpell>,
) {
    if !e.bucket_name.is_empty()
        && !e.bucket_value.is_empty()
        && !(input.check_bucket)(&e.bucket_name, &e.bucket_value, e.bucket_comparison)
    {
        return;
    }
    if (input.is_valid_spell)(e.spellid)
        && let Some(bs) = input.settings.get(&e.spellid)
    {
        if !bs.is_enabled {
            return;
        }
        spells.push(entry_spell(
            e,
            bs.priority,
            bs.min_hp,
            bs.max_hp,
            e.maxlevel,
        ));
        return;
    }
    if !(input.is_valid_spell)(e.spellid) {
        // AddSpellToBotList / AddSpellToBotEnforceList: not a valid spell
        return;
    }
    if !input.enforce {
        spells.push(entry_spell(e, e.priority, e.min_hp, e.max_hp, e.maxlevel));
    } else {
        // AddSpellToBotEnforceList stores `maxlevel`, the mob's member, not the entry's
        enforced.push(entry_spell(
            e,
            e.priority,
            e.min_hp,
            e.max_hp,
            input.mob_maxlevel,
        ));
    }
}

fn entry_spell(
    e: &BotSpellEntry,
    priority: i16,
    min_hp: i16,
    max_hp: i16,
    maxlevel: u8,
) -> BotSpell {
    BotSpell {
        priority,
        spellid: e.spellid,
        r#type: e.r#type,
        manacost: e.manacost,
        recast_delay: e.recast_delay,
        time_cancast: 0,
        resist_adjust: e.resist_adjust,
        minlevel: e.minlevel,
        maxlevel,
        min_hp,
        max_hp,
        bucket_name: e.bucket_name.clone(),
        bucket_value: e.bucket_value.clone(),
        bucket_comparison: e.bucket_comparison,
    }
}

/// `Bot::GetChanceToCastBySpellType` (botspellsai.cpp:2106): the percent chance from the `Bots:PercentChanceToCast*` rules.
pub fn chance_to_cast_by_spell_type(rules: &Rules, spell_type: u16) -> u8 {
    use types::*;
    let name = match spell_type {
        AE_NUKES | AE_RAINS | AE_STUN | AE_SNARE | AE_SLOW | AE_DEBUFF | AE_FEAR | AE_DISPEL
        | AE_DOT | AE_LIFETAP | AE_ROOT | PBAE_NUKE | AE_HATE_LINE => "Bots:PercentChanceToCastAEs",
        GROUP_HEALS | GROUP_COMPLETE_HEALS | GROUP_HOT_HEALS => "Bots:PercentChanceToCastGroupHeal",
        NUKE => "Bots:PercentChanceToCastNuke",
        ROOT => "Bots:PercentChanceToCastRoot",
        BUFF | PET_BUFFS | RESIST_BUFFS | PET_RESIST_BUFFS | DAMAGE_SHIELDS
        | PET_DAMAGE_SHIELDS => "Bots:PercentChanceToCastBuff",
        ESCAPE => "Bots:PercentChanceToCastEscape",
        LIFETAP => "Bots:PercentChanceToCastLifetap",
        SNARE => "Bots:PercentChanceToCastSnare",
        DOT => "Bots:PercentChanceToCastDOT",
        DISPEL => "Bots:PercentChanceToCastDispel",
        IN_COMBAT_BUFF => "Bots:PercentChanceToCastInCombatBuff",
        HATE_LINE => "Bots:PercentChanceToCastHateLine",
        MEZ => "Bots:PercentChanceToCastMez",
        SLOW => "Bots:PercentChanceToCastSlow",
        DEBUFF => "Bots:PercentChanceToCastDebuff",
        CURE | PET_CURES => "Bots:PercentChanceToCastCure",
        GROUP_CURES => "Bots:PercentChanceToCastGroupCure",
        HATE_REDUX => "Bots:PercentChanceToCastHateRedux",
        FEAR => "Bots:PercentChanceToCastFear",
        REGULAR_HEAL | COMPLETE_HEAL | FAST_HEALS | VERY_FAST_HEALS | HOT_HEALS
        | PET_REGULAR_HEALS | PET_COMPLETE_HEALS | PET_FAST_HEALS | PET_VERY_FAST_HEALS
        | PET_HOT_HEALS => "Bots:PercentChanceToCastHeal",
        AE_MEZ => "Bots:PercentChanceToCastAEMez",
        _ => "Bots:PercentChanceToCastOtherType",
    };
    rules.i(name) as u8
}

/// `BotSpells_wIndex`: a spell of the list with its index in it, for `AIBot_spells_by_type`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotSpellWIndex {
    pub index: u32,
    pub spell: BotSpell,
}

/// `AIBot_spells_by_type`
pub type SpellsByType = HashMap<u16, Vec<BotSpellWIndex>>;

/// `Bot::AssignBotSpellsToTypes` (bot.cpp:12771): the spells of the list by their `type`, each with its index.
pub fn assign_spells_to_types(spells: &[BotSpell]) -> SpellsByType {
    let mut by_type = SpellsByType::new();
    for (i, s) in spells.iter().enumerate() {
        if s.spellid == 0 {
            continue;
        }
        by_type
            .entry(s.r#type as u16)
            .or_default()
            .push(BotSpellWIndex {
                index: i as u32,
                spell: s.clone(),
            });
    }
    by_type
}

/// `Bot::BotGetSpellsByType` (bot.cpp:12755): the spells of the type, else those of its parent type, else none.
pub fn spells_by_type(by_type: &SpellsByType, spell_type: u16) -> &[BotSpellWIndex] {
    match by_type.get(&spell_type) {
        Some(v) if !v.is_empty() => v,
        _ => by_type
            .get(&types::parent_type(spell_type))
            .map_or(&[], Vec::as_slice),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// botspellsai.cpp:2106-2170 `GetChanceToCastBySpellType`: each spell type has its own
    /// `Bots:PercentChanceToCast*` rule.
    #[test]
    fn each_spell_type_takes_its_own_chance_rule() {
        use types::*;
        for (ty, rule) in [
            (AE_NUKES, "AEs"),
            (GROUP_HEALS, "GroupHeal"),
            (NUKE, "Nuke"),
            (ROOT, "Root"),
            (BUFF, "Buff"),
            (ESCAPE, "Escape"),
            (LIFETAP, "Lifetap"),
            (SNARE, "Snare"),
            (DOT, "DOT"),
            (DISPEL, "Dispel"),
            (IN_COMBAT_BUFF, "InCombatBuff"),
            (HATE_LINE, "HateLine"),
            (MEZ, "Mez"),
            (SLOW, "Slow"),
            (DEBUFF, "Debuff"),
            (CURE, "Cure"),
            (GROUP_CURES, "GroupCure"),
            (HATE_REDUX, "HateRedux"),
            (FEAR, "Fear"),
            (REGULAR_HEAL, "Heal"),
            (AE_MEZ, "AEMez"),
        ] {
            let mut rules = Rules::default();
            assert!(rules.set(&format!("Bots:PercentChanceToCast{rule}"), "7"));
            assert_eq!(chance_to_cast_by_spell_type(&rules, ty), 7, "{rule}");
        }
    }

    fn entry(spellid: u16, r#type: u32, priority: i16, min: u8, max: u8) -> BotSpellsEntries {
        BotSpellsEntries {
            spell_id: spellid,
            r#type,
            priority,
            minlevel: min,
            maxlevel: max,
            ..Default::default()
        }
    }

    fn lists(
        level: u8,
        enforce: bool,
        settings: &HashMap<u16, BotSpellSetting>,
        list: &BotSpellList,
        parent: Option<&BotSpellList>,
    ) -> BotSpellLists {
        let rules = Rules::default();
        let valid = |id: u16| id != 0 && id < 60_000;
        let bucket = |_: &str, v: &str, _: u8| v == "yes";
        let input = BuildInput {
            level,
            mob_maxlevel: 77,
            enforce,
            settings,
            check_bucket: &bucket,
            is_valid_spell: &valid,
            rules: &rules,
        };
        build_lists(&input, list, parent)
    }

    /// botspellsai.cpp:2562-2582: a list entry of a type that is not innate gets priority 1 for 0, and a resist
    /// adjust of 0 becomes the spell's resist_difficulty.
    #[test]
    fn entries_get_the_priority_and_resist_adjust_fixes() {
        let n = NpcSpells {
            id: 3001,
            ..Default::default()
        };
        let mut heal = entry(100, u32::from(types::REGULAR_HEAL), 0, 1, 255);
        let mut nuke = entry(101, u32::from(types::NUKE), 0, 1, 255);
        nuke.resist_adjust = 0;
        heal.resist_adjust = 7;
        let l = bot_spell_list(&n, &[heal, nuke], &|id| (id == 101).then_some(-30));
        assert_eq!(l.entries[0].priority, 1, "a heal is not innate");
        assert_eq!(l.entries[0].resist_adjust, 7);
        assert_eq!(l.entries[1].priority, 0, "a nuke is innate");
        assert_eq!(l.entries[1].resist_adjust, -30);
    }

    /// botspellsai.cpp:2240-2300, 2342-2445: the parent's entries come first unless the list has the spell, only for
    /// the bot's level; the list sorts by priority, highest first; a spell setting of the bot beats the entry and a
    /// disabled one is left out; a data bucket that does not match leaves the entry out.
    #[test]
    fn the_list_merges_the_parent_filters_and_sorts() {
        let own = bot_spell_list(
            &NpcSpells::default(),
            &[
                entry(10, u32::from(types::NUKE), 5, 1, 255),
                entry(11, u32::from(types::BUFF), 2, 20, 255),
                entry(12, u32::from(types::BUFF), 3, 1, 255),
            ],
            &|_| None,
        );
        let mut bucketed = entry(23, u32::from(types::BUFF), 9, 1, 255);
        bucketed.bucket_name = "b".into();
        bucketed.bucket_value = "no".into();
        let parent = bot_spell_list(
            &NpcSpells::default(),
            &[
                entry(10, u32::from(types::NUKE), 99, 1, 255),
                entry(20, u32::from(types::REGULAR_HEAL), 8, 1, 255),
                entry(21, u32::from(types::REGULAR_HEAL), 7, 30, 255),
                entry(22, u32::from(types::SLOW), 6, 1, 255),
                bucketed,
            ],
            &|_| None,
        );
        let settings = HashMap::from([
            (
                12,
                BotSpellSetting {
                    priority: 50,
                    min_hp: 3,
                    max_hp: 90,
                    is_enabled: true,
                },
            ),
            (
                22,
                BotSpellSetting {
                    priority: 6,
                    min_hp: 0,
                    max_hp: 0,
                    is_enabled: false,
                },
            ),
        ]);
        let got = lists(10, false, &settings, &own, Some(&parent));
        let ids: Vec<(u16, i16)> = got.spells.iter().map(|s| (s.spellid, s.priority)).collect();
        // 12 (setting priority 50), 20 (parent heal 8), 10 (the bot's nuke 5); 11 is for level 20, 21 for level 30, 22
        // is disabled, 23's bucket does not match and the parent's 10 is shadowed by the bot's own
        assert_eq!(ids, vec![(12, 50), (20, 8), (10, 5)]);
        assert_eq!(got.spells[0].min_hp, 3);
        assert!(got.has_spells() && got.enforced.is_empty());
        // Bot::HasBotSpellEntry reads the bot's own list, whatever the levels (11 is for level 20), not the parent's
        let mut ids = got.entry_ids.clone();
        ids.sort_unstable();
        assert_eq!(ids, vec![10, 11, 12]);
    }

    /// botspellsai.cpp:2335-2340, 2368, 2663: with ^enforce on the entries go to the enforced list, which keeps the
    /// mob's `maxlevel` member (a quirk of AddSpellToBotEnforceList), and the working list stays empty.
    #[test]
    fn enforce_sends_the_entries_to_the_enforced_list() {
        let own = bot_spell_list(
            &NpcSpells::default(),
            &[entry(10, u32::from(types::NUKE), 5, 1, 255)],
            &|_| None,
        );
        let got = lists(10, true, &HashMap::new(), &own, None);
        assert!(got.spells.is_empty());
        assert_eq!(got.enforced.len(), 1);
        assert_eq!(
            (got.enforced[0].minlevel, got.enforced[0].maxlevel),
            (1, 77)
        );
        assert!(!got.has_spells());
    }

    /// botspellsai.cpp:2495-2507: the AI casting variables are the list's, else the parent's, else the rules'.
    #[test]
    fn the_ai_variables_fall_back_to_the_parent_then_the_rules() {
        let rules = Rules::default();
        let mut own = BotSpellList::default();
        let mut parent = BotSpellList::default();
        let got = lists(10, false, &HashMap::new(), &own, Some(&parent));
        assert_eq!(
            got.spell_var.fail_recast,
            rules.i("Spells:AI_SpellCastFinishedFailRecast") as u32
        );
        assert_eq!(
            got.spell_var.idle_beneficial_chance,
            rules.i("Spells:AI_IdleBeneficialChance") as u8
        );
        parent.fail_recast = 1234;
        parent.idle_beneficial_chance = 40;
        let got = lists(10, false, &HashMap::new(), &own, Some(&parent));
        assert_eq!(got.spell_var.fail_recast, 1234);
        // a variable defined in the list ignores all of the parent's
        own.engaged_detrimental_chance = 7;
        let got = lists(10, false, &HashMap::new(), &own, Some(&parent));
        assert_eq!(got.spell_var.engaged_detrimental_chance, 7);
        assert_eq!(
            got.spell_var.fail_recast,
            rules.i("Spells:AI_SpellCastFinishedFailRecast") as u32
        );
        assert_eq!(
            got.spell_var.idle_beneficial_chance,
            rules.i("Spells:AI_IdleBeneficialChance") as u8
        );
    }

    /// bot.cpp:8474-8490: the settings by spell id.
    #[test]
    fn spell_settings_are_keyed_by_spell() {
        let rows = [BotSpellSettings {
            spell_id: 55,
            priority: 4,
            min_hp: 1,
            max_hp: 99,
            is_enabled: 0,
            ..Default::default()
        }];
        let m = bot_spell_settings(&rows);
        assert_eq!(
            m[&55],
            BotSpellSetting {
                priority: 4,
                min_hp: 1,
                max_hp: 99,
                is_enabled: false
            }
        );
    }

    /// botspellsai.cpp:2106-2185: each type reads its own `Bots:PercentChanceToCast*` rule.
    #[test]
    fn the_cast_chance_reads_the_rule_of_the_type() {
        let mut rules = Rules::default();
        rules.set("Bots:PercentChanceToCastNuke", "12");
        rules.set("Bots:PercentChanceToCastHeal", "34");
        rules.set("Bots:PercentChanceToCastOtherType", "56");
        assert_eq!(chance_to_cast_by_spell_type(&rules, types::NUKE), 12);
        assert_eq!(
            chance_to_cast_by_spell_type(&rules, types::PET_HOT_HEALS),
            34
        );
        assert_eq!(chance_to_cast_by_spell_type(&rules, types::PET), 56);
        assert_eq!(
            chance_to_cast_by_spell_type(&rules, types::AE_MEZ),
            Rules::default().i("Bots:PercentChanceToCastAEMez") as u8
        );
    }

    /// bot.cpp:12771, 12755: the list is indexed by `type`; a type with no spells reads its parent type's.
    #[test]
    fn spells_are_indexed_by_type_with_a_parent_fallback() {
        let own = bot_spell_list(
            &NpcSpells::default(),
            &[
                entry(10, u32::from(types::NUKE), 5, 1, 255),
                entry(11, u32::from(types::REGULAR_HEAL), 4, 1, 255),
                entry(12, u32::from(types::REGULAR_HEAL), 3, 1, 255),
            ],
            &|_| None,
        );
        let got = lists(10, false, &HashMap::new(), &own, None);
        let by = assign_spells_to_types(&got.spells);
        let heals = spells_by_type(&by, types::REGULAR_HEAL);
        assert_eq!(
            heals
                .iter()
                .map(|s| (s.index, s.spell.spellid))
                .collect::<Vec<_>>(),
            vec![(1, 11), (2, 12)]
        );
        // no FastHeals entries: the RegularHeal list answers
        assert_eq!(spells_by_type(&by, types::FAST_HEALS).len(), 2);
        // a PBAE nuke reads the nukes
        assert_eq!(spells_by_type(&by, types::PBAE_NUKE)[0].spell.spellid, 10);
        assert!(spells_by_type(&by, types::PET).is_empty());
    }
}
