//! `BotDatabase::SaveBuffs` and `LoadBuffs` (zone/bot_database.cpp): a bot's buffs in `bot_buffs`.

use eq_db_repos::tables::bot_buffs::BotBuffs;

use crate::buffs::Buff;
use crate::db::Db;
use crate::spell_cures::{
    CORRUPTION_COUNTER, CURSE_COUNTER, DISEASE_COUNTER, POISON_COUNTER, counters_of,
};
use crate::spell_data::Spells;

/// `BUFF_COUNT` (common/eq_packet_structs.h:33). A bot has `Spells:MaxBuffSlotsNPC` (60) buff slots, so as in C++ the
/// buffs past the first 42 slots are not saved.
pub const BUFF_COUNT: usize = 42;

/// The rows `SaveBuffs` writes for the bot's buff slots (the first `BUFF_COUNT`, valid spells only). A row
/// has the counters of the one counter effect its spell carries and none of the others. As upstream,
/// `instrument_mod` is not copied: the row keeps its default (10).
pub(crate) fn save_rows(bot_id: u32, slots: &[Option<Buff>], spells: &Spells) -> Vec<BotBuffs> {
    let mut v = vec![];
    for b in slots.iter().take(BUFF_COUNT).flatten() {
        let r = &b.row;
        let Some(sp) = spells.get(r.spell_id) else {
            continue;
        };
        let only = |effect: i32| {
            if counters_of(sp, effect) > 0 {
                r.counters
            } else {
                0
            }
        };
        v.push(BotBuffs {
            bot_id,
            spell_id: u32::from(r.spell_id),
            caster_level: r.caster_level,
            duration_formula: sp.formula.buff_duration_formula,
            tics_remaining: r.ticsremaining as u32,
            poison_counters: only(POISON_COUNTER),
            disease_counters: only(DISEASE_COUNTER),
            curse_counters: only(CURSE_COUNTER),
            corruption_counters: only(CORRUPTION_COUNTER),
            numhits: r.numhits,
            melee_rune: r.melee_rune,
            magic_rune: r.magic_rune,
            dot_rune: r.dot_rune as u32,
            persistent: i8::from(r.persistent != 0),
            caston_x: r.caston_x,
            caston_y: r.caston_y,
            caston_z: r.caston_z,
            extra_di_chance: r.ExtraDIChance as u32,
            ..Default::default()
        });
    }
    v
}

/// `LoadBuffs`: the buffs of the rows in order, packed from slot 0 (the C++ counts them up, whatever slot
/// they were in), at most `BUFF_COUNT`; the counters are those of the first counter effect the spell has;
/// the caster is gone (0). A row of an unknown spell is skipped here (the C++ keeps it and treats it as no
/// buff).
pub(crate) fn load_slots(rows: &[BotBuffs], spells: &Spells) -> Vec<Option<Buff>> {
    let mut slots: Vec<Option<Buff>> = vec![];
    for e in rows.iter().take(BUFF_COUNT) {
        let Ok(id) = u16::try_from(e.spell_id) else {
            continue;
        };
        let Some(sp) = spells.get(id) else {
            continue;
        };
        let counters = if counters_of(sp, POISON_COUNTER) > 0 {
            e.poison_counters
        } else if counters_of(sp, DISEASE_COUNTER) > 0 {
            e.disease_counters
        } else if counters_of(sp, CURSE_COUNTER) > 0 {
            e.curse_counters
        } else if counters_of(sp, CORRUPTION_COUNTER) > 0 {
            e.corruption_counters
        } else {
            0
        };
        slots.push(Some(Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: id,
                caster_level: e.caster_level,
                ticsremaining: e.tics_remaining as i32,
                counters,
                numhits: e.numhits,
                melee_rune: e.melee_rune,
                magic_rune: e.magic_rune,
                dot_rune: e.dot_rune as i32,
                persistent: e.persistent as u8,
                caston_x: e.caston_x,
                caston_y: e.caston_y,
                caston_z: e.caston_z,
                ExtraDIChance: e.extra_di_chance as i32,
                instrument_mod: e.instrument_mod,
                ..Default::default()
            },
            caster: 0,
        }));
    }
    slots
}

