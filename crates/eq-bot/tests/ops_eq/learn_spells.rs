//! `eq.scribe_spells` and `eq.train_discs` against `QuestManager::scribespells` / `traindiscs` and
//! `Client::ScribeSpells` / `GetScribeableSpells` / `LearnDisciplines` / `GetLearnableDisciplines` (zone/client.cpp).
//!
//! The scratch spell table holds only spells made here, every one with the same level in all 16 class columns (so
//! the character's class does not matter): `Client::GetScribeableSpells` skips a spell whose warrior level is 0,
//! and one of a spell group is scribed only when it is the TOP rank of its group and its level is within
//! `min..=max`, while the group counts only when some spell of it is within the levels. A discipline is a spell
//! with no mana and an endurance cost. Both calls return the count, and the level arguments are `uint8` (256 + n
//! is n). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased_texts;

/// (id, level, spell group, rank): plain spells and a group of three ranks (the top rank is 59007)
const SPELLS: [(u32, u32, u32, u32); 8] = [
    (59001, 5, 0, 0),
    (59002, 10, 0, 0),
    (59003, 15, 0, 0),
    (59004, 20, 0, 0),
    (59005, 30, 0, 0),
    (59006, 8, 7777, 1),
    (59007, 12, 7777, 3),
    (59008, 10, 7777, 2),
];
/// disciplines: (id, level)
const DISCS: [(u32, u32); 3] = [(59101, 10), (59102, 20), (59103, 40)];

fn tweaks() -> Vec<String> {
    let all = |level: u32| {
        (1..=16)
            .map(|c| format!("classes{c} = {level}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut t = vec![
        // what the scratch table holds besides these spells is never scribeable
        "UPDATE {p}spells_new SET classes1 = 0".to_string(),
        "CREATE TEMPORARY TABLE oe_spell AS SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM spells_new WHERE mana > 0 AND EndurCost = 0 AND player_1 <> '' AND id < 30000)".to_string(),
        "CREATE TEMPORARY TABLE oe_disc AS SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM spells_new WHERE mana = 0 AND EndurCost > 0 AND player_1 <> '' AND id < 30000)".to_string(),
    ];
    for (id, level, group, rank) in SPELLS {
        t.push(format!(
            "UPDATE oe_spell SET id = {id}, name = 'Oespell{id}', skill = 0, spellgroup = {group}, `rank` = {rank}, {}",
            all(level)
        ));
        t.push("INSERT INTO {p}spells_new SELECT * FROM oe_spell".to_string());
    }
    for (id, level) in DISCS {
        t.push(format!(
            "UPDATE oe_disc SET id = {id}, name = 'Oedisc{id}', skill = 0, spellgroup = 0, `rank` = 0, {}",
            all(level)
        ));
        t.push("INSERT INTO {p}spells_new SELECT * FROM oe_disc".to_string());
    }
    // the stack turns the highest id into a wizard nuke: a decoy that no class can scribe (warrior level 0)
    t.push("UPDATE oe_spell SET id = 59999, name = 'Oedecoy', spellgroup = 0, `rank` = 0, classes1 = 0".to_string());
    t.push("INSERT INTO {p}spells_new SELECT * FROM oe_spell".to_string());
    t
}

const BOOK: &str = "table.concat(e.self:GetScribedSpells(), ',')";
const DISCIPLINES: &str = "table.concat(e.self:GetLearnedDisciplines(), ',')";

#[test]
fn scribe_spells_counts_and_takes_the_top_rank_of_a_group() {
    run_with(tweaks(), |st| async move {
        let setup = ["eq.set_data('oe:s1', tostring(eq.scribe_spells(15)))"];
        let cases: Vec<(String, String)> = vec![
            // 1..=15: the plain spells of level 5, 10, 15 and the group's top rank (12); ranks 1 and 2 never
            ("eq.get_data('oe:s1')".into(), "4".into()),
            (BOOK.into(), "59001,59002,59003,59007".into()),
            // a second call (its own event) with min 11: 59004 (20) and 59005 (30); the group's top rank is
            // scribed already, and nothing is left below 11
            ("eq.scribe_spells(30, 11)".into(), "2".into()),
        ];
        run_phased_texts(
            &st,
            "Scribeone",
            "",
            &setup,
            &cases,
            &["You have learned 4 new spells!"],
        )
        .await;
    });
}

#[test]
fn scribe_spells_skips_a_group_whose_top_rank_is_out_of_the_levels() {
    run_with(tweaks(), |st| async move {
        // 1..=10: ranks 1 and 2 of the group are within the levels, so the group is in the cache, but its top rank
        // (12) is not: none of the group; the plain spells of level 5 and 10 only
        let setup = ["eq.set_data('oe:s1', tostring(eq.scribe_spells(10)))"];
        let cases: Vec<(String, String)> = vec![
            ("eq.get_data('oe:s1')".into(), "2".into()),
            (BOOK.into(), "59001,59002".into()),
            // nothing within 40..=50
            ("eq.scribe_spells(50, 40)".into(), "0".into()),
        ];
        run_phased_texts(
            &st,
            "Scribetwo",
            "",
            &setup,
            &cases,
            &["You have learned 2 new spells!"],
        )
        .await;
    });
}

#[test]
fn train_discs_counts_and_learns_the_disciplines_not_the_spells() {
    run_with(tweaks(), |st| async move {
        let setup = ["eq.set_data('oe:d1', tostring(eq.train_discs(25)))"];
        let cases: Vec<(String, String)> = vec![
            ("eq.get_data('oe:d1')".into(), "2".into()),
            (DISCIPLINES.into(), "59101,59102".into()),
            ("eq.train_discs(50, 30)".into(), "1".into()),
            (BOOK.into(), "".into()),
        ];
        run_phased_texts(
            &st,
            "Traindisc",
            "",
            &setup,
            &cases,
            &["You have learned 2 new disciplines!"],
        )
        .await;
    });
}

#[test]
fn the_levels_are_uint8() {
    run_with(tweaks(), |st| async move {
        // 271 = 256 + 15 and 281 = 256 + 25 as the uint8 the C++ takes
        let setup = [
            "eq.set_data('oe:s1', tostring(eq.scribe_spells(271)))",
            "eq.set_data('oe:d1', tostring(eq.train_discs(281)))",
        ];
        let cases: Vec<(String, String)> = vec![
            ("eq.get_data('oe:s1')".into(), "4".into()),
            ("eq.get_data('oe:d1')".into(), "2".into()),
            (BOOK.into(), "59001,59002,59003,59007".into()),
            (DISCIPLINES.into(), "59101,59102".into()),
        ];
        run_phased_texts(&st, "Eightbits", "", &setup, &cases, &[]).await;
    });
}
