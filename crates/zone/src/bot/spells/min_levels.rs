//! `BotDatabase::MapCommandedSpellTypeMinLevels` (bot_database.cpp:2709): for every spell type and class, the
//! lowest level at which a bot spell list of that class has a (not self-only) spell the type can be cast with.
//! `^cast` and the other commanded casts tell the owner which bots can cast a type from it.

use std::collections::BTreeMap;

use eq_db_repos::tables::bot_spells_entries::BotSpellsEntries;

use super::types as t;
use crate::Server;

/// `BOT_CLASS_BASE_ID_PREFIX`
const BOT_CLASS_BASE_ID_PREFIX: i32 = 3000;
const WARRIOR: i32 = 1;
const BERSERKER: i32 = 16;
/// `ST_Self`
const ST_SELF: i32 = 6;

/// `BotSpellTypesByClass`
#[derive(Clone, Debug, PartialEq)]
pub struct MinLevel {
    pub min_level: u8,
    pub description: String,
}

impl Default for MinLevel {
    fn default() -> Self {
        Self {
            min_level: u8::MAX,
            description: String::new(),
        }
    }
}

/// spell type, class id -> the lowest level
pub type MinLevels = BTreeMap<u16, BTreeMap<u8, MinLevel>>;

impl Server {
    /// `GetCommandedSpellTypesMinLevels`
    pub fn bot_commanded_spell_type_min_levels(&self) -> &MinLevels {
        &self.bot_min_levels
    }

    /// `MapCommandedSpellTypeMinLevels`
    pub async fn bot_map_commanded_spell_type_min_levels(&mut self) {
        let rows = match self.db.conn().await {
            Ok(mut c) => self
                .db
                .repo::<BotSpellsEntries>()
                .get_where(&mut c, "1 = 1")
                .await
                .unwrap_or_default(),
            Err(_) => vec![],
        };
        let map =
            self.with_spell_ctx(|c| map_min_levels(&rows, &|id| self.spells.get(id).cloned(), c));
        self.bot_min_levels = map;
    }
}

fn map_min_levels(
    rows: &[BotSpellsEntries],
    spell: &dyn Fn(u16) -> Option<std::sync::Arc<crate::spell_data::SpellData>>,
    c: &crate::quest_spell_preds::Ctx,
) -> MinLevels {
    let (start, end) = (t::START, t::DISCIPLINE_END);
    let mut map = MinLevels::new();
    for i in start..=end {
        if !t::is_valid_bot_spell_type(i) {
            continue;
        }
        let e = map.entry(i).or_default();
        for x in WARRIOR..=BERSERKER {
            e.insert(x as u8, MinLevel::default());
        }
    }
    for s in rows {
        let Some(sp) = spell(s.spell_id) else {
            continue;
        };
        if sp.formula.target_type == ST_SELF {
            continue;
        }
        let class = s.npc_spells_id - BOT_CLASS_BASE_ID_PREFIX;
        if !(WARRIOR..=BERSERKER).contains(&class) || !t::is_valid_bot_spell_type(s.r#type as u16) {
            continue;
        }
        for i in start..=end {
            // a type the first loop did not make has the struct's defaults
            let cur = map.entry(i).or_default().entry(class as u8).or_default();
            if s.minlevel > cur.min_level {
                continue;
            }
            if i > t::PARENT_TYPE_END
                && i != s.r#type as u16
                && t::parent_type(i) != s.r#type as u16
            {
                continue;
            }
            if !super::spdat::is_valid_spell_type_by_spell_id(i, &sp, c) {
                continue;
            }
            if s.minlevel < cur.min_level {
                cur.min_level = s.minlevel;
                cur.description = format!(
                    "{} [#{}] - Level {}",
                    crate::names::class_name(class as u8),
                    class,
                    s.minlevel
                );
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(spell_id: u16, class: i32, ty: u16, minlevel: u8) -> BotSpellsEntries {
        BotSpellsEntries {
            npc_spells_id: BOT_CLASS_BASE_ID_PREFIX + class,
            spell_id,
            r#type: u32::from(ty),
            minlevel,
            ..Default::default()
        }
    }

    /// bot_database.cpp:2709: the lowest level per class and type, self-only spells and other lists left out,
    /// the description of the class that has it; a type nobody casts stays at 255.
    #[test]
    fn the_lowest_level_of_a_nuke_per_class() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut nuke = crate::spell_effects::tests::spell(701, 0, -100, 0, true);
        nuke.formula.target_type = 5;
        s.spells.insert_for_test(nuke.clone());
        nuke.id = 702;
        s.spells.insert_for_test(nuke.clone());
        nuke.id = 703;
        nuke.formula.target_type = ST_SELF;
        s.spells.insert_for_test(nuke);
        let rows = vec![
            entry(701, 12, t::NUKE, 20),
            entry(702, 12, t::NUKE, 5),
            entry(703, 11, t::NUKE, 1),
            entry(702, 99, t::NUKE, 1),
        ];
        let map = s.with_spell_ctx(|c| map_min_levels(&rows, &|id| s.spells.get(id).cloned(), c));
        let nukes = &map[&t::NUKE];
        assert_eq!(nukes[&12].min_level, 5);
        assert_eq!(nukes[&12].description, "Wizard [#12] - Level 5");
        assert_eq!(nukes[&11].min_level, 255, "a self-only spell is skipped");
        assert_eq!(nukes[&1], MinLevel::default());
    }
}
