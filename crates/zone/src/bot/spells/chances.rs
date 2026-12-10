//! `BotDatabase::LoadBotSpellCastingChances` (bot_database.cpp:173): the `bot_spell_casting_chances` table into
//! `Bot::spell_casting_chances[spell type][class][stance][condition]` (bot.cpp:9522).

use eq_db_repos::tables::bot_spell_casting_chances::BotSpellCastingChances;

use crate::db::Db;

/// `Bot::SPELL_TYPE_COUNT`: the original bot spell types, `Nuke` to `PreCombatBuffSong`
pub const SPELL_TYPE_COUNT: usize = 22;
/// `Class::PLAYER_CLASS_COUNT`
pub const PLAYER_CLASS_COUNT: usize = 16;
/// `Stance::AEBurn`: the stance indexes the table holds (0..9)
pub const STANCE_COUNT: usize = 9;
/// `cntHSND`: the conditions (`BotCastingChanceConditional`, nHSND to pHSND)
pub const CNT_HSND: usize = 16;

/// `Bot::spell_casting_chances`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellCastingChances(Vec<u8>);

impl Default for SpellCastingChances {
    fn default() -> Self {
        Self(vec![
            0;
            SPELL_TYPE_COUNT
                * PLAYER_CLASS_COUNT
                * STANCE_COUNT
                * CNT_HSND
        ])
    }
}

impl SpellCastingChances {
    fn at(spell_type: usize, class_index: usize, stance: usize, condition: usize) -> usize {
        ((spell_type * PLAYER_CLASS_COUNT + class_index) * STANCE_COUNT + stance) * CNT_HSND
            + condition
    }

    /// `spell_casting_chances[spell_type][class_id - 1][stance][condition]`; 0 outside the table.
    pub fn get(&self, spell_type: usize, class_id: u8, stance: usize, condition: usize) -> u8 {
        if spell_type >= SPELL_TYPE_COUNT
            || !(1..=PLAYER_CLASS_COUNT as u8).contains(&class_id)
            || stance >= STANCE_COUNT
            || condition >= CNT_HSND
        {
            return 0;
        }
        self.0[Self::at(spell_type, usize::from(class_id) - 1, stance, condition)]
    }

    /// The loop of `LoadBotSpellCastingChances`: None when there are no rows (the C++ returns false).
    pub fn from_rows(rows: &[BotSpellCastingChances]) -> Option<Self> {
        if rows.is_empty() {
            return None;
        }
        let mut t = Self::default();
        for e in rows {
            if usize::from(e.spell_type_index) >= SPELL_TYPE_COUNT
                || !(1..=16).contains(&e.class_id)
                || usize::from(e.stance_index) >= STANCE_COUNT
            {
                continue;
            }
            // the C++ lists pHSN_value for the last condition too (pHSND_value is never read): kept
            let conditions = [
                e.nHSND_value,
                e.pH_value,
                e.pS_value,
                e.pHS_value,
                e.pN_value,
                e.pHN_value,
                e.pSN_value,
                e.pHSN_value,
                e.pD_value,
                e.pHD_value,
                e.pSD_value,
                e.pHSD_value,
                e.pND_value,
                e.pHND_value,
                e.pSND_value,
                e.pHSN_value,
            ];
            for (index, &value) in conditions.iter().enumerate() {
                if value == 0 {
                    continue;
                }
                let at = Self::at(
                    usize::from(e.spell_type_index),
                    usize::from(e.class_id) - 1,
                    usize::from(e.stance_index),
                    index,
                );
                t.0[at] = value.min(100);
            }
        }
        Some(t)
    }
}

/// `BotDatabase::LoadBotSpellCastingChances`: `BotSpellCastingChancesRepository::All`; None for no rows or an error.
pub async fn load_spell_casting_chances(db: &Db) -> Option<SpellCastingChances> {
    let mut c = db.conn().await.ok()?;
    let rows = db
        .repo::<BotSpellCastingChances>()
        .get_where(&mut c, "TRUE")
        .await
        .ok()?;
    SpellCastingChances::from_rows(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(spell_type: u8, class: u8, stance: u8) -> BotSpellCastingChances {
        BotSpellCastingChances {
            spell_type_index: spell_type,
            class_id: class,
            stance_index: stance,
            ..Default::default()
        }
    }

    /// bot_database.cpp:173-226: a row fills the conditions it has (0 skips, over 100 becomes 100); a row of a
    /// type, class or stance outside the table is ignored; the last condition is read from pHSN_value.
    #[test]
    fn rows_fill_the_table_with_the_cpp_quirks() {
        assert!(SpellCastingChances::from_rows(&[]).is_none());
        let mut a = row(0, 1, 2);
        a.nHSND_value = 40;
        a.pH_value = 250;
        a.pHSN_value = 33;
        a.pHSND_value = 77;
        let bad_type = row(22, 1, 2);
        let bad_class = row(0, 17, 2);
        let mut bad_stance = row(0, 1, 9);
        bad_stance.nHSND_value = 5;
        let t = SpellCastingChances::from_rows(&[a, bad_type, bad_class, bad_stance]).unwrap();
        assert_eq!(t.get(0, 1, 2, 0), 40);
        assert_eq!(t.get(0, 1, 2, 1), 100, "capped");
        assert_eq!(t.get(0, 1, 2, 7), 33);
        assert_eq!(t.get(0, 1, 2, 15), 33, "pHSND reads pHSN_value (kept)");
        assert_eq!(t.get(0, 1, 2, 2), 0);
        assert_eq!(t.get(0, 1, 8, 0), 0, "stance 9 is outside the table");
        assert_eq!(t.get(0, 2, 2, 0), 0, "other classes are untouched");
    }
}
