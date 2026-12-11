//! The warrior AA Rage of Rallos Zek (aa 131, rank 8303, spell 21773 of the PEQ data) against a real database: a level
//! 85 warrior who owns it (and the Combat Fury 6 it needs) activates it with OP_AAAction, the cooldown is sent back and
//! the self buff comes to the client. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

#[test]
fn a_warrior_activates_rage_of_rallos_zek() {
    let mut tweaks: Vec<String> = [
        "aa_ability",
        "aa_ranks",
        "aa_rank_effects",
        "aa_rank_prereqs",
        "character_alternate_abilities",
        "timers",
    ]
    .iter()
    .map(|t| format!("CREATE TABLE IF NOT EXISTS {{p}}{t} LIKE {t}"))
    .collect();
    for t in [
        "aa_ability",
        "aa_ranks",
        "aa_rank_effects",
        "aa_rank_prereqs",
    ] {
        tweaks.push(format!("INSERT IGNORE INTO {{p}}{t} SELECT * FROM {t}"));
    }
    // the PEQ rules keep the AAs of later expansions out (Expansion:CurrentExpansion 9 with UseCurrentExpansionAAOnly;
    // Rage of Rallos Zek is expansion 16, Rain of Fear): with that rule off the warrior may use it
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Expansion:UseCurrentExpansionAAOnly', 'false')"
            .to_string(),
    );
    tweaks.push(
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 21773".to_string(),
    );
    run_with(tweaks, |st| async move {
        let name = "Rageowner";
        let mut warrior = st.new_character("rageowner", name).await;
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        c.query_drop(format!(
            "UPDATE {p}character_data SET class = 1, level = 85 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        // Combat Fury 6 (aa 309, first rank 934) is the prerequisite of Rage of Rallos Zek (aa 131, first rank 8303): the table keeps first ranks
        c.query_drop(format!(
            "INSERT INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) \
             SELECT id, 934, 6, 0 FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) \
             SELECT id, 8303, 1, 0 FROM {p}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        st.enter(&mut warrior, name).await;
        let creates =
            |m: &eq_bot::model::Model| m.op_counts.get(&ops::OP_BuffCreate.0).copied().unwrap_or(0);
        let aa = |rank: u32| {
            let mut b = vec![];
            for v in [0u32, rank, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            b
        };
        let before = warrior.with_model(creates);
        let since = warrior.op_count(ops::OP_AAAction);
        warrior.send_raw(ops::OP_AAAction, aa(8303));
        assert!(
            warrior
                .wait_op(ops::OP_AAAction, since, Duration::from_secs(5))
                .await,
            "the AA is activated and its timer sent: {:?}",
            warrior.with_model(|m| m.texts.clone())
        );
        warrior
            .wait_until(|m| creates(m) > before, Duration::from_secs(10))
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the rage buff comes to the warrior: {e:?} {:?}",
                    warrior.with_model(|m| m.texts.clone())
                )
            });
    });
}
