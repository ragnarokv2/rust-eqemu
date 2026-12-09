//! Spell lists of `eq` that are written out in `common/spdat.cpp`: `IsInstrumentModifierAppliedToSpellEffect`
//! (an instant mana or endurance effect only on a spell with no duration, the effects of its second switch
//! group never, every other effect yes), `IsCastRestrictedSpell` (the 60 spell ids of its switch) and
//! `IsBardOnlyStackEffect` (only BardAEDot, 334). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;
use mysql_async::prelude::Queryable;

/// effects that only count on a spell with `buffduration` 0 (CurrentEndurance, CurrentMana)
const INSTANT_ONLY: &[i64] = &[189, 15];
/// effects the bard instrument modifiers never apply to
const NEVER: &[i64] = &[
    11, 12, 13, 14, 15, 18, 19, 21, 27, 28, 29, 30, 31, 57, 63, 86, 89, 98, 119, 152, 158, 160,
    161, 162, 179, 180, 189, 260, 261, 270, 298, 310, 314, 315, 316, 329, 351, 361, 417,
];
/// `IsCastRestrictedSpell`
const RESTRICTED: &[i64] = &[
    300, 778, 780, 781, 782, 783, 784, 785, 810, 811, 813, 814, 815, 816, 817, 818, 819, 841, 905,
    911, 982, 1200, 1201, 1202, 1203, 1204, 1205, 1209, 1211, 1212, 1213, 1214, 1215, 1216, 1217,
    1218, 1219, 1343, 1923, 1924, 2079, 2314, 2859, 3014, 3355, 3716, 3921, 6503, 6817, 6818, 6819,
    6820, 6821, 6822, 6823, 6824, 39851, 39852, 39853, 39854,
];

#[test]
fn instrument_modifier_cast_restricted_and_bard_stack() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id < 30000 AND id % 211 = 0 AND player_1 <> ''"
            .to_string(),
        // the restricted spells that exist, so that a valid-spell check does not hide them
        format!(
            "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id IN ({}) AND player_1 <> ''",
            RESTRICTED.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
        ),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let rows: Vec<(i64, i64)> = c
            .query(format!(
                "SELECT id, buffduration FROM {p}spells_new WHERE player_1 <> '' AND id >= 2 ORDER BY id"
            ))
            .await
            .unwrap();
        assert!(rows.len() > 60, "{} spells", rows.len());
        let prelude = format!(
            "local IDS = {{{}}}\nlocal function bits(f, ...)\n  local t = {{}}\n  for i, id in ipairs(IDS) do t[i] = f(id, ...) and '1' or '0' end\n  return table.concat(t)\nend\n",
            rows.iter()
                .map(|r| r.0.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let mut cases: Vec<(String, String)> = Vec::new();
        for effect in [0i64, 1, 15, 21, 32, 58, 12, 189, 254, 500] {
            let want: String = rows
                .iter()
                .map(|(_, bdur)| {
                    let yes = if INSTANT_ONLY.contains(&effect) {
                        *bdur == 0
                    } else {
                        !NEVER.contains(&effect)
                    };
                    if yes { '1' } else { '0' }
                })
                .collect();
            cases.push((
                format!("bits(eq.is_instrument_modifier_applied_to_spell_effect, {effect})"),
                want,
            ));
        }
        let want: String = rows
            .iter()
            .map(|(id, _)| if RESTRICTED.contains(id) { '1' } else { '0' })
            .collect();
        assert!(want.contains('1'), "no restricted spell in the table");
        cases.push(("bits(eq.is_cast_restricted_spell)".into(), want));
        cases.push(("eq.is_cast_restricted_spell(1)".into(), "false".into()));
        cases.push((
            "eq.is_instrument_modifier_applied_to_spell_effect(1, 0)".into(),
            "false".into(),
        ));
        let bard: String = (0..=540)
            .map(|e| if e == 334 { '1' } else { '0' })
            .collect();
        cases.push((
            "(function() local t = {} for i = 0, 540 do t[i + 1] = eq.is_bard_only_stack_effect(i) and '1' or '0' end return table.concat(t) end)()".into(),
            bard,
        ));
        run_cases(&st, "Listsone", &prelude, &cases).await;
    });
}
