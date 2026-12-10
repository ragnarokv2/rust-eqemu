//! `eq.get_spell_proc_limit_timer`, `eq.is_resurrection_effects` and `eq.get_spell_resurrection_sickness_check`
//! against `GetSpellProcLimitTimer`, `IsResurrectionEffects` and `GetSpellResurrectionSicknessCheck`
//! (common/spdat.cpp). The limit of a proc comes from the Proc Timer Modifier effect (512) at or after the proc
//! effect of the asked kind (85 or 419 melee 1, 201 ranged 2, 323 defensive 3), the first one found, its limit value;
//! a timer before the proc, no timer, an unknown kind or an invalid spell give 0. The resurrection effects are the
//! spells of the rules `Character:ResurrectionSicknessSpellID` (756) and `OldResurrectionSicknessSpellID` (757); the
//! sickness check answers the rule `Spells:ResurrectionEffectBlock` for an invalid spell, and for two valid ones -1
//! (rule 1, cannot stack), 2 (rule 2, a new slot) or 0. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

/// (effect slot 1..12, effect id, limit value)
type Effect = (u32, i32, i32);

const PROCS: &[(u32, &[Effect])] = &[
    // a melee proc and its timer after it
    (59301, &[(1, 85, 0), (2, 512, 5500)]),
    // a ranged proc with the timer three slots later
    (59302, &[(1, 201, 0), (4, 512, 7000)]),
    // a defensive proc
    (59303, &[(2, 323, 0), (5, 512, 9000)]),
    // the timer comes BEFORE the proc: not used
    (59304, &[(1, 512, 111), (2, 85, 0)]),
    // Add Melee Proc counts as a melee proc; the first timer after it is the one
    (59305, &[(1, 419, 0), (2, 512, 3333), (3, 512, 4444)]),
    // a proc and no timer
    (59306, &[(1, 85, 0)]),
    // two procs, the timer after the second: every kind that found its proc takes it
    (59307, &[(1, 85, 0), (2, 201, 0), (3, 512, 2222)]),
];

fn tweaks(rule: Option<i32>) -> Vec<String> {
    let mut t = vec![
        "CREATE TEMPORARY TABLE oe_proc AS SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM spells_new WHERE player_1 <> '' AND id > 2)".to_string(),
        // the two resurrection effects spells are valid ones
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id IN (756, 757, 40)".to_string(),
    ];
    for (id, effects) in PROCS {
        let clear: String = (1..=12)
            .map(|n| format!("effectid{n} = 254, effect_limit_value{n} = 0"))
            .collect::<Vec<_>>()
            .join(", ");
        let set: String = effects
            .iter()
            .map(|(n, e, l)| format!(", effectid{n} = {e}, effect_limit_value{n} = {l}"))
            .collect();
        t.push(format!(
            "UPDATE oe_proc SET id = {id}, name = 'Oeproc{id}', {clear}{set}"
        ));
        t.push("INSERT INTO {p}spells_new SELECT * FROM oe_proc".to_string());
    }
    // the stack turns the highest id into a wizard nuke
    t.push("UPDATE oe_proc SET id = 59999, name = 'Oedecoy'".to_string());
    t.push("INSERT INTO {p}spells_new SELECT * FROM oe_proc".to_string());
    if let Some(r) = rule {
        t.push(format!(
            "REPLACE INTO {{p}}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Spells:ResurrectionEffectBlock', '{r}')"
        ));
    }
    t
}

#[test]
fn proc_limit_timers() {
    run_with(tweaks(None), |st| async move {
        let mut cases: Vec<(String, String)> = vec![];
        // (spell, kind) -> the timer
        let want = |id: u32, kind: i32| -> i32 {
            let Some((_, effects)) = PROCS.iter().find(|(i, _)| *i == id) else {
                return 0;
            };
            let proc_effects: &[i32] = match kind {
                1 => &[85, 419],
                2 => &[201],
                3 => &[323],
                _ => &[],
            };
            let mut next = false;
            let mut by_slot: Vec<(u32, i32, i32)> = effects.to_vec();
            by_slot.sort();
            for (_, e, l) in by_slot {
                if proc_effects.contains(&e) {
                    next = true;
                }
                if next && e == 512 {
                    return l;
                }
            }
            0
        };
        for (id, _) in PROCS {
            for kind in 0..=5 {
                cases.push((
                    format!("eq.get_spell_proc_limit_timer({id}, {kind})"),
                    want(*id, kind).to_string(),
                ));
            }
        }
        // an invalid spell (not in the table, below 2)
        cases.push(("eq.get_spell_proc_limit_timer(1, 1)".into(), "0".into()));
        cases.push(("eq.get_spell_proc_limit_timer(30000, 1)".into(), "0".into()));
        run_cases(&st, "Proclimit", "", &cases).await;
    });
}

#[test]
fn resurrection_effects_and_the_sickness_check_with_the_block_rule_on() {
    run_with(tweaks(Some(1)), |st| async move {
        let cases: Vec<(String, String)> = [
            ("tostring(eq.is_resurrection_effects(756))", "true"),
            ("tostring(eq.is_resurrection_effects(757))", "true"),
            ("tostring(eq.is_resurrection_effects(40))", "false"),
            ("tostring(eq.is_resurrection_effects(1))", "false"),
            // rule 1: two valid spells cannot stack (-1); an invalid one answers the rule (1)
            ("eq.get_spell_resurrection_sickness_check(756, 40)", "-1"),
            ("eq.get_spell_resurrection_sickness_check(40, 756)", "-1"),
            ("eq.get_spell_resurrection_sickness_check(1, 40)", "1"),
            ("eq.get_spell_resurrection_sickness_check(40, 30000)", "1"),
        ]
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .to_vec();
        run_cases(&st, "Resblock", "", &cases).await;
    });
}

#[test]
fn the_sickness_check_with_the_block_rule_off() {
    run_with(tweaks(Some(0)), |st| async move {
        let cases: Vec<(String, String)> = [
            ("eq.get_spell_resurrection_sickness_check(756, 40)", "0"),
            ("eq.get_spell_resurrection_sickness_check(1, 40)", "0"),
        ]
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .to_vec();
        run_cases(&st, "Resopen", "", &cases).await;
    });
}
