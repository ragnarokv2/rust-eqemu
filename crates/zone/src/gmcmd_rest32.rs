//! #reload (zone/gm_commands/reload.cpp and `WorldServer::ProcessReload`, upstream 1d9cb5c) for every
//! `ServerReload::Type`: the type table (names and slugs), the usage list of `Client::SendReloadCommandMessages`
//! and what each type reloads in this zone. The types the gmcmd_cmds.rs handler knows (rules, quests, logs and
//! the Rust-only spells, items and npctypes) are unchanged.
//!
//! Not ported: the "<type> reloaded for <zone>." emote to the GMs (`Zone::SendReloadMessage`), the client
//! removal packets of objects and traps. Types with no cache in this port (titles, DZ templates, data
//! buckets) are read from the database when used, so there is nothing to reload; `opcodes` are compiled
//! in and `perl_event_export_settings` has no Perl to feed. `blocked_spells` loads only while the zone
//! has none, as the C++ `Zone::LoadZoneBlockedSpells`.

use crate::Server;
use crate::gmcmd::Sep;

/// `ServerReload::Type` 1..=35 with `ServerReload::Name`
pub const RELOAD_TYPES: [(i32, &str); 35] = [
    (1, "AA Data"),
    (2, "Alternate Currencies"),
    (3, "Base Data"),
    (4, "Blocked Spells"),
    (5, "Commands"),
    (6, "Content Flags"),
    (7, "Data Buckets Cache"),
    (8, "Doors"),
    (9, "DZ Templates"),
    (10, "Factions"),
    (11, "Ground Spawns"),
    (12, "Level EXP Mods"),
    (13, "Logs"),
    (14, "Loot"),
    (15, "Maps"),
    (16, "Merchants"),
    (17, "NPC Emotes"),
    (18, "NPC Spells"),
    (19, "Objects"),
    (20, "Opcodes"),
    (21, "Perl Event Export Settings"),
    (22, "Quest"),
    (23, "Quests With Timer (Resets timer events)"),
    (24, "Rules"),
    (25, "Skill Caps"),
    (26, "Static Zone Data"),
    (27, "Tasks"),
    (28, "Titles"),
    (29, "Traps"),
    (30, "Variables"),
    (31, "Veteran Rewards"),
    (32, "World Repop"),
    (33, "World Repop Timers (Clear Respawn Timers)"),
    (34, "Zone Data"),
    (35, "Zone Points"),
];

/// `ServerReload::GetNameClean`: the name before the parenthesis, trimmed
fn name_clean(name: &str) -> &str {
    name.split('(').next().unwrap_or(name).trim()
}

/// `Strings::Slugify(name, "_")`: lower case, runs of other characters become one `_`
pub(crate) fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

impl Server {
    /// `Client::SendReloadCommandMessages` (the Silent saylinks are plain text)
    pub(crate) fn send_reload_command_messages(&mut self, id: u16) {
        let line = "------------------------------------------------";
        self.gm_msg(id, line);
        for (_, name) in RELOAD_TYPES {
            let s = slug(name_clean(name));
            self.gm_msg(
                id,
                &format!(
                    "Usage: [Local (#reload {s})] [Global (#reload {s} global)] #reload {s} - Reloads {name}"
                ),
            );
        }
        self.gm_msg(id, line);
    }

    /// The upstream path of `command_reload`: the argument is a type slug. False = no such type.
    pub(crate) async fn reload_by_slug(&mut self, id: u16, sep: &Sep) -> bool {
        let want = sep.a(1).to_lowercase();
        let Some((kind, name)) = RELOAD_TYPES
            .iter()
            .find(|(_, n)| slug(name_clean(n)) == want)
            .copied()
        else {
            return false;
        };
        let global = sep.a(2) == "global";
        let mut full = String::from("#reload");
        for i in 1..=sep.argnum {
            full.push(' ');
            full.push_str(&sep.a(i));
        }
        self.gm_msg(
            id,
            &format!(
                "Attempting to reload [{name}] {} from command [{full}]",
                if global { "globally" } else { "locally" }
            ),
        );
        if global {
            self.send_reload(kind, true);
        } else {
            for l in self.server_reload(kind, Some(id)).await {
                self.gm_msg(id, &l);
            }
        }
        true
    }

