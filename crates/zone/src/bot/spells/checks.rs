//! `BotDatabase::CheckBotSpells` (bot_database.cpp:2573), run once at boot when `Bots:RunSpellTypeChecksOnBoot`
//! is on: it only writes the `BotSpellTypeChecks` log (a loose guideline for the content author, with the
//! SQL that would fix a row at the Detail level); nothing is changed.

use eq_db_repos::tables::bot_spells_entries::BotSpellsEntries;

use super::{names::spell_type_name, spdat::is_valid_spell_type_by_spell_id, types as t};
use crate::Server;

/// `BOT_CLASS_BASE_ID_PREFIX`
const BOT_CLASS_BASE_ID_PREFIX: i32 = 3000;
/// `ST_Pet`, `ST_SummonedPet`
const ST_PET: i32 = 14;
const ST_SUMMONED_PET: i32 = 38;

/// `GetCorrectBotSpellType` (spdat_bot.cpp:435): the type itself when the spell can be cast as it, else the
/// highest valid type other than `InCombatBuff` that it can; `u16::MAX` for none or an invalid spell.
pub(crate) fn correct_bot_spell_type(
    spell_type: u16,
    s: Option<&crate::spell_data::SpellData>,
    c: &crate::quest_spell_preds::Ctx,
) -> u16 {
    let Some(s) = s else {
        return u16::MAX;
    };
    if is_valid_spell_type_by_spell_id(spell_type, s, c) {
        return spell_type;
    }
    // the min of START, COMMANDED_START, DISCIPLINE_START and the max of the three ENDs
    (t::START..=t::DISCIPLINE_END)
        .rev()
        .find(|&i| {
            t::is_valid_bot_spell_type(i)
                && i != t::IN_COMBAT_BUFF
                && is_valid_spell_type_by_spell_id(i, s, c)
        })
        .unwrap_or(u16::MAX)
}

impl Server {
    /// `BotDatabase::CheckBotSpells`
    pub async fn bot_check_spells(&self) {
        let rows = match self.db.conn().await {
            Ok(mut c) => self
                .db
                .repo::<BotSpellsEntries>()
                .all(&mut c)
                .await
                .unwrap_or_default(),
            Err(_) => vec![],
        };
        let parent_rule = self.rules.b("Bots:UseParentSpellTypeForChecks");
        self.with_spell_ctx(|c| {
            for s in &rows {
                let Some(sp) = self.spells.get(s.spell_id).cloned() else {
                    crate::log!(BotSpellTypeChecks, "{} is an invalid spell", s.spell_id);
                    continue;
                };
                let (name, id) = (sp.name.as_str(), sp.id);
                let idx = s.npc_spells_id - (BOT_CLASS_BASE_ID_PREFIX + 1);
                // shortcut: a list that is no class (an index outside the 16 classes) reads as "not usable"
                // where the C++ reads past the array
                let level = usize::try_from(idx)
                    .ok()
                    .and_then(|i| sp.formula.classes.get(i).copied())
                    .unwrap_or(255);
                let class = crate::names::class_name((idx + 1) as u8);
                let (minl, maxl) = (s.minlevel, s.maxlevel);
                if level == 255 {
                    crate::log!(
                        BotSpellTypeChecks,
                        "{name} [#{id}] is not usable by a {class} [#{}].",
                        s.npc_spells_id
                    );
                } else {
                    if level > minl {
                        crate::log!(
                            BotSpellTypeChecks,
                            "{name} [#{id}] is not usable until level {level} for a {class} [#{}] and the min level is currently set to {minl}.",
                            s.npc_spells_id
                        );
                        eq_log::log!(
                            Detail,
                            BotSpellTypeChecks,
                            "UPDATE bot_spells_entries SET `minlevel` = {level} WHERE `spellid` = {id} AND `npc_spells_id` = {}; -- {name} [#{id}] from minlevel {minl} to {level} for {class} [#{}]",
                            s.npc_spells_id,
                            s.npc_spells_id
                        );
                    }
                    if level < minl {
                        crate::log!(
                            BotSpellTypeChecks,
                            "{name} [#{id}] could be used starting at level {level} for a {class} [#{}] instead of the current min level of {minl}.",
                            s.npc_spells_id
                        );
                        eq_log::log!(
                            Detail,
                            BotSpellTypeChecks,
                            "UPDATE bot_spells_entries SET `minlevel` = {level} WHERE `spellid` = {id} AND `npc_spells_id` = {}; -- {name} [#{id}] from minlevel {minl} to {level} for {class} [#{}]",
                            s.npc_spells_id,
                            s.npc_spells_id
                        );
                    }
                    if level > maxl {
                        crate::log!(
                            BotSpellTypeChecks,
                            "{name} [#{id}] is not usable until level {level} for a {class} [#{}] and the max level is currently set to {maxl}.",
                            s.npc_spells_id
                        );
                    }
                }
                let stype = s.r#type as u16;
                let mut correct = correct_bot_spell_type(stype, Some(&sp), c);
                if parent_rule {
                    let parent = t::parent_type(correct);
                    if stype == parent || stype == correct {
                        continue;
                    }
                    if correct != parent {
                        correct = parent;
                    }
                } else if t::is_pet(stype) {
                    correct = t::pet_type(correct);
                }
                let tt = sp.formula.target_type;
                if t::is_pet(correct) && tt != ST_PET && tt != ST_SUMMONED_PET {
                    correct = t::parent_type(correct);
                }
                if correct == stype {
                    continue;
                }
                if correct == u16::MAX {
                    crate::log!(
                        BotSpellTypeChecks,
                        "{name} [#{id}] is incorrect. It is currently set as {} [#{stype}] but the correct type is unknown.",
                        spell_type_name(stype)
                    );
                } else {
                    crate::log!(
                        BotSpellTypeChecks,
                        "{name} [#{id}] is incorrect. It is currently set as {} [#{stype}] and should be {} [#{correct}]",
                        spell_type_name(stype),
                        spell_type_name(correct)
                    );
                    eq_log::log!(
                        Detail,
                        BotSpellTypeChecks,
                        "UPDATE bot_spells_entries SET `type` = {correct} WHERE `spell_id` = {id}; -- {name} [#{id}] from {} [#{stype}] to {} [#{correct}]",
                        spell_type_name(stype),
                        spell_type_name(correct)
                    );
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// spdat_bot.cpp:435: a valid spell keeps a type it can be cast as, one that fits no type gives 65535,
    /// an unknown spell gives 65535, and a type it does not fit is replaced by the highest one it does.
    #[test]
    fn the_correct_type_is_kept_or_found_from_the_top() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut nuke = crate::spell_effects::tests::spell(701, 0, -100, 0, true);
        nuke.formula.target_type = 5;
        s.spells.insert_for_test(nuke);
        let sp = s.spells.get(701).cloned();
        s.with_spell_ctx(|c| {
            assert_eq!(correct_bot_spell_type(t::NUKE, sp.as_deref(), c), t::NUKE);
            assert_eq!(correct_bot_spell_type(t::NUKE, None, c), u16::MAX);
            let found = correct_bot_spell_type(t::REGULAR_HEAL, sp.as_deref(), c);
            assert_ne!(found, t::REGULAR_HEAL);
            assert_ne!(found, t::IN_COMBAT_BUFF);
        });
    }
}
