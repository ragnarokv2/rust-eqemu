//! `Bot::GetActSpellDuration` (bot.cpp:5830): the duration of a spell a bot casts. Unlike `Mob::GetActSpellDuration`
//! it has no exemption for disciplines and no rounding to an odd number: the focus percent and the focus tics are
//! applied with integer arithmetic.
//!
//! shortcut: the AA terms (`aaSpellCastingReinforcement`, `...Mastery`, `aaMesmerizationMastery`) are read with
//! `GetAA`, which is 0 for a bot until bots hold AA state; add them with it.

use eq_formulas::Mob;
use eq_formulas::spells::focus;

/// `Bot::GetActSpellDuration(spell_id, duration)`
// shortcut: not yet called by the bot cast path and `Mob::SpellEffect` (they use the Mob version); switch them to
// this for a bot caster
#[allow(dead_code)]
pub(crate) fn bot_act_spell_duration(m: &Mob, duration: i32) -> i32 {
    let increase = 100 + m.focus[focus::SPELL_DURATION];
    let tic_inc = m.focus[focus::SPELL_DUR_BY_TIC];
    ((i64::from(duration) * increase) / 100 + tic_inc) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 100 + the duration focus percent of the duration, then the tics; 59 at +50% is 88 (the Mob version
    /// rounds an even, inexact 88.5 up to 89).
    #[test]
    fn the_duration_is_not_rounded_to_odd() {
        let mut m = Mob::default();
        assert_eq!(bot_act_spell_duration(&m, 60), 60);
        m.focus[focus::SPELL_DURATION] = 50;
        assert_eq!(bot_act_spell_duration(&m, 59), 88);
        m.focus[focus::SPELL_DUR_BY_TIC] = 3;
        assert_eq!(bot_act_spell_duration(&m, 60), 93);
    }
}
