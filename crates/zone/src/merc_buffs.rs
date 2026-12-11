//! `ZoneDatabase::SaveMercenaryBuffs` and `LoadMercenaryBuffs` (zone/zonedb.cpp:2380, 2406): a merc's buffs in
//! `merc_buffs`, written when it is saved and read, then deleted, when it is loaded. Like the bot buffs
//! (bot/buffs.rs) apart from the table.

use eq_db_repos::tables::merc_buffs::MercBuffs;

use crate::buffs::Buff;
use crate::spell_cures::{
    CORRUPTION_COUNTER, CURSE_COUNTER, DISEASE_COUNTER, POISON_COUNTER, counters_of,
};
use crate::spell_data::Spells;

/// `BUFF_COUNT`
const BUFF_COUNT: usize = crate::bot::buffs::BUFF_COUNT;

/// The rows `SaveMercenaryBuffs` writes: the valid spells of the buff slots, with the counters of the one
/// counter effect the spell has. (Upstream loops `slot_id <= BUFF_COUNT`, one slot past the array.)
pub(crate) fn save_rows(merc_id: u32, slots: &[Option<Buff>], spells: &Spells) -> Vec<MercBuffs> {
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
        v.push(MercBuffs {
            MercId: merc_id,
            SpellId: u32::from(r.spell_id),
            CasterLevel: u32::from(r.caster_level),
            DurationFormula: sp.formula.buff_duration_formula,
            TicsRemaining: r.ticsremaining,
            PoisonCounters: only(POISON_COUNTER),
            DiseaseCounters: only(DISEASE_COUNTER),
            CurseCounters: only(CURSE_COUNTER),
            CorruptionCounters: only(CORRUPTION_COUNTER),
            HitCount: r.numhits,
            MeleeRune: r.melee_rune,
            MagicRune: r.magic_rune,
            dot_rune: r.dot_rune,
            caston_x: r.caston_x,
            caston_y: r.caston_y,
            caston_z: r.caston_z,
            Persistent: i8::from(r.persistent != 0),
            ExtraDIChance: r.ExtraDIChance,
            ..Default::default()
        });
    }
    v
}

/// `LoadMercenaryBuffs`: the rows in order from slot 0, at most `BUFF_COUNT`; the counters are those of the
/// last counter effect the spell has (each test overwrites the one before, as upstream); the caster is gone.
/// A row of an unknown spell is skipped (upstream keeps it as a slot that is no buff).
pub(crate) fn load_slots(rows: &[MercBuffs], spells: &Spells) -> Vec<Option<Buff>> {
    let mut slots = vec![];
    for e in rows.iter().take(BUFF_COUNT) {
        let Ok(id) = u16::try_from(e.SpellId) else {
            continue;
        };
        let Some(sp) = spells.get(id) else {
            continue;
        };
        let mut counters = 0;
        for (effect, c) in [
            (POISON_COUNTER, e.PoisonCounters),
            (DISEASE_COUNTER, e.DiseaseCounters),
            (CURSE_COUNTER, e.CurseCounters),
            (CORRUPTION_COUNTER, e.CorruptionCounters),
        ] {
            if counters_of(sp, effect) > 0 {
                counters = c;
            }
        }
        slots.push(Some(Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: id,
                caster_level: e.CasterLevel as u8,
                ticsremaining: e.TicsRemaining,
                counters,
                numhits: e.HitCount,
                melee_rune: e.MeleeRune,
                magic_rune: e.MagicRune,
                dot_rune: e.dot_rune,
                persistent: e.Persistent as u8,
                caston_x: e.caston_x,
                caston_y: e.caston_y,
                caston_z: e.caston_z,
                ExtraDIChance: e.ExtraDIChance,
                ..Default::default()
            },
            caster: 0,
        }));
    }
    slots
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
                ..Default::default()
            },
            caster: 4,
        })
    }

    /// zonedb.cpp:2380-2470: only valid spells are saved, the counters of the spell's own counter effect, its
    /// duration formula; the load packs the rows from slot 0 with no caster.
    #[test]
    fn the_buffs_round_trip() {
        let sp = spells();
        let slots = vec![None, buff(900, 5), buff(999, 1), buff(901, 8)];
        let rows = save_rows(7, &slots, &sp);
        assert_eq!(rows.len(), 2, "the unknown spell 999 is not saved");
        assert_eq!(
            (
                rows[0].MercId,
                rows[0].SpellId,
                rows[0].PoisonCounters,
                rows[0].DurationFormula
            ),
            (7, 900, 5, 7)
        );
        assert_eq!(
            (rows[1].SpellId, rows[1].PoisonCounters, rows[1].HitCount),
            (901, 0, 3)
        );
        let back = load_slots(&rows, &sp);
        assert_eq!(back.len(), 2);
        let b = back[0].as_ref().unwrap();
        assert_eq!((b.row.spell_id, b.row.counters, b.caster), (900, 5, 0));
        assert_eq!(back[1].as_ref().unwrap().row.numhits, 3);
    }
}
