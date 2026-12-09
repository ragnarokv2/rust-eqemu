//! `eq.get_spell_stat(spell_id, identifier[, slot])` against `GetSpellStatValue` (common/spdat.cpp): every identifier of
//! its table that reads one plain numeric member of a spell (the same name as a column of `spells_new` with the
//! underscores left out) and the identifiers that read a slot of an array (the class levels, the base, limit, max and
//! formula of an effect slot, the effect id, the components, their counts and the no-expend flags: slot 1 is index 0,
//! and 0 is index 0 too), on a sample of real spells; a float member answers its integer part; an unknown identifier
//! or spell answers 0. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;
use mysql_async::prelude::Queryable;

/// (identifier, column of `spells_new`)
const SIMPLE: &[(&str, &str)] = &[
    ("range", "range"),
    ("aoe_range", "aoerange"),
    ("push_back", "pushback"),
    ("push_up", "pushup"),
    ("cast_time", "cast_time"),
    ("recovery_time", "recovery_time"),
    ("recast_time", "recast_time"),
    ("buff_duration_formula", "buffdurationformula"),
    ("buff_duration", "buffduration"),
    ("aeduration", "AEDuration"),
    ("mana", "mana"),
    ("goodeffect", "goodEffect"),
    ("activated", "Activated"),
    ("resisttype", "resisttype"),
    ("targettype", "targettype"),
    ("basediff", "basediff"),
    ("skill", "skill"),
    ("zonetype", "zonetype"),
    ("environmenttype", "EnvironmentType"),
    ("timeofday", "TimeOfDay"),
    ("castinganim", "CastingAnim"),
    ("spellaffectindex", "SpellAffectIndex"),
    ("disallow_sit", "disallow_sit"),
    ("uninterruptable", "uninterruptable"),
    ("resistdiff", "ResistDiff"),
    ("dot_stacking_exempt", "dot_stacking_exempt"),
    ("recourselink", "RecourseLink"),
    ("no_partial_resist", "no_partial_resist"),
    ("short_buff_box", "short_buff_box"),
    ("descnum", "descnum"),
    ("effectdescnum", "effectdescnum"),
    ("npc_no_los", "npc_no_los"),
    ("reflectable", "reflectable"),
    ("bonushate", "bonushate"),
    ("endurcost", "EndurCost"),
    ("endurtimerindex", "EndurTimerIndex"),
    ("hateadded", "HateAdded"),
    ("endurupkeep", "EndurUpkeep"),
    ("numhitstype", "numhitstype"),
    ("numhits", "numhits"),
    ("pvpresistbase", "pvpresistbase"),
    ("pvpresistcalc", "pvpresistcalc"),
    ("pvpresistcap", "pvpresistcap"),
    ("spell_category", "spell_category"),
    ("can_mgb", "can_mgb"),
    ("minresist", "MinResist"),
    ("maxresist", "MaxResist"),
    ("viral_targets", "viral_targets"),
    ("viral_timer", "viral_timer"),
    ("nimbuseffect", "nimbuseffect"),
    ("suspendable", "suspendable"),
    ("viral_range", "viral_range"),
    ("spellgroup", "spellgroup"),
    ("rank", "rank"),
    ("castrestriction", "CastRestriction"),
    ("allowrest", "allowrest"),
    ("incombat", "InCombat"),
    ("outofcombat", "OutofCombat"),
    ("aemaxtargets", "aemaxtargets"),
    ("persistdeath", "persistdeath"),
    ("min_dist", "min_dist"),
    ("min_dist_mod", "min_dist_mod"),
    ("max_dist", "max_dist"),
    ("min_range", "min_range"),
];
/// `bool` members of the C++ spell struct
const BOOLS: &[&str] = &[
    "uninterruptable",
    "no_partial_resist",
    "npc_no_los",
    "reflectable",
    "can_mgb",
];
/// (identifier, column prefix, first number, count): identifier with slot k reads column prefix + (first + k - 1)
const ARRAYS: &[(&str, &str, usize, usize)] = &[
    ("classes", "classes", 1, 16),
    ("base", "effect_base_value", 1, 12),
    ("base2", "effect_limit_value", 1, 12),
    ("max", "max", 1, 12),
    ("formula", "formula", 1, 12),
    ("effectid", "effectid", 1, 12),
    ("components", "components", 1, 4),
    ("component_counts", "component_counts", 1, 4),
    ("noexpendreagent", "NoexpendReagent", 1, 4),
];