    /// `EntityList::SendAlternateAdvancementStats`: after the AA data reload, each client reloads its AAs
    /// against the new data and gets its AA window again. (`ReloadExpansionProfileSetting`: the expansion
    /// settings come from the rules, read where used.)
    pub(crate) async fn send_alternate_advancement_stats_all(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            let Some(c) = self.cl(id) else { continue };
            c.message(crate::inventory::chat_color::WHITE, "Reloading AA");
            let (mut pp, admin) = (c.pp.clone(), c.admin);
            let (state, _) = self
                .load_alternate_advancement(id, &mut pp, admin, None)
                .await;
            let Some(c) = self.entity.clients.get_mut(&id) else {
                continue;
            };
            c.pp.aa_array = pp.aa_array;
            c.aa = state;
            c.calc_bonuses(&self.combat_data, &self.rules);
            if let Some(c) = self.cl(id) {
                // SendClearPlayerAA
                c.queue(eq_rof2::ops::OP_ClearAA, vec![]);
            }
            self.send_aa_table(id);
            self.send_aa_stats(id);
            self.send_aa_points(id);
        }
    }

    /// `ProcessReload` for the types of this file; what to tell the GM
    pub(crate) async fn reload_type_rest(&mut self, kind: i32) -> Vec<String> {
        let done = |what: &str| vec![format!("{what} reloaded")];
        let kept = |what: &str| {
            vec![format!(
                "{what} not reloaded: the read failed (kept the running ones)"
            )]
        };
        // ServerReload::Commands needs no booted zone
        // A table that was never loaded is read at its first use: loading it here could only replace
        // nothing with the built-in levels.
        if kind == 5 {
            if self.gm_commands.loaded && !Box::pin(self.command_init()).await {
                return kept("Commands");
            }
            if self.rules.b("Bots:Enabled")
                && self.bot_commands.loaded
                && !Box::pin(self.bot_command_init()).await
            {
                return kept("Bot commands");
            }
            return done("Commands");
        }
        // ServerReload::ContentFlags needs no booted zone either
        if kind == 6 {
            if !Box::pin(self.reload_content_context()).await {
                return kept("Content Flags");
            }
            return done("Content Flags");
        }
        if self.zone.is_none() {
            return vec![];
        }
        match kind {
            2 => {
                if !self.load_alt_currencies().await {
                    return kept("Alternate Currencies");
                }
                done("Alternate Currencies")
            }
            12 => {
                if !self.load_level_exp_mods().await {
                    return kept("Level EXP Mods");
                }
                done("Level EXP Mods")
            }
            17 => {
                if !self.load_npc_emotes().await {
                    return kept("NPC Emotes");
                }
                done("NPC Emotes")
            }
            1 => {
                let fails = crate::db::query_fails();
                let aa = std::sync::Arc::new(crate::aa::AaData::load(&self.db).await);
                if crate::db::query_fails() != fails {
                    return kept("AA Data");
                }
                if let Some(z) = self.zone.as_mut() {
                    z.aa = aa;
                }
                self.send_alternate_advancement_stats_all().await;
                done("AA Data")
            }
            3 | 10 | 25 => {
                // base data, skill caps and the faction tables are one `CombatData` (ServerReload::Factions:
                // Zone::ClearNPCFactions + Zone::ReloadNPCFactions, Zone::ClearFactionAssociations +
                // Zone::ReloadFactionAssociations)
                if self.db.conn().await.is_err() {
                    return vec!["Not reloaded: no database connection".into()];
                }
                let mut d = crate::combat_data::CombatData::load(&self.db).await;
                d.formulas = self.rules.formulas.clone();
                self.combat_data = std::sync::Arc::new(d);
                self.content_gen += 1;
                done("Base data, skill caps and factions")
            }
            8 | 11 | 19 | 26 => {
                if !Box::pin(self.reload_static_data()).await {
                    return vec!["Not reloaded: no database connection".into()];
                }
                done("Static zone data")
            }
            14 => {
                self.reload_loot_tables().await;
                done("Loot")
            }
            15 => {
                self.reload_maps();
                done("Maps")
            }
            16 => {
                // EntityList::ReloadMerchants: the lists of the merchants standing in the zone
                let mut ids: Vec<u32> = self
                    .entity
                    .npcs
                    .values()
                    .map(|n| n.npc_type.merchanttype)
                    .filter(|&m| m != 0)
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                let mut failed = false;
                for m in ids {
                    failed |= !self.load_new_merchant_data(m).await;
                }
                if failed {
                    return kept("Merchants");
                }
                done("Merchants")
            }
            18 => {
                // ZoneDatabase::ClearNPCSpells, and the effect lists (the C++ keeps those until the zone process ends)
                let old = self
                    .zone
                    .as_mut()
                    .map(|z| std::mem::take(&mut z.spawns.spell_lists));
                // entity_list.GetNPCList: no bots or mercenaries, which have lists of their own
                let ids: Vec<u16> = self
                    .entity
                    .npcs
                    .iter()
                    .filter(|(_, n)| n.bot.is_none() && n.merc.is_none())
                    .map(|(id, _)| *id)
                    .collect();
                for id in ids {
                    let Some(mut n) = self.entity.npcs.remove(&id) else {
                        continue;
                    };
                    let before = (
                        n.spell_ai.take(),
                        std::mem::take(&mut n.spell_effects),
                        n.innate_procs,
                    );
                    // NPC::ReloadSpells
                    self.npc_add_spell_effects(&mut n).await;
                    self.npc_load_spell_list(&mut n).await;
                    let failed = self
                        .zone
                        .as_ref()
                        .is_some_and(|z| z.spawns.spell_lists.failed);
                    if failed {
                        (n.spell_ai, n.spell_effects, n.innate_procs) = before;
                    }
                    self.entity.npcs.insert(id, n);
                    if failed {
                        // Guard: the C++ leaves the NPCs without spells. This one, the rest and the next to spawn keep the old
                        // lists
                        if let (Some(z), Some(old)) = (self.zone.as_mut(), old) {
                            z.spawns.spell_lists = old;
                        }
                        return vec![
                            "NPC spells could not be read from the database: some or all NPCs keep the old ones, reload again"
                                .to_string(),
                        ];
                    }
                }
                done("NPC spells")
            }
            27 => {
                if !self.rules.b("TaskSystem:EnableTaskSystem") {
                    return vec![];
                }
                self.reload_all_tasks().await;
                done("Tasks")
            }
            29 => {
                // EntityList::UpdateAllTraps(true, true): every trap reads its row again (new rows wait for a boot)
                self.update_all_traps(true, true).await;
                done("Traps")
            }
            30 => {
                let fails = crate::db::query_fails();
                let vars = self.db.load_variables().await;
                if crate::db::query_fails() != fails {
                    return kept("Variables");
                }
                self.vars = vars;
                done("Variables")
            }
            32 | 33 => {
                let mut out = self.quests_reload();
                self.quest_flush_boxed().await;
                // entity_list.ClearAreas, after the reload there (worldserver.cpp:4671)
                self.quest_prox.areas.clear();
                self.zone_repop(kind == 33).await;
                out.push("Zone repopped".into());
                out
            }
            34 => {
                // ZoneStore::LoadZones + Zone::LoadZoneCFG
                if !self.reload_zone_store().await {
                    return vec![
                        "Zone data not reloaded: the load came back empty (kept the running one)"
                            .into(),
                    ];
                }
                self.apply_zone_cfg();
                done("Zone data")
            }
            35 => {
                let (short, version) = {
                    let z = self.zone.as_ref().unwrap();
                    (z.short_name.clone(), u32::from(z.instance_version))
                };
                let points = self.load_static_zone_points(&short, version).await;
                if let Some(z) = self.zone.as_mut() {
                    z.virtual_zone_point_list = points
                        .iter()
                        .filter(|p| p.is_virtual != 0)
                        .cloned()
                        .collect();
                    z.zone_point_list = crate::zone_boot::static_zone_point_list(&points);
                }
                done("Zone points")
            }
            // nothing cached, compiled in or without a counterpart here (see the file header)
            // Zone::LoadVeteranRewards: the cache is read again at the next claim window
            31 => {
                self.vet_rewards = None;
                done("Veteran Rewards")
            }
            _ => vec!["Nothing to reload for this type in this port".into()],
        }
    }

    /// `ZoneStore::LoadZones`. False: nothing came back, and the running table stays.
    async fn reload_zone_store(&mut self) -> bool {
        let fresh = crate::zone_store::ZoneStore::load(&self.db).await;
        if fresh.zones.is_empty() {
            return false;
        }
        self.store.zones = fresh.zones;
        true
    }

    /// `WorldContentService::SetExpansionContext()->ReloadContentFlags()`: the `default` rule set (which
    /// becomes the active one, as in the C++), the expansion, the flags, the static instances and the zone
    /// table. False: part of it could not be read.
    async fn reload_content_context(&mut self) -> bool {
        let fails = crate::db::query_fails();
        self.load_rules("default", true).await;
        let rules = crate::db::query_fails() == fails;
        if rules {
            self.content_changed();
        }
        self.content.set_expansion_context(&self.rules);
        let flags = self.content.reload_content_flags(&self.db).await;
        self.reload_zone_store().await && flags && rules
    }

    /// `Zone::LoadZoneCFG` from the zone table the process holds, by short name, else file name
    fn apply_zone_cfg(&mut self) {
        let Some(mut z) = self.zone.take() else {
            return;
        };
        let (short, file, version) = (
            z.short_name.clone(),
            z.file_name.clone(),
            z.instance_version,
        );
        if !z.load_zone_cfg(&self.store, &self.rules, &short, version) {
            z.load_zone_cfg(&self.store, &self.rules, &file, version);
        }
        self.zone = Some(z);
    }

    /// `Zone::ReloadMaps`
    fn reload_maps(&mut self) {
        let Some(z) = self.zone.as_mut() else { return };
        let Some(name) = z.map_name.clone() else {
            return;
        };
        let limits = eq_map::ZoneLimits {
            underworld: z.newzone_data.underworld,
            max_z: z.newzone_data.max_z,
            find_best_z_height_adjust: self.rules.i("Map:FindBestZHeightAdjust"),
        };
        let dir = self.cfg.maps_path();
        let (m, w, p) = crate::zone_npcs::load_geometry(
            &self.cfg.dir,
            &dir,
            &name,
            limits,
            self.rules.i("Pathing:MaxNavmeshNodes"),
        );
        z.spawns.map = m;
        z.spawns.water = w;
        z.spawns.pathing = p;
    }

    /// `Zone::ReloadStaticData`: zone points, traps, ground spawns, objects, doors, the zone config
    /// False: no database connection, and nothing was cleared.
    pub(crate) async fn reload_static_data(&mut self) -> bool {
        // doors and objects are cleared before they are read
        if self.db.conn().await.is_err() {
            return false;
        }
        let open: Vec<u16> = self.entity.objects.keys().copied().collect();
        for oid in open {
            self.close_object_user(oid).await;
        }
        self.entity.objects.clear();
        self.entity.doors.clear();
        self.reload_type_rest(35).await;
        self.load_traps().await;
        self.load_ground_spawns().await;
        self.load_zone_objects().await;
        self.load_zone_doors().await;
        self.respawn_all_doors();
        self.vet_rewards = None;
        self.load_alt_currencies().await;
        self.load_npc_emotes().await;
        self.apply_zone_cfg();
        Box::pin(self.reload_content_context()).await;
        true
    }

    /// `ReloadType::Tasks`: the clients' states are saved, the tasks are read again, the states are read again
    async fn reload_all_tasks(&mut self) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        // `Client::SaveTaskState` for each, through the save queue like every other task save: behind the
        // character's earlier saves (a direct write could be overwritten by an older one still queued) and
        // with the queue's retries; the queue is drained before the states are read back
        for &id in &ids {
            let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
                continue;
            };
            self.queue_task_state(id).await;
            if self.writer.flush(cid).await.is_err() {
                continue;
            }
            self.cancel_all_tasks(id);
        }
        let _ = self.load_tasks().await;
        for id in ids {
            let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
                continue;
            };
            let mut cts = crate::tasks::ClientTaskState::new();
            if self
                .tasks
                .load_client_state(&self.db, cid, &mut cts, true)
                .await
                .is_ok()
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                c.tasks = cts;
            }
            self.load_client_shared_completed_tasks(id).await;
            self.load_shared_task_state(id).await;
            if let Some(c) = self.entity.clients.get_mut(&id) {
                self.tasks.send_active_tasks_to_client(c);
                self.tasks.send_completed_tasks_to_client(c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gmcmd_rest::tests::{gm, run};

    /// `EntityList::SendAlternateAdvancementStats`: every client hears "Reloading AA" and gets its AA window
    /// cleared and sent again.
    #[tokio::test]
    async fn an_aa_reload_resends_each_clients_aa_window() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        s.cl(client).unwrap().outbox.clear();
        s.send_alternate_advancement_stats_all().await;
        let ops: Vec<_> = s
            .cl(client)
            .unwrap()
            .outbox
            .iter()
            .map(|(o, _)| *o)
            .collect();
        let at = |op| ops.iter().position(|o| *o == op);
        let clear = at(eq_rof2::ops::OP_ClearAA).expect("the clear");
        assert!(
            at(eq_rof2::ops::OP_AAExpUpdate).is_some_and(|i| i > clear),
            "{ops:?}"
        );
        assert!(
            s.cl(client)
                .unwrap()
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("Reloading AA"))
        );
    }

    #[test]
    fn slugs_follow_slugify_of_the_clean_name() {
        let s: Vec<String> = RELOAD_TYPES
            .iter()
            .map(|(_, n)| slug(name_clean(n)))
            .collect();
        assert_eq!(s[0], "aa_data");
        assert_eq!(s[8], "dz_templates");
        assert_eq!(s[20], "perl_event_export_settings");
        assert_eq!(s[22], "quests_with_timer");
        assert_eq!(s[32], "world_repop_timers");
        assert_eq!(s[33], "zone_data");
    }

    #[tokio::test]
    async fn reload_lists_the_types_and_reloads_one_locally() {
        let (mut s, a, _) = gm();
        let l = run(&mut s, a, "#reload").await;
        assert_eq!(l.len(), 37, "{l:?}");
        assert_eq!(
            l[1],
            "Usage: [Local (#reload aa_data)] [Global (#reload aa_data global)] #reload aa_data - Reloads AA Data"
        );
        let l = run(&mut s, a, "#reload variables").await;
        assert_eq!(
            l[0],
            "Attempting to reload [Variables] locally from command [#reload variables]"
        );
        // no database in this server
        assert_eq!(
            l[1],
            "Variables not reloaded: the read failed (kept the running ones)"
        );
        let l = run(&mut s, a, "#reload perl_event_export_settings").await;
        assert_eq!(l[1], "Nothing to reload for this type in this port");
        // the cached veteran rewards are dropped, to be read again (before, they were kept for good)
        s.vet_rewards = Some(vec![]);
        let l = run(&mut s, a, "#reload veteran_rewards").await;
        assert_eq!(l[1], "Veteran Rewards reloaded");
        assert!(s.vet_rewards.is_none());
        // the Rust-only `npctypes` reloads the NPC types, it does not queue the items load
        let l = run(&mut s, a, "#reload items").await;
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!(s.reload_jobs.len(), 1);
        let l = run(&mut s, a, "#reload npctypes").await;
        assert_eq!(l[0], "Attempting to reload [npctypes] locally");
        assert_eq!(s.reload_jobs.len(), 1, "no second items job: {l:?}");
    }

    #[tokio::test]
    async fn a_reload_reads_emotes_level_mods_and_currencies_again() {
        let tables = [
            ("npc_emotes", "1=0"),
            ("level_exp_mods", "1=0"),
            ("alternate_currency", "1=0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            db.raw(&format!(
                "INSERT INTO {} (emoteid, event_, type, text) VALUES (1, 2, 0, 'hi')",
                db.t("npc_emotes")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (level, exp_mod, aa_exp_mod) VALUES (5, 2, 1)",
                db.t("level_exp_mods")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (id, item_id) VALUES (7, 9)",
                db.t("alternate_currency")
            ))
            .await;
            s.alt_currency_list = Some(vec![(1, 2)]);
            for kind in [17, 12, 2] {
                s.reload_type_rest(kind).await;
            }
            let z = s.zone.as_ref().unwrap();
            assert_eq!(z.spawns.npc_emotes.len(), 1);
            assert_eq!(z.level_exp_mod.get(&5), Some(&(2.0, 1.0)));
            assert_eq!(s.alt_currency_list, Some(vec![(7, 9)]));
        })
        .await;
    }

    #[tokio::test]
    async fn a_merchant_reload_replaces_the_lists_of_standing_merchants() {
        crate::itest::with_scratch(&[("merchantlist", "1=0")], |db| async move {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let t = crate::npc_types::NpcType {
                merchanttype: 77,
                ..Default::default()
            };
            s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(t),
                0,
                [0.0; 4],
                None,
            ));
            let row = |item: u32| {
                format!(
                    "INSERT INTO {} (merchantid, slot, item) VALUES (77, 1, {item})",
                    db.t("merchantlist")
                )
            };
            db.raw(&row(1001)).await;
            s.reload_type_rest(16).await;
            db.raw(&format!("DELETE FROM {}", db.t("merchantlist")))
                .await;
            db.raw(&row(1002)).await;
            s.reload_type_rest(16).await;
            let items: Vec<_> = s.merchants.permanent[&77].iter().map(|m| m.item).collect();
            assert_eq!(items, vec![1002]);
            // an empty answer and a failed one keep the list
            let items = |s: &crate::Server| s.merchants.permanent[&77].len();
            db.raw(&format!("DELETE FROM {}", db.t("merchantlist")))
                .await;
            s.reload_type_rest(16).await;
            assert_eq!(items(&s), 1);
            s.db = crate::itest::dead_db();
            s.reload_type_rest(16).await;
            assert_eq!(items(&s), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn a_zone_data_reload_reads_the_zone_table_again() {
        crate::itest::with_scratch(
            &[("zone", "zoneidnumber = 2 AND version = 0")],
            |db| async move {
                let (mut s, _) =
                    crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
                s.zone = Some(crate::zone::Zone::new(
                    &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
                ));
                db.raw(&format!("UPDATE {} SET safe_x = 4321", db.t("zone")))
                    .await;
                s.reload_type_rest(34).await;
                assert_eq!(s.zone.as_ref().unwrap().safe_points[0], 4321.0);
            },
        )
        .await;
    }

    /// A read that fails keeps what the zone runs with.
    #[tokio::test]
    async fn a_failed_reload_keeps_the_old_data() {
        let (mut s, _, _) = gm();
        s.command_init().await;
        // a level that is not the built-in one, as command_settings would set it
        s.gm_commands.set_status_for_test("repop", 250);
        let z = s.zone.as_mut().unwrap();
        z.level_exp_mod.insert(5, (2.0, 1.0));
        z.spawns.npc_emotes.push(crate::npc_emotes::NpcEmote {
            emoteid: 1,
            event: 2,
            typ: 0,
            text: "hi".into(),
        });
        for kind in [5, 12, 17] {
            let said = s.reload_type_rest(kind).await;
            assert!(said[0].contains("not reloaded"), "{said:?}");
        }
        assert_eq!(s.gm_commands.status_of("repop"), Some(250));
        let z = s.zone.as_ref().unwrap();
        assert_eq!(z.level_exp_mod.len(), 1);
        assert_eq!(z.spawns.npc_emotes.len(), 1);
    }

    /// A sleeping zone process reloads its commands too (ServerReload::Commands needs no booted zone),
    /// bot commands with them.
    #[tokio::test]
    async fn a_commands_reload_reaches_a_sleeping_zone_and_the_bot_commands() {
        let tables = [("command_settings", "1=0"), ("command_subsettings", "1=0")];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.rules.set("Bots:Enabled", "true");
            // the PEQ dump has no bot tables
            let bots = db.t("bot_command_settings");
            db.raw(&format!("DROP TABLE IF EXISTS {bots}")).await;
            db.raw(&format!(
                "CREATE TABLE {bots} (bot_command varchar(128) PRIMARY KEY, access int NOT NULL, aliases varchar(256) NOT NULL DEFAULT '')"
            ))
            .await;
            s.command_init().await;
            s.bot_command_init().await;
            s.bot_commands.attack_flags.insert(3, (vec![9], 1));
            s.bot_commands.owner_opts.insert((9, 1), true);
            db.raw(&format!(
                "UPDATE {} SET access = 250 WHERE command = 'repop'",
                db.t("command_settings")
            ))
            .await;
            db.raw(&format!(
                "UPDATE {} SET access = 77 WHERE bot_command = 'follow'",
                db.t("bot_command_settings")
            ))
            .await;
            assert!(s.zone.is_none());
            s.server_reload(5, None).await;
            assert_eq!(s.gm_commands.status_of("repop"), Some(250));
            assert_eq!(s.bot_commands.access_of("follow"), Some(77));
            assert_eq!(s.bot_commands.attack_flags.len(), 1);
            assert_eq!(s.bot_commands.owner_opts.len(), 1);
            db.raw(&format!("DROP TABLE {bots}")).await;
        })
        .await;
    }

    /// `Zone::Init` reads the currencies and veteran rewards again, so a zone that sleeps forgets them.
    #[tokio::test]
    async fn a_zone_that_sleeps_forgets_currencies_and_veteran_rewards() {
        let (mut s, _, _) = gm();
        s.alt_currency_list = Some(vec![(1, 2)]);
        s.vet_rewards = Some(vec![]);
        s.reset_zone_state();
        assert!(s.alt_currency_list.is_none() && s.vet_rewards.is_none());
    }

    /// The tables load at first use: a reload before that leaves them to it, and a failed one installs nothing.
    #[tokio::test]
    async fn a_failed_reload_of_unloaded_commands_installs_nothing() {
        let (mut s, _, _) = gm();
        s.rules.set("Bots:Enabled", "true");
        s.reload_type_rest(5).await;
        assert!(!s.gm_commands.loaded && !s.bot_commands.loaded);
        // bot commands that never found their table do not report success either
        s.bot_commands.loaded = true;
        let said = s.reload_type_rest(5).await;
        assert!(said[0].contains("not reloaded"), "{said:?}");
    }

    #[tokio::test]
    async fn a_failed_content_flag_or_merchant_reload_says_so() {
        let (mut s, _, _) = gm();
        let t = crate::npc_types::NpcType {
            merchanttype: 77,
            ..Default::default()
        };
        s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(t),
            0,
            [0.0; 4],
            None,
        ));
        for kind in [6, 16] {
            let said = s.reload_type_rest(kind).await;
            assert!(said[0].contains("not reloaded"), "{kind}: {said:?}");
        }
    }

    /// Static zone data, AA data and variables that cannot be read are not replaced by nothing.
    #[tokio::test]
    async fn a_reload_without_a_database_clears_nothing() {
        let (mut s, _, _) = gm();
        s.vars.insert("a".into(), "1".into());
        s.entity
            .doors
            .insert(900, crate::doors::Door::new(Default::default()));
        for kind in [26, 1, 30] {
            let said = s.reload_type_rest(kind).await;
            assert!(
                said[0].to_lowercase().contains("not reloaded"),
                "{kind}: {said:?}"
            );
        }
        assert_eq!(s.vars.len(), 1);
        assert_eq!(s.entity.doors.len(), 1);
        s.veteran_rewards().await;
        assert!(s.vet_rewards.is_none(), "a failed read is not cached");
    }

    /// `SetExpansionContext()->ReloadContentFlags()`: the default rules, the expansion, the flags and the
    /// zone table, in a sleeping zone too.
    #[tokio::test]
    async fn a_content_flags_reload_is_the_whole_content_context() {
        let tables = [
            ("content_flags", "1=0"),
            ("instance_list", "1=0"),
            ("zone", "zoneidnumber = 2 AND version = 0"),
            ("rule_sets", "1=0"),
            ("rule_values", "1=0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            for q in [
                format!(
                    "INSERT INTO {} (ruleset_id, name) VALUES (1, 'default')",
                    db.t("rule_sets")
                ),
                format!(
                    "INSERT INTO {} (ruleset_id, rule_name, rule_value, notes) VALUES \
                     (1, 'Expansion:CurrentExpansion', '3', '')",
                    db.t("rule_values")
                ),
                format!(
                    "INSERT INTO {} (flag_name, enabled) VALUES ('x', 1)",
                    db.t("content_flags")
                ),
            ] {
                db.raw(&q).await;
            }
            assert!(s.zone.is_none());
            s.server_reload(6, None).await;
            assert_eq!(s.content.current_expansion, 3);
            assert_eq!(s.content.content_flags.len(), 1);
            assert_eq!(s.store.zones.len(), 1);
        })
        .await;
    }

    #[tokio::test]
    async fn a_rules_reload_that_reads_nothing_says_the_rules_were_kept() {
        let (mut s, _, _) = gm();
        let said = s.server_reload(crate::hot_reload::kind::RULES, None).await;
        assert!(said[0].contains("not reloaded"), "{said:?}");
    }
}
