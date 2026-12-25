//! The effect predicates of the `eq` table (gate G7): `eq.is_stun_spell(id)` and the like are true for a spell that
//! has the effect in any of its twelve slots (upstream `IsEffectInSpell`). For each predicate the scenario takes
//! the first real spell that carries the effect and one that does not (a plain heal), and `eq.is_beneficial_spell`
//! / `is_detrimental_spell` / `is_valid_spell` against the spell's `goodeffect` column. A player script
//! answers each call in a data bucket. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (predicate, the effect id (`SE_x`) that makes it true)
const BY_EFFECT: &[(&str, u32)] = &[
    ("eq.is_stun_spell", 21),
    ("eq.is_mesmerize_spell", 31),
    ("eq.is_charm_spell", 22),
    ("eq.is_blind_spell", 20),
    ("eq.is_fear_spell", 23),
    ("eq.is_illusion_spell", 58),
    ("eq.is_summon_item_spell", 32),
    ("eq.is_poison_counter_spell", 36),
    ("eq.is_disease_counter_spell", 35),
    ("eq.is_gate_spell", 26),
    ("eq.is_invisible_spell", 12),
];

fn has(effect: u32) -> String {
    (1..=12)
        .map(|i| format!("effectid{i} = {effect}"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

#[test]
fn group7c_eq_spell_predicates() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut picks: Vec<String> = BY_EFFECT.iter().map(|(_, e)| has(*e)).collect();
    picks.push("goodeffect = 1 AND effectid1 = 0 AND effect_base_value1 > 0".into());
    picks.push("goodeffect = 0 AND effectid1 = 0 AND effect_base_value1 < 0".into());
    let mut tweaks: Vec<String> = picks
        .iter()
        .map(|w| {
            format!(
                "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE id < 30000 AND ({w})) t)"
            )
        })
        .collect();
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 200".to_string(),
    );
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut bot = st.new_character("predbot", "Predbot").await;
        // (expression, expected)
        let mut cases: Vec<(String, String)> = Vec::new();
        // a spell that has none of the effects: the first heal of the table
        let plain: u32 = c
            .query_first(format!("SELECT id FROM {p}spells_new WHERE id = 200"))
            .await
            .unwrap()
            .unwrap();
        for (name, effect) in BY_EFFECT {
            let id: Option<u32> = c
                .query_first(format!(
                    "SELECT MIN(id) FROM {p}spells_new WHERE id < 30000 AND ({})",
                    has(*effect)
                ))
                .await
                .unwrap()
                .flatten();
            let id = id.unwrap_or_else(|| panic!("no spell with effect {effect}"));
            cases.push((format!("{name}({id})"), "true".into()));
            cases.push((format!("{name}({plain})"), "false".into()));
        }
        for w in [
            &picks[picks.len() - 2],
            &picks[picks.len() - 1],
            &"id = 200".to_string(),
        ] {
            let row: Option<(u32, i64)> = c
                .query_first(format!(
                    "SELECT id, goodeffect FROM {p}spells_new WHERE id < 30000 AND ({w}) ORDER BY id LIMIT 1"
                ))
                .await
                .unwrap();
            let Some((id, good)) = row else { continue };
            cases.push((
                format!("eq.is_beneficial_spell({id})"),
                (good != 0).to_string(),
            ));
            cases.push((
                format!("eq.is_detrimental_spell({id})"),
                (good == 0).to_string(),
            ));
            cases.push((format!("eq.is_valid_spell({id})"), "true".into()));
        }
        cases.push(("eq.is_valid_spell(0)".into(), "false".into()));
        cases.push(("eq.is_valid_spell(2000000000)".into(), "false".into()));
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:p' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_connect(e)\n",
        );
        for (i, (e, _)) in cases.iter().enumerate() {
            script += &format!("  g({i}, function() return {e} end)\n");
        }
        script += "  eq.set_data('g7c:done', '1')\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Predbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the script never finished");
        let mut bad = Vec::new();
        for (i, (e, want)) in cases.iter().enumerate() {
            let got = have.get(&format!("p{i}")).cloned().unwrap_or_default();
            if &got != want {
                bad.push(format!("{e}: want {want:?} got {got:?}"));
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(80)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
