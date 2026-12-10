//! `eq.is_disc_tome(item_id)` against `QuestManager::isdisctome` / `IsDisciplineTome` (zone/questmgr.cpp, common/spdat.cpp):
//! an item of class common and type spell (20) whose name begins with "Tome of " or "Skill: " (case matters), that no
//! wizard, enchanter, magician or necromancer may use, whose scroll effect is a valid discipline (no mana, an endurance
//! cost) that at least one of those four classes cannot use (level 255). An item that does not exist is no tome.
//! Items and spells are made here from a real tome and a real spell. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

/// (item id, name, itemclass, itemtype, classes mask, scroll effect, expected)
type Tome = (u32, &'static str, u32, u32, u32, u32, bool);

const ITEMS: &[Tome] = &[
    (59411, "Tome of Oeone", 0, 20, 1, 59401, true),
    (59412, "Skill: Oetwo", 0, 20, 1, 59401, true),
    (59413, "Scroll of Oe", 0, 20, 1, 59401, false),
    // the name begins with the words, in capitals
    (59414, "tome of Oe", 0, 20, 1, 59401, false),
    // a wizard (bit 11) may use it
    (59415, "Tome of Oefour", 0, 20, 1 | (1 << 11), 59401, false),
    // the scroll effect is no valid spell (1), a spell with mana (59403), a discipline all four casters use (59402)
    (59416, "Tome of Oefive", 0, 20, 1, 1, false),
    (59417, "Tome of Oesix", 0, 20, 1, 59403, false),
    (59418, "Tome of Oeseven", 0, 20, 1, 59402, false),
    // not a spell item, a container
    (59419, "Tome of Oeeight", 0, 0, 1, 59401, false),
    (59420, "Tome of Oenine", 1, 20, 1, 59401, false),
];

fn tweaks() -> Vec<String> {
    let mut t = vec![
        "CREATE TEMPORARY TABLE oe_item AS SELECT * FROM items WHERE name LIKE 'Tome of %' AND itemtype = 20 AND itemclass = 0 LIMIT 1".to_string(),
        "CREATE TEMPORARY TABLE oe_spell AS SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM spells_new WHERE player_1 <> '' AND id > 2)".to_string(),
    ];
    let casters_255: String = (1..=16)
        .map(|c| format!("classes{c} = 255"))
        .collect::<Vec<_>>()
        .join(", ");
    // a discipline nobody casts: mana 0, an endurance cost, every class 255
    t.push(format!(
        "UPDATE oe_spell SET id = 59401, name = 'Oedisc1', mana = 0, EndurCost = 100, {casters_255}"
    ));
    t.push("INSERT INTO {p}spells_new SELECT * FROM oe_spell".to_string());
    // a discipline the four casters have at level 1 (classes 11 to 14)
    t.push("UPDATE oe_spell SET id = 59402, name = 'Oedisc2', classes11 = 1, classes12 = 1, classes13 = 1, classes14 = 1".to_string());
    t.push("INSERT INTO {p}spells_new SELECT * FROM oe_spell".to_string());
    // a spell with mana
    t.push(format!(
        "UPDATE oe_spell SET id = 59403, name = 'Oespell', mana = 50, EndurCost = 0, {casters_255}"
    ));
    t.push("INSERT INTO {p}spells_new SELECT * FROM oe_spell".to_string());
    for (id, name, class, kind, mask, scroll, _) in ITEMS {
        t.push(format!(
            "UPDATE oe_item SET id = {id}, name = '{name}', itemclass = {class}, itemtype = {kind}, classes = {mask}, scrolleffect = {scroll}"
        ));
        t.push("INSERT INTO {p}items SELECT * FROM oe_item".to_string());
    }
    // the stack turns the highest spell id into a wizard nuke
    t.push("UPDATE oe_spell SET id = 59499, name = 'Oedecoy'".to_string());
    t.push("INSERT INTO {p}spells_new SELECT * FROM oe_spell".to_string());
    t
}

#[test]
fn only_a_discipline_tome_is_one() {
    run_with(tweaks(), |st| async move {
        let mut cases: Vec<(String, String)> = ITEMS
            .iter()
            .map(|(id, name, .., want)| {
                (
                    format!("tostring(eq.is_disc_tome({id})) --[[{name}]]"),
                    want.to_string(),
                )
            })
            .collect();
        cases.push(("tostring(eq.is_disc_tome(59999))".into(), "false".into()));
        run_cases(&st, "Disctome", "", &cases).await;
    });
}
