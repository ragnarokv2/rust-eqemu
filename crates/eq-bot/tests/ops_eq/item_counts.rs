//! `eq.count_item` and `eq.remove_item` against `QuestManager::countitem` / `removeitem` (zone/questmgr.cpp) and
//! `Client::CountItem` / `RemoveItem` (zone/client.cpp) on the initiator: the count adds up the charges of a
//! stack (an item without a stack counts 1), `remove_item(id)` takes one, `remove_item(id, n)` takes n, a stack
//! (the items go to free general slots: `SummonItem` queues them on the cursor, where only the first is counted)
//! gives what is asked of it and the whole stack when it is no more than the rest. Cloth Veil (1002) is no stack,
//! Gnoll Fur Patch (1210) stacks to 20. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

fn tweaks() -> Vec<String> {
    vec!["INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1002, 1210)".to_string()]
}

fn run_case(
    name: &'static str,
    setup: &'static [&'static str],
    cases: &'static [(&'static str, &'static str)],
) {
    run_with(tweaks(), move |st| async move {
        let cases: Vec<(String, String)> = cases
            .iter()
            .map(|(e, w)| (e.to_string(), w.to_string()))
            .collect();
        run_phased(&st, name, "", setup, &cases).await;
    });
}

const THREE_VEILS: [&str; 3] = [
    "e.self:SummonItemIntoInventory({item_id = 1002})",
    "e.self:SummonItemIntoInventory({item_id = 1002})",
    "e.self:SummonItemIntoInventory({item_id = 1002})",
];

#[test]
fn remove_item_takes_the_quantity_given() {
    run_case(
        "Itemone",
        &[
            THREE_VEILS[0],
            THREE_VEILS[1],
            THREE_VEILS[2],
            "eq.remove_item(1002, 2)",
        ],
        &[
            ("eq.count_item(1002)", "1"),
            ("eq.count_item(99999999)", "0"),
        ],
    );
}

#[test]
fn remove_item_takes_one_by_default() {
    run_case(
        "Itemtwo",
        &[
            THREE_VEILS[0],
            THREE_VEILS[1],
            THREE_VEILS[2],
            "eq.remove_item(1002)",
        ],
        &[("eq.count_item(1002)", "2")],
    );
}

#[test]
fn a_stack_counts_its_charges_and_gives_what_is_asked() {
    run_case(
        "Itemthree",
        &[
            "e.self:SummonItemIntoInventory({item_id = 1210, charges = 20})",
            "eq.remove_item(1210, 5)",
        ],
        &[("eq.count_item(1210)", "15")],
    );
}

#[test]
fn a_quantity_above_the_stack_takes_the_whole_stack() {
    run_case(
        "Itemfour",
        &[
            "e.self:SummonItemIntoInventory({item_id = 1210, charges = 20})",
            "eq.remove_item(1210, 30)",
        ],
        &[("eq.count_item(1210)", "0")],
    );
}

#[test]
fn summoned_veils_are_counted() {
    run_case(
        "Itemfive",
        &[THREE_VEILS[0], THREE_VEILS[1], THREE_VEILS[2]],
        &[("eq.count_item(1002)", "3")],
    );
}