/// `BotDatabase::LoadBuffs`' read.
pub async fn load_rows(db: &Db, bot_id: u32) -> Vec<BotBuffs> {
    let Ok(mut c) = db.conn().await else {
        return vec![];
    };
    db.repo::<BotBuffs>()
        .get_where(&mut c, &format!("`bot_id` = {bot_id}"))
        .await
        .unwrap_or_default()
}

/// `BotDatabase::DeleteBuffs`
pub async fn delete_rows(db: &Db, bot_id: u32) -> bool {
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    db.repo::<BotBuffs>()
        .delete_where(&mut c, &format!("`bot_id` = {bot_id}"))
        .await
        .is_ok()
}

/// `BotDatabase::SaveBuffs`: delete the old rows, insert the new; a failed insert deletes again and fails.
pub async fn save(db: &Db, bot_id: u32, rows: Vec<BotBuffs>) -> bool {
    if !delete_rows(db, bot_id).await {
        return false;
    }
    if rows.is_empty() {
        return true;
    }
    let Ok(mut c) = db.conn().await else {
        return false;
    };
    if db
        .repo::<BotBuffs>()
        .insert_many(&mut c, &rows)
        .await
        .is_ok_and(|n| n > 0)
    {
        return true;
    }
    drop(c);
    delete_rows(db, bot_id).await;
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn spells() -> Spells {
        let mut s = crate::itest::server(0, crate::itest::dead_db(), vec![])
            .0
            .spells;
        // 900: a poison counter spell (SE 36, +5); 901: a plain buff
        let mut poison = SpellData::from_row(SpellsNew::default(), 900);
        poison.formula.effect_id = [254; 12];
        poison.formula.effect_id[0] = POISON_COUNTER;
        poison.formula.base_value[0] = 5;
        poison.formula.buff_duration_formula = 7;
        let mut plain = SpellData::from_row(SpellsNew::default(), 901);
        plain.formula.effect_id = [254; 12];
        s.insert_for_test(poison);
        s.insert_for_test(plain);
        s
    }

    fn buff(spell: u16, counters: u32) -> Option<Buff> {
        Some(Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 12,
                counters,
                numhits: 3,
                instrument_mod: 25,
                ..Default::default()
            },
            caster: 4,
        })
    }

    /// bot_database.cpp SaveBuffs: only valid spells, counters of the matching effect only, the duration
    /// formula of the spell, instrument_mod left at the row default; LoadBuffs packs them from slot 0, with
    /// the counters of the first counter effect and no caster.
    #[test]
    fn the_buffs_round_trip_as_upstream_writes_and_reads_them() {
        let sp = spells();
        let slots = vec![None, buff(900, 5), buff(999, 1), buff(901, 8)];
        let rows = save_rows(7, &slots, &sp);
        assert_eq!(rows.len(), 2, "the unknown spell 999 is not saved");
        assert_eq!(
            (
                rows[0].spell_id,
                rows[0].poison_counters,
                rows[0].duration_formula
            ),
            (900, 5, 7)
        );
        assert_eq!(
            (
                rows[1].spell_id,
                rows[1].poison_counters,
                rows[1].disease_counters
            ),
            (901, 0, 0)
        );
        assert_eq!(
            (
                rows[0].instrument_mod,
                rows[0].tics_remaining,
                rows[0].numhits
            ),
            (10, 12, 3)
        );
        let back = load_slots(&rows, &sp);
        assert_eq!(back.len(), 2);
        let b = back[0].as_ref().unwrap();
        assert_eq!(
            (b.row.spell_id, b.row.counters, b.caster, b.row.caster_level),
            (900, 5, 0, 30)
        );
        assert_eq!(back[1].as_ref().unwrap().row.counters, 0);
    }
}
