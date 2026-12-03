//! zone/cli/tests/cli_zone_state.cpp: `rust-zone tests:zone-state`. Boots a shell zone (soldungb, as the
//! C++) and checks the save / restore / clear cycle against the real database, exiting 1 at the first
//! failure. It writes that zone's `zone_state_spawns` rows (and a zone variable), so run it only on a
//! test server. Not ported: the seeded loot table, the respawn timer roll forward and the kill-10 steps
//! (the zone has no clock to roll; `itest_zone_state.rs` covers the loot, corpse and dynamic NPC cases).

use eq_db_repos::tables::zone_state_spawns::ZoneStateSpawns;

use crate::Server;

/// RunTest: prints the PASSED line, or the failure and false.
fn run_test(name: &str, ok: bool) -> bool {
    if ok {
        println!("[PASSED] {name}");
    } else {
        eprintln!("[FAILED] {name}");
    }
    ok
}

impl Server {
    async fn state_spawns(&self, zone_id: u32) -> Vec<ZoneStateSpawns> {
        let Ok(mut c) = self.db.conn().await else {
            return vec![];
        };
        self.db
            .repo::<ZoneStateSpawns>()
            .get_where(&mut c, &format!("zone_id = {zone_id} and instance_id = 0"))
            .await
            .unwrap_or_default()
    }

    /// SetupStateZone: boots the zone as a shell.
    async fn state_zone_up(&mut self, zone_id: u32) -> bool {
        self.zone_bootup(zone_id, 0, false).await
    }

    /// `tests:zone-state`: 0 when every check passes.
    pub async fn cli_test_zone_state(&mut self, zone: &str) -> i32 {
        let zone_id = self.store.zone_id(zone);
        if zone_id == 0 || !self.rules.b("Zone:StateSavingOnShutdown") {
            eprintln!("zone [{zone}] unknown, or Zone:StateSavingOnShutdown is off");
            return 1;
        }
        self.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
        if self.zone.is_some() {
            self.zone_shutdown(true).await;
        }
        self.clear_zone_state(zone_id, 0).await;
        if !self.state_zone_up(zone_id).await {
            eprintln!("zone [{zone}] did not boot");
            return 1;
        }
        self.zone_repop(true).await;
        let mut ok = run_test(
            "Spawns > Ensure no state spawns exist before shutdown",
            self.state_spawns(zone_id).await.is_empty(),
        );
        // a zone variable and a variable on a spawned NPC travel with the state
        if let Some(z) = self.zone.as_mut() {
            z.spawns.save_state = true;
        }
        self.quest_prox
            .zone_vars
            .insert("test_variable".into(), "test_value".into());
        // a repop leaves the old NPCs in the list (depopping) until the next tick
        let npcs_before = self.entity.npcs.values().filter(|n| !n.p_depop).count();
        self.zone_shutdown(true).await;
        let rows = self.state_spawns(zone_id).await;
        ok &= run_test(
            &format!(
                "Spawns > State exists after shutdown, entries ({})",
                rows.len()
            ),
            !rows.is_empty(),
        );
        ok &= run_test(
            "Zone variables > saved in the zone row",
            rows.iter()
                .any(|r| r.is_zone == 1 && r.entity_variables.contains("test_value")),
        );
        if !self.state_zone_up(zone_id).await {
            return 1;
        }
        let rows = self.state_spawns(zone_id).await;
        ok &= run_test(
            &format!(
                "Spawns > State exists after bootup, entries ({})",
                rows.len()
            ),
            !rows.is_empty(),
        );
        ok &= run_test(
            "Zone variables > restored",
            self.quest_prox
                .zone_vars
                .get("test_variable")
                .map(String::as_str)
                == Some("test_value"),
        );
        let missing = rows
            .iter()
            .filter(|r| r.spawn2_id > 0 && r.is_corpse == 0 && r.npc_id > 0)
            .filter(|r| {
                !self
                    .entity
                    .npcs
                    .values()
                    .any(|n| n.spawn2_id == r.spawn2_id && n.npc_type.npc_id == r.npc_id)
            })
            .count();
        ok &= run_test(
            &format!(
                "Spawns > All state spawns (Spawn2) exist in entity list, missing [{missing}]"
            ),
            missing == 0,
        );
        ok &= run_test(
            &format!(
                "Spawns > Same count of NPCs before and after, [{npcs_before}] [{}]",
                self.entity.npcs.len()
            ),
            self.entity.npcs.len() == npcs_before,
        );
        // a repop clears the state
        self.zone_repop(true).await;
        ok &= run_test(
            "Spawns > Repop clears the state",
            self.state_spawns(zone_id).await.is_empty(),
        );
        self.quest_prox.zone_vars.clear();
        if let Some(z) = self.zone.as_mut() {
            z.spawns.save_state = false;
        }
        self.zone_shutdown(true).await;
        self.clear_zone_state(zone_id, 0).await;
        i32::from(!ok)
    }
}
