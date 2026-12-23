//! Hot reload (a Rust-only improvement; nothing runs unless a GM command, a world reload request or
//! the opt-in script watcher asks). What reloads and what needs a restart: PORTING_STATUS.md,
//! "Hot reload".

use crate::{Server, log};

/// `ServerReload::Type` (common/server_reload_types.h): the values this zone acts on.
pub mod kind {
    /// `ServerReload::Type::Logs`
    pub const BLOCKED_SPELLS: i32 = 4;
    pub const LOGS: i32 = 13;
    pub const QUESTS: i32 = 22;
    pub const QUESTS_TIMER_RESET: i32 = 23;
    pub const RULES: i32 = 24;
    /// Rust-only types (above upstream's `Max`; a C++ zone ignores them)
    pub const SPELLS: i32 = 100;
    pub const ITEMS: i32 = 101;
    pub const NPC_TYPES: i32 = 102;
}

/// A content load running off the zone loop; the result is applied between two ticks.
pub struct ReloadJob {
    kind: i32,
    gm: Option<u16>,
    rx: tokio::sync::oneshot::Receiver<Loaded>,
}

enum Loaded {
    Spells(crate::zonedb::Spells),
    Items(Result<Vec<eq_db_repos::tables::items::Items>, String>),
}

/// `ServerReload::Request` (24 bytes) for `kind`; `zone_server_id` 0 = every zone.
pub fn request(kind: i32, zone_server_id: u32) -> Vec<u8> {
    let mut b = vec![0u8; 24];
    b[..4].copy_from_slice(&kind.to_le_bytes());
    b[20..24].copy_from_slice(&zone_server_id.to_le_bytes());
    b
}

impl Server {
    /// `WorldServer::SendReload(type, is_global)`: world answers the zone(s) with a reload request.
    pub fn send_reload(&mut self, kind: i32, global: bool) {
        let zsid = match (&self.zone, global) {
            (Some(z), false) => z.zone_server_id,
            _ => 0,
        };
        self.world.send(
            crate::servertalk::OP_SERVER_RELOAD_REQUEST,
            &request(kind, zsid),
        );
    }

    /// A new generation of content is live: the script thread and the formulas follow.
    pub(crate) fn content_changed(&mut self) {
        self.content_gen += 1;
        std::sync::Arc::make_mut(&mut self.combat_data).formulas = self.rules.formulas.clone();
        if let Some(q) = &self.quests {
            q.set_content(self.quest_rules(), self.spells.valid());
        }
    }

    /// `WorldServer::ProcessReload` for the types this port can reload live. Returns what to tell a GM
    /// now; spells and items load off the loop and answer `gm` when they are applied.
    pub async fn server_reload(&mut self, kind: i32, gm: Option<u16>) -> Vec<String> {
        match kind {
            kind::SPELLS | kind::ITEMS => {
                let db = self.db.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                if kind == kind::SPELLS {
                    tokio::spawn(async move {
                        let _ = tx.send(Loaded::Spells(crate::zonedb::Spells::load(&db).await));
                    });
                } else {
                    let ids = self.items.source.cached_ids();
                    tokio::spawn(async move {
                        let r = crate::item_data::item_rows(&db, ids)
                            .await
                            .map_err(|e| e.to_string());
                        let _ = tx.send(Loaded::Items(r));
                    });
                }
                self.reload_jobs.push(ReloadJob { kind, gm, rx });
                vec!["Loading in the background; the swap happens between two ticks".into()]
            }
            kind::QUESTS | kind::QUESTS_TIMER_RESET => {
                let reset = kind == kind::QUESTS_TIMER_RESET;
                let t = std::time::Instant::now();
                // entity_list.ClearAreas (worldserver.cpp:4643)
                self.quest_prox.areas.clear();
                let errs = self.quests_load(reset);
                self.quest_flush_boxed().await;
                let mut out = vec![format!(
                    "Quests reloaded in {} ms, {} load error(s)",
                    t.elapsed().as_millis(),
                    errs.len()
                )];
                out.extend(errs.into_iter().take(5));
                out
            }
            kind::NPC_TYPES => self.reload_npc_types().await,
            kind::BLOCKED_SPELLS => {
                // Zone::LoadZoneBlockedSpells (it loads only while the zone has none)
                self.load_zone_blocked_spells().await;
                vec![]
            }
            kind::LOGS => {
                // LogSys::LoadLogDatabaseSettings
                let ok = match self.db.conn().await {
                    Ok(mut c) => eq_log::instance().reload(&mut c).await.is_ok(),
                    Err(_) => false,
                };
                vec![format!(
                    "Log settings reloaded{}",
                    if ok { "" } else { " with errors, see the log" }
                )]
            }
            kind::RULES => {
                // the zone's active set (over `default`), not `default` alone
                let set = self.rules.active_name.clone();
                let fails = crate::db::query_fails();
                let ok = self.load_rules(&set, true).await;
                // everything is read before anything is applied
                if crate::db::query_fails() != fails {
                    return vec![
                        "Rules not reloaded: the read failed (kept the running ones)".into(),
                    ];
                }
                // also without success: `default` may have been applied before the set was found empty
                self.content_changed();
                vec![format!(
                    "Rules reloaded{} (content generation {})",
                    if ok { "" } else { " with errors, see the log" },
                    self.content_gen
                )]
            }
            _ => Box::pin(self.reload_type_rest(kind)).await,
        }
    }

