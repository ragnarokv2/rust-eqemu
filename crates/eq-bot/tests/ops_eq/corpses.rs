//! `eq.summon_buried_player_corpse` and `eq.bury_player_corpse` (`QuestManager::summonburiedplayercorpse` /
//! `buryplayercorpse`, zone/questmgr.cpp) on the connecting character: a buried corpse of this zone is
//! unburied and put in the world, and burying takes the character's first corpse (lowest id) out of the world with
//! `is_buried` 1 (the corpses died minutes ago: an old one decays and is buried at zone start) and answers true, false for a character with none. The character is the first of the scratch
//! tables (id 1), so the corpse rows are seeded before the zone starts. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;
use mysql_async::prelude::Queryable;

fn corpse(id: u32, buried: u32, died: u32) -> String {
    format!(
        "INSERT INTO {{p}}character_corpses (id, charid, charname, zone_id, instance_id, x, y, z, is_buried, time_of_death) \
         SELECT {id}, 1, 'Corpseone', zoneidnumber, 0, 0, 0, 0, {buried}, DATE_SUB({}, INTERVAL {died} MINUTE) FROM {{p}}zone WHERE short_name = 'qcat' LIMIT 1",
        eq_clock::sql_now()
    )
}

/// The rows after the zone's writer has saved them (a moment after the calls)
async fn rows_when(st: &Stack, want: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    let p = st.prefix.clone();
    let mut rows = Vec::new();
    for _ in 0..30 {
        rows = st
            .conn()
            .await
            .query(format!(
                "SELECT id, is_buried FROM {p}character_corpses ORDER BY id"
            ))
            .await
            .unwrap();
        if rows == want {
            break;
        }
        eq_bot::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    rows
}

#[test]
fn summon_a_buried_player_corpse() {
    let tweaks = vec![corpse(91101, 0, 20), corpse(91102, 1, 10)];
    run_with(tweaks, |st| async move {
        let setup = [
            "local x, y, z = e.self:GetX(), e.self:GetY(), e.self:GetZ()",
            "eq.set_data('oe:cid', tostring(e.self:CharacterID()))",
            "eq.set_data('oe:before', tostring(#eq.get_entity_list():GetCorpseList().entries))",
            "eq.summon_buried_player_corpse(1, x + 5, y, z, 0)",
        ];
        let cases: Vec<(String, String)> = [
            // the character is the first of the scratch tables
            ("eq.get_data('oe:cid')", "1"),
            // the unburied corpse is in the world from the start
            ("eq.get_data('oe:before')", "1"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Corpseone", "", &setup, &cases).await;
        assert_eq!(
            rows_when(&st, vec![(91101, 0), (91102, 0)]).await,
            vec![(91101, 0), (91102, 0)]
        );
    });
}

#[test]
fn bury_the_first_player_corpse() {
    let tweaks = vec![corpse(91101, 0, 20), corpse(91102, 0, 10)];
    run_with(tweaks, |st| async move {
        let setup = [
            "eq.set_data('oe:before', tostring(#eq.get_entity_list():GetCorpseList().entries))",
            "eq.set_data('oe:bury0', tostring(eq.bury_player_corpse(987654)))",
            "eq.set_data('oe:bury1', tostring(eq.bury_player_corpse(1)))",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_data('oe:before')", "2"),
            ("eq.get_data('oe:bury0')", "false"),
            ("eq.get_data('oe:bury1')", "true"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Corpsetwo", "", &setup, &cases).await;
        assert_eq!(
            rows_when(&st, vec![(91101, 1), (91102, 0)]).await,
            vec![(91101, 1), (91102, 0)]
        );
    });
}