#[test]
fn spell_stats_by_identifier() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id < 30000 AND id % 331 = 0 AND player_1 <> ''"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut sel: Vec<String> = vec!["id".into()];
        for (_, col) in SIMPLE {
            sel.push(format!("CAST(COALESCE(`{col}`, 0) AS DOUBLE) AS `{col}`"));
        }
        for (_, pre, first, n) in ARRAYS {
            for k in 0..*n {
                let col = format!("{pre}{}", first + k);
                sel.push(format!("CAST(COALESCE(`{col}`, 0) AS DOUBLE) AS `{col}`"));
            }
        }
        let rows: Vec<mysql_async::Row> = c
            .query(format!(
                "SELECT {} FROM {p}spells_new WHERE id >= 2 AND player_1 <> '' ORDER BY id",
                sel.join(", ")
            ))
            .await
            .unwrap();
        assert!(rows.len() > 40, "{} spells", rows.len());
        let ids: Vec<i64> = rows
            .iter()
            .map(|r| r.get::<i64, _>("id").unwrap())
            .collect();
        let prelude = format!(
            "local IDS = {{{}}}\nlocal function diff(f, want, ...)\n  local bad = {{}}\n  for i, id in ipairs(IDS) do\n    local g = f(id, ...)\n    if g ~= want[i] then bad[#bad + 1] = id .. '=' .. tostring(g) .. '/' .. tostring(want[i]) end\n  end\n  return table.concat(bad, ' ')\nend\n",
            ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
        );
        let val = |r: &mysql_async::Row, col: &str| -> i64 {
            let v = r.get::<f64, _>(col).unwrap().trunc() as i64;
            // the members the C++ declares as bool (Strings::ToBool of the column) answer 0 or 1
            if BOOLS.contains(&col) {
                i64::from(v != 0)
            } else {
                v
            }
        };
        let list = |f: &dyn Fn(&mysql_async::Row) -> i64| -> String {
            rows.iter()
                .map(|r| f(r).to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut cases: Vec<(String, String)> = Vec::new();
        for (ident, col) in SIMPLE {
            cases.push((
                format!(
                    "diff(function(id) return eq.get_spell_stat(id, '{ident}') end, {{{}}})",
                    list(&|r| val(r, col))
                ),
                String::new(),
            ));
        }
        for (ident, pre, first, n) in ARRAYS {
            for slot in [0usize, 1, 2, *n] {
                let idx = slot.saturating_sub(1);
                let col = format!("{pre}{}", first + idx);
                cases.push((
                    format!("diff(function(id) return eq.get_spell_stat(id, '{ident}', {slot}) end, {{{}}})", list(&|r| val(r, &col))),
                    String::new(),
                ));
            }
        }
        cases.push(("eq.get_spell_stat(1, 'range')".into(), "0".into()));
        cases.push(("eq.get_spell_stat(2000000000, 'range')".into(), "0".into()));
        cases.push((
            format!("eq.get_spell_stat({}, 'nosuchstat')", ids[0]),
            "0".into(),
        ));
        cases.push((format!("eq.get_spell_stat({}, '')", ids[0]), "0".into()));
        // the identifier is not case sensitive
        cases.push((
            format!(
                "eq.get_spell_stat({0}, 'MANA') == eq.get_spell_stat({0}, 'mana')",
                ids[0]
            ),
            "true".into(),
        ));
        run_cases(&st, "Spellstatone", &prelude, &cases).await;
    });
}