    /// Class C: the zone's `npc_types` rows are read again. A changed type is used from the next spawn
    /// on; NPCs that are standing keep the data they spawned with (depop them or `#repop`).
    async fn reload_npc_types(&mut self) -> Vec<String> {
        if self.zone.is_none() {
            return vec![];
        }
        let (short, _) = self.here();
        let version = self.content_version();
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let mut fresh = crate::npc_types::NpcTable::new();
        self.db
            .load_npc_types_data(&mut fresh, 0, Some((&short, version)), disable_last)
            .await;
        let Some(z) = self.zone.as_mut() else {
            return vec![];
        };
        if fresh.is_empty() {
            return vec![
                "NPC types not reloaded: the load came back empty (kept the running ones)".into(),
            ];
        }
        let table = &mut z.spawns.npctable;
        let (mut changed, mut added) = (0, 0);
        for (id, t) in fresh {
            match table.insert(id, t.clone()) {
                Some(old) if *old == *t => {}
                Some(_) => changed += 1,
                None => added += 1,
            }
        }
        if changed + added > 0 {
            self.content_gen += 1;
        }
        vec![format!(
            "NPC types reloaded: {changed} changed, {added} new; standing NPCs keep their data until they respawn"
        )]
    }

    /// Applies the finished background loads (called once per tick). A load that failed or came back
    /// empty keeps the running data.
    pub fn poll_reload_jobs(&mut self) {
        let mut i = 0;
        while i < self.reload_jobs.len() {
            let r = self.reload_jobs[i].rx.try_recv();
            if matches!(r, Err(tokio::sync::oneshot::error::TryRecvError::Empty)) {
                i += 1;
                continue;
            }
            let job = self.reload_jobs.remove(i);
            let msg = match r {
                Ok(Loaded::Spells(new)) => self.apply_spells(new),
                Ok(Loaded::Items(Ok(rows))) => self.apply_items(&rows),
                Ok(Loaded::Items(Err(e))) => format!("Items not reloaded: {e}"),
                Err(_) => "Reload was dropped".to_string(),
            };
            log!(Info, "[hot reload] type {}: {msg}", job.kind);
            if let Some(gm) = job.gm {
                self.gm_msg(gm, &msg);
            }
        }
    }

    fn apply_spells(&mut self, new: crate::zonedb::Spells) -> String {
        if new.records == 0 {
            return "Spells not reloaded: the load came back empty (kept the running spells)"
                .into();
        }
        if new.failed_reads != 0 {
            return format!(
                "Spells not reloaded: {} reads failed (kept the running spells)",
                new.failed_reads
            );
        }
        let (old, now) = (self.spells.records, new.records);
        self.spells = new;
        self.content_changed();
        format!(
            "Spells reloaded ({old} -> {now} records, content generation {})",
            self.content_gen
        )
    }

