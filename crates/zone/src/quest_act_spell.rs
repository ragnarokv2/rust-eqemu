//! `Mob:GetActSpellDuration(spell_id, duration)`, `GetActSpellCasttime(spell_id, casttime)` and
//! `GetActSpellRange(spell_id, range)`: the mob's focus-adjusted value of a spell's duration, cast time
//! and range (`Mob::GetActSpell*`, the formulas of eq-formulas). `GetActSpellCost` needs the caster's
//! buff slots and a random draw and is not bound.

use crate::Server;

impl Server {
    /// `QuestHost::mob_get` keys `GetActSpellDuration`, `GetActSpellCasttime`, `GetActSpellRange`
    pub(crate) fn quest_act_spell(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let m = self.fighter(id).map(|m| *m)?;
        let spell_id = u16::try_from(args[0] as i64).ok()?;
        let s = self.spells.get(spell_id)?;
        let f = self.rules.f();
        Some(match key {
            "GetActSpellDuration" => {
                f64::from(f.act_spell_duration(&m, spell_id, &s.formula, args[1] as i64 as i32))
            }
            "GetActSpellCasttime" => f64::from(f.act_spell_casttime(
                &m,
                &self.rules.formula,
                &s.formula,
                args[1] as i64 as i32,
            )),
            "GetActSpellRange" => f64::from(f.act_spell_range(&m, args[1] as f32)),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unknown_spells_and_keys_answer_nothing() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        // a spell with no focus on the caster keeps its duration, cast time and range
        let mut sp = crate::spell_data::SpellData::from_row(
            eq_db_repos::tables::spells_new::SpellsNew::default(),
            700,
        );
        sp.formula.cast_time = 3000;
        s.spells.insert_for_test(sp);
        assert_eq!(
            s.quest_act_spell(id, "GetActSpellDuration", [700.0, 60.0]),
            Some(60.0)
        );
        assert_eq!(
            s.quest_act_spell(id, "GetActSpellCasttime", [700.0, 3000.0]),
            Some(3000.0)
        );
        assert_eq!(
            s.quest_act_spell(id, "GetActSpellRange", [700.0, 80.0]),
            Some(80.0)
        );
        // no such spell: nothing (the script gets 0)
        assert_eq!(
            s.quest_act_spell(id, "GetActSpellDuration", [999.0, 60.0]),
            None
        );
        assert_eq!(s.quest_act_spell(id, "Bogus", [0.0, 0.0]), None);
        assert_eq!(
            s.quest_act_spell(9999, "GetActSpellRange", [5.0, 50.0]),
            None
        );
    }
}
