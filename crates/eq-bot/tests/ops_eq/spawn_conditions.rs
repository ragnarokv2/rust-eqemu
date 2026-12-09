//! `eq.spawn_condition` / `eq.get_spawn_condition` against `QuestManager::spawn_condition` (zone/questmgr.cpp:
//! the zone's `SpawnConditionManager`: a seeded condition of the zone reads its seeded value, takes the new one
//! and an unknown condition reads 0), and `eq.enable_spawn2` / `eq.disable_spawn2`
//! (`ZoneDatabase::UpdateSpawn2Status`: a `spawn2_disabled` row per spawn point, `disabled` 1 or 0). Runs a real
//! stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;
use mysql_async::prelude::Queryable;

#[test]
fn spawn_conditions_and_spawn_point_status() {
    let tweaks = vec![
        "INSERT INTO {p}spawn_conditions (zone, id, value, onchange, name) VALUES ('qcat', 9001, 1, 0, 'Oe condition')".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let setup = [
            "eq.set_data('oe:before', tostring(eq.get_spawn_condition('qcat', 0, 9001)))",
            "eq.spawn_condition('qcat', 0, 9001, 3)",
            "eq.disable_spawn2(9901)",
            "eq.enable_spawn2(9902)",
            "eq.disable_spawn2(9902)",
            "eq.enable_spawn2(9902)",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_data('oe:before')", "1"),
            ("eq.get_spawn_condition('qcat', 0, 9001)", "3"),
            ("eq.get_spawn_condition('qcat', 0, 9999)", "0"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Condone", "", &setup, &cases).await;
        let rows: Vec<(i64, i64)> = st
            .conn()
            .await
            .query(format!(
                "SELECT spawn2_id, disabled FROM {p}spawn2_disabled ORDER BY spawn2_id"
            ))
            .await
            .unwrap();
        assert_eq!(rows, vec![(9901, 1), (9902, 0)]);
    });
}