    fn apply_items(&mut self, rows: &[eq_db_repos::tables::items::Items]) -> String {
        let changed = self.items.source.refresh(rows, &self.rules);
        if changed.is_empty() {
            return format!("Items reloaded: {} read, none changed", rows.len());
        }
        let mut resend: Vec<(u16, i16)> = vec![];
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for id in ids {
            let Some(c) = self.entity.clients.get_mut(&id) else {
                continue;
            };
            let src = &*self.items.source;
            let mut hit = false;
            let inv = &mut c.items.inv;
            for map in [&mut inv.worn, &mut inv.inv] {
                for (slot, inst) in map.iter_mut() {
                    if repoint(inst, src, &changed) {
                        hit = true;
                        resend.push((id, *slot));
                    }
                }
            }
            for map in [&mut inv.bank, &mut inv.shbank, &mut inv.trade] {
                for inst in map.values_mut() {
                    hit |= repoint(inst, src, &changed);
                }
            }
            for inst in inv.cursor.iter_mut() {
                hit |= repoint(inst, src, &changed);
            }
            for (_, inst) in c.bonus_items.iter_mut() {
                hit |= repoint(inst, src, &changed);
            }
            if hit {
                c.calc_bonuses(&self.combat_data, &self.rules);
            }
        }
        for (id, slot) in &resend {
            let inst = self.cl(*id).and_then(|c| c.items.inv.get(*slot).cloned());
            if let Some(i) = inst {
                self.send_item_packet(*id, *slot, &i, crate::inventory::packet_type::TRADE);
            }
        }
        self.content_gen += 1;
        format!(
            "Items reloaded: {} changed, {} item(s) resent (content generation {})",
            changed.len(),
            resend.len(),
            self.content_gen
        )
    }
}

