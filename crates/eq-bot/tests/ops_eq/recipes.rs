//! The recipe functions of `eq` against `ZoneDatabase::GetRecipeComponentItemIDs` / `GetRecipeComponentCount`
//! (zone/tradeskills.cpp), `QuestManager::GetRecipeName` and `Client::HasRecipeLearned` / `GetRecipeMadeCount`
//! (zone/client.cpp): a seeded recipe with five entries, ids in `id` order, `-1` for a missing recipe or entry,
//! the learned and made counts of the connecting character from `char_recipe_list`, and `EnableRecipe` /
//! `DisableRecipe`, which change the row and answer false (an `if (!Success())` guards the
//! `return RowsAffected() > 0`). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;
use mysql_async::prelude::Queryable;

#[test]
fn recipes_lookups_and_enable() {
    let tweaks = vec![
        "INSERT INTO {p}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES (91001, 'Seeded Recipe', 60, 1, 100, 1)"
            .to_string(),
        "INSERT INTO {p}tradeskill_recipe_entries (id, recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES \
         (91101, 91001, 1001, 1, 0, 0, 0, 0), (91102, 91001, 1002, 0, 0, 2, 0, 0), (91103, 91001, 1003, 0, 1, 3, 1, 0), (91104, 91001, 1004, 0, 0, 0, 0, 1), (91105, 91001, 1005, 2, 0, 0, 0, 0)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let list = |f: &str| format!("table.concat({f}(91001), ',')");
        let cases: Vec<(String, String)> = [
            ("eq.get_recipe_name(91001)", "Seeded Recipe"),
            ("eq.get_recipe_name(91999)", ""),
            ("eq.get_recipe_name(0)", ""),
            (&list("eq.get_recipe_component_item_ids"), "1002,1003"),
            (&list("eq.get_recipe_container_item_ids"), "1004"),
            (&list("eq.get_recipe_fail_item_ids"), "1003"),
            (&list("eq.get_recipe_salvage_item_ids"), "1003"),
            (&list("eq.get_recipe_success_item_ids"), "1001,1005"),
            ("#eq.get_recipe_component_item_ids(91999)", "0"),
            ("eq.get_recipe_component_count(91001, 1002)", "2"),
            ("eq.get_recipe_component_count(91001, 1003)", "3"),
            ("eq.get_recipe_component_count(91001, 1001)", "0"),
            ("eq.get_recipe_fail_count(91001, 1003)", "1"),
            ("eq.get_recipe_salvage_count(91001, 1003)", "1"),
            ("eq.get_recipe_success_count(91001, 1005)", "2"),
            ("eq.get_recipe_success_count(91001, 1001)", "1"),
            // no such entry, no such recipe
            ("eq.get_recipe_component_count(91001, 9999)", "-1"),
            ("eq.get_recipe_success_count(91999, 1001)", "-1"),
            // the connecting character has learned nothing yet
            ("eq.has_recipe_learned(91001)", "false"),
            ("eq.get_recipe_made_count(91001)", "0"),
            ("eq.disable_recipe(91001)", "false"),
            ("eq.enable_recipe(91001)", "false"),
            ("eq.enable_recipe(0)", "false"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_cases(&st, "Recipeone", "", &cases).await;
        // the last disable/enable pair left the row enabled; the calls changed it twice
        let en: Option<i64> = st
            .conn()
            .await
            .query_first(format!(
                "SELECT enabled FROM {p}tradeskill_recipe WHERE id = 91001"
            ))
            .await
            .unwrap();
        assert_eq!(en, Some(1));
    });
}