/// Points an item (and what is inside it) at the reloaded data; true when it did.
fn repoint(
    inst: &mut crate::item_instance::ItemInstance,
    src: &dyn crate::item_data::ItemSource,
    changed: &[u32],
) -> bool {
    let mut hit = false;
    let id = { inst.item.ID };
    if changed.contains(&id)
        && let Some(n) = src.get_item(id)
    {
        // an item that scales keeps the database row in `unscaled` and shows its scaled copy in `item` (item_instance.cpp:952-1040):
        // the new row is scaled again by the experience it has. The new row's charm file decides, as in `create_base`
        // (`m_scaling` is set only for a charm file, item_instance.cpp:940-944)
        let was_charm = inst.unscaled_item().CharmFileID != 0;
        if n.CharmFileID != 0 {
            inst.scaling |= !was_charm;
            inst.unscaled = Some(n);
            inst.scale_item();
        } else if was_charm {
            inst.scaling = false;
            inst.unscaled = None;
            inst.item = n;
        } else if inst.unscaled.is_some() {
            // a plain item that a quest scaled (SetScaling, SendItemScale) stays scaled
            inst.unscaled = Some(n);
            inst.scale_item();
        } else {
            inst.item = n;
        }
        hit = true;
    }
    for c in inst.contents.values_mut() {
        hit |= repoint(c, src, changed);
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item_data::{DbItems, ItemDataExt, ItemSource};
    use crate::item_instance::ItemInstance;
    use eq_db_repos::tables::items::Items;

    fn row(id: i32, name: &str) -> Items {
        Items {
            id,
            Name: name.into(),
            ..Items::default()
        }
    }

    #[test]
    fn the_item_source_reports_only_rows_that_changed() {
        let rules = crate::rules::Rules::default();
        let mut src = DbItems::default();
        src.absorb(&[row(5, "Rusty Sword"), row(6, "Cloak")], &rules);
        assert_eq!(src.cached_ids().len(), 2);
        let changed = src.refresh(&[row(5, "Rusty Sword"), row(6, "Fine Cloak")], &rules);
        assert_eq!(changed, vec![6]);
        assert_eq!(src.get_item(6).unwrap().name(), "Fine Cloak");
        // a row that is not held is not added by a refresh of the cached ids' rows
        assert!(src.refresh(&[row(5, "Rusty Sword")], &rules).is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_reloaded_item_is_repointed_and_resent_to_its_owner() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let rules = s.rules.clone();
        s.items.source.absorb(&[row(5, "Rusty Sword")], &rules);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let id = s.entity.add_client(c);
        let old = s.items.source.get_item(5).unwrap();
        let inst = ItemInstance::new(old, 0, &mut s.items.serials);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .inv
            .insert(23, inst);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        let msg = s.apply_items(&[row(5, "Keen Sword")]);
        assert!(msg.contains("1 changed, 1 item(s) resent"), "{msg}");
        let c = &s.entity.clients[&id];
        assert_eq!(c.items.inv.inv[&23].item.name(), "Keen Sword");
        assert!(
            c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ItemPacket)
        );
        assert_eq!(s.content_gen, 1);
        // unchanged rows change nothing
        assert!(
            s.apply_items(&[row(5, "Keen Sword")])
                .contains("none changed")
        );
        assert_eq!(s.content_gen, 1);
    }

    /// An item a fork only counts bonuses from (`Client::bonus_items`) takes the reloaded
    /// row too. Before, it kept the old stats until the owner zoned.
    #[tokio::test(flavor = "current_thread")]
    async fn a_reload_repoints_the_bonus_items() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let rules = s.rules.clone();
        s.items.source.absorb(&[row(5, "Rusty Shield")], &rules);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let old = s.items.source.get_item(5).unwrap();
        c.bonus_items
            .push((14, ItemInstance::new(old, 0, &mut s.items.serials)));
        let id = s.entity.add_client(c);
        s.apply_items(&[row(5, "Keen Shield")]);
        assert_eq!(
            s.entity.clients[&id].bonus_items[0].1.item.name(),
            "Keen Shield"
        );
    }

    /// `#reload items` points a scaling item at the new row the way a scaling does: the row is the unscaled one, scaled again by the
    /// experience the item has. Before, `item` took the full row (all its stats) and the client was sent the old unscaled row.
    #[test]
    fn a_reloaded_charm_file_item_keeps_its_scaling() {
        let rules = crate::rules::Rules::default();
        let charm = |hp: i32| Items {
            id: 95790,
            Name: "Oval Cut Staurolite".into(),
            charmfileid: "8558".into(),
            hp,
            ..Items::default()
        };
        let mut src = DbItems::default();
        src.absorb(&[charm(100)], &rules);
        let mut serials = crate::item_instance::Serials::default();
        let mut inst = ItemInstance::create_base(src.get_item(95790).unwrap(), 1, &mut serials);
        inst.exp = 5000;
        inst.scale_item();
        assert_eq!({ inst.item.HP }, 50);
        let changed = src.refresh(&[charm(200)], &rules);
        assert!(repoint(&mut inst, &src, &changed));
        assert_eq!(
            { inst.item.HP },
            100,
            "the new row scaled by the same experience"
        );
        assert_eq!(
            { inst.to_rof2().item.HP },
            200,
            "the client gets the new unscaled row"
        );
    }

    /// A reload makes a held item what `create_base` makes of the new row: scaled by the item's experience when the new row has
    /// a charm file (and `scaling` set only then), plain otherwise; a plain item a quest scaled stays scaled. Before, the old
    /// instance (`unscaled` set or not) decided and `scaling` was never cleared.
    #[test]
    fn a_reload_rebuilds_the_item_from_the_new_charm_file() {
        let rules = crate::rules::Rules::default();
        let row = |charm: &str, hp: i32| Items {
            id: 95791,
            Name: "Oval Cut Staurolite".into(),
            charmfileid: charm.into(),
            hp,
            ..Items::default()
        };
        // (charm file before, after, the new row's hp, a quest scaled the plain item) -> (shown hp, sent hp, scaling)
        for (before, after, hp, quest, shown, sent, scaling) in [
            ("", "8558", 100, false, 50, 100, true),
            ("8558", "", 100, false, 100, 100, false),
            ("8558", "8558", 200, false, 100, 200, true),
            ("", "", 200, false, 200, 200, false),
            ("", "", 200, true, 100, 200, true),
        ] {
            let mut src = DbItems::default();
            src.absorb(&[row(before, 100)], &rules);
            let mut serials = crate::item_instance::Serials::default();
            let mut inst = ItemInstance::create_base(src.get_item(95791).unwrap(), 1, &mut serials);
            inst.exp = 5000;
            if quest {
                inst.scaling = true;
                inst.unscaled = Some(inst.item.clone());
            }
            if inst.unscaled.is_some() {
                inst.scale_item();
            }
            let changed = src.refresh(&[row(after, hp)], &rules);
            assert!(repoint(&mut inst, &src, &changed));
            let case = format!("{before:?} -> {after:?} quest {quest}");
            assert_eq!({ inst.item.HP }, shown, "{case}");
            assert_eq!({ inst.to_rof2().item.HP }, sent, "{case}");
            assert_eq!(inst.scaling, scaling, "{case}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_empty_spell_load_keeps_the_running_spells() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let msg = s.apply_spells(crate::zonedb::Spells::default());
        assert!(msg.contains("kept the running spells"));
        assert_eq!(s.content_gen, 0);
    }

    /// A load that lacks a block of spells (a read of it failed for good) does not take the place of
    /// the running table, and the dead database's load says that its read failed.
    #[tokio::test(flavor = "current_thread")]
    async fn a_spell_load_with_failed_reads_keeps_the_running_spells() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let before = s.spells.records;
        let mut partial = crate::zonedb::Spells::default();
        (partial.records, partial.failed_reads) = (40_000, 2);
        let msg = s.apply_spells(partial);
        assert_eq!(
            msg,
            "Spells not reloaded: 2 reads failed (kept the running spells)"
        );
        assert_eq!((s.spells.records, s.content_gen), (before, 0));
        let dead = crate::zonedb::Spells::load(&crate::itest::dead_db()).await;
        assert_eq!((dead.records, dead.failed_reads), (0, 1));
    }

    /// WorldServer::QueueReload: a request waits until its `reload_at_unix` (world staggers the zones),
    /// one per type, and WorldServer::Process runs one due reload a pass. Before, every request ran at once.
    #[tokio::test(flavor = "current_thread")]
    async fn a_reload_request_from_world_is_queued_by_type() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        // too short: ignored
        s.world_handle_message(crate::servertalk::OP_SERVER_RELOAD_REQUEST, &[0; 4]);
        assert!(s.reload_queue.is_empty());
        let later = crate::unix_now() + 3600;
        let mut r = request(kind::RULES, 0);
        r[8..16].copy_from_slice(&later.to_le_bytes());
        s.world_handle_message(crate::servertalk::OP_SERVER_RELOAD_REQUEST, &r);
        assert_eq!(s.reload_queue.get(&kind::RULES), Some(&later));
        s.process_reload_queue().await;
        assert_eq!(s.reload_queue.len(), 1, "not due yet");
        // the same type again replaces it; due now
        s.world_handle_message(
            crate::servertalk::OP_SERVER_RELOAD_REQUEST,
            &request(kind::RULES, 0),
        );
        assert_eq!(s.reload_queue.get(&kind::RULES), Some(&0));
        s.process_reload_queue().await;
        assert!(s.reload_queue.is_empty());
    }
}

#[cfg(test)]
mod rules_reload_tests {
    /// `ProcessReload` Rules: `LoadRules(GetActiveRuleset())`, so a zone on its own rule set keeps it.
    #[tokio::test]
    async fn a_rules_reload_reads_the_active_rule_set_over_default() {
        crate::itest::with_scratch(&[("rule_sets", "1=0"), ("rule_values", "1=0")], |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            for q in [
                format!("INSERT INTO {} (ruleset_id, name) VALUES (1, 'default'), (2, 'other')", db.t("rule_sets")),
                format!(
                    "INSERT INTO {} (ruleset_id, rule_name, rule_value, notes) VALUES \
                     (1, 'Character:ExpMultiplier', '1', ''), (2, 'Character:ExpMultiplier', '2', '')",
                    db.t("rule_values")
                ),
            ] {
                db.raw(&q).await;
            }
            assert!(s.load_rules("other", false).await);
            db.raw(&format!(
                "UPDATE {} SET rule_value = '3' WHERE ruleset_id = 2",
                db.t("rule_values")
            ))
            .await;
            s.server_reload(super::kind::RULES, None).await;
            assert_eq!(s.rules.r("Character:ExpMultiplier"), 3.0);
            assert_eq!(s.rules.active_name, "other");
        })
        .await;
    }
}
