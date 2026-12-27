use super::*;

impl ThreadHost {
    /// What a script asks for. The C++ acts inside the call, so a script that reads right after a write sees it
    /// and what the player receives comes in the script's order: an action the zone can do synchronously
    /// (`Action::runs_now`) is done now, on the zone thread (`ask`), and the entities it touched are read again.
    /// Once something is queued (an action that needs the database) everything after it queues too, so the
    /// order of the script holds; with no server to ask (the engine run alone) everything queues.
    fn push(&self, a: Action) {
        if self.actions.borrow().is_empty() && a.runs_now() {
            let touched = a.touched();
            let now = a.clone();
            if let Some(Some(fresh)) = self.ask(move |s| s.quest_apply_now(now, &touched)) {
                let mut cur = self.cur.borrow_mut();
                for (id, e) in fresh {
                    cur.insert(id, Rc::new(e));
                }
                return;
            }
        }
        // NPC::ModifyNPCStat acts inside the call in the C++: here the change keeps its place in the queue, and what the
        // script reads from now on has it
        let changed = match &a {
            Action::Do(HostAction::ModifyNpcStat { id, stat, value }) => {
                let change = (*id as u16, stat.clone(), value.clone());
                self.overlay.borrow_mut().stats.push(change);
                Some(*id)
            }
            _ => None,
        };
        let changes_tasks = a.task_client().map(|id| (id, a.clone()));
        if let Action::Do(HostAction::Spawn {
            id: Some(id), pos, ..
        }) = &a
        {
            self.place_pending(*id, *pos);
        }
        self.actions.borrow_mut().push(a);
        if let Some(id) = changed {
            self.reread(id);
        }
        if let Some((id, a)) = changes_tasks {
            self.predict_tasks(id, a);
        }
    }

    /// Where a promised NPC will stand: the lists of this event and of the ones after it show it there.
    fn place_pending(&self, id: u32, pos: [f32; 4]) {
        let Some(mut info) = self.cur.borrow().get(&id).map(|e| (**e).clone()) else {
            return;
        };
        (info.pos, info.spawn_point) = (pos, pos);
        self.cur.borrow_mut().insert(id, Rc::new(info.clone()));
        self.ask(move |s| {
            if let Ok(mut k) = s.entity.reserved_info.lock() {
                k.insert(id as u16, info);
            }
        });
    }

    /// Reads an entity again that the event's snapshot already holds.
    fn reread(&self, id: u32) {
        if !self.cur.borrow().contains_key(&id) {
            return;
        }
        let fresh = self.ask(move |s| {
            let mut snap = Snapshot::new();
            s.snap_add(&mut snap, id);
            snap
        });
        let mut cur = self.cur.borrow_mut();
        for (id, e) in fresh.into_iter().flatten() {
            cur.insert(id, Rc::new(e));
        }
    }

    /// The script reads the task state as its queued change `a` will leave it
    /// (`Server::quest_task_predict`).
    fn predict_tasks(&self, id: u32, a: Action) {
        let view = self.task_views.borrow_mut().remove(&id);
        let Some(Some((view, fresh))) = self.ask(move |s| {
            let client = id as u16;
            let mut view =
                view.or_else(|| Some(Box::new(s.entity.clients.get(&client)?.tasks.clone())))?;
            let mut fresh = Snapshot::new();
            s.with_task_view(client, &mut view, |s| {
                s.quest_task_predict(&a);
                s.snap_add(&mut fresh, id);
            });
            Some((view, fresh.remove(&id)))
        }) else {
            return;
        };
        self.task_views.borrow_mut().insert(id, view);
        if let (Some(fresh), Some(e)) = (fresh, self.cur.borrow_mut().get_mut(&id)) {
            let e = Rc::make_mut(e);
            e.tasks_active = fresh.tasks_active;
            e.task_activities_active = fresh.task_activities_active;
            e.tasks_completed = fresh.tasks_completed;
            e.tasks_completed_solo = fresh.tasks_completed_solo;
        }
    }

    fn get<T>(&self, id: u32, f: impl FnOnce(&EntInfo) -> T, default: T) -> T {
        self.ent(id).map_or(default, |e| f(&e))
    }

    /// One entity as the running event sees it. An entity the event was not sent with makes the
    /// zone thread hand over the rest of the zone once (`fill`); the zone does not change while
    /// it waits for the event, so that is the snapshot the event would have been sent with.
    fn ent(&self, id: u32) -> Option<Rc<EntInfo>> {
        if let Some(e) = self.cur.borrow().get(&id) {
            return Some(e.clone());
        }
        if self.fill() {
            self.cur.borrow().get(&id).cloned()
        } else {
            None
        }
    }

    /// Every entity of the zone into `cur`, once per event; true when that fetched something.
    /// An entity the event came with stays as sent (an NPC that already left the zone's lists).
    fn fill(&self) -> bool {
        if self.complete.replace(true) {
            return false;
        }
        let Some(all) = self.ask(|s| s.snap_all()) else {
            return false;
        };
        let mut cur = self.cur.borrow_mut();
        for (id, e) in all {
            cur.entry(id).or_insert_with(|| Rc::new(e));
        }
        true
    }

    /// The event's entities replace the last event's; `complete` when nothing is to be fetched.
    pub(super) fn begin(&self, snap: Snapshot, complete: bool) {
        let mut cur = self.cur.borrow_mut();
        cur.clear();
        cur.extend(snap.into_iter().map(|(id, e)| (id, Rc::new(e))));
        self.complete.set(complete);
    }

    pub(super) fn end(&self) {
        *self.overlay.borrow_mut() = VarOverlay::default();
        self.task_views.borrow_mut().clear();
        self.cur.borrow_mut().clear();
        self.complete.set(true);
    }

    /// `SharedDatabase::GetItem` from the script thread: the zone's item, else its row read now
    /// (the zone reads items as they are needed, the C++ has them all; a quest's item link of an
    /// item nobody in the zone had came out empty)
    fn item(&self, item_id: u32) -> Option<Arc<crate::item_data::ItemData>> {
        if let Some(i) = self.ask(move |s| s.get_item(item_id)).flatten() {
            return Some(i);
        }
        self.instances.item(item_id).map(Arc::new)
    }

    /// Reads the live zone from the script thread: the zone thread runs `f` while it waits for the
    /// event (None outside an event, or when the caller has no server to ask, as in unit tests).
    fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Server) -> T + Send + 'static,
    ) -> Option<T> {
        let back = self.back.borrow().clone()?;
        let stats = self.overlay.borrow().stats.clone();
        let (tx, rx) = channel();
        back.send(Back::Ask(Box::new(move |s| {
            let _ = tx.send(s.with_stats(&stats, f));
        })))
        .ok()?;
        rx.recv().ok()
    }
}

impl ThreadHost {
    /// An NPC type (of the zone's table, else the database). `Some(None)`: there is no such type; `None`: it cannot be
    /// asked.
    fn npc_type_row(&self, npc_type: u32) -> Option<Option<Arc<NpcType>>> {
        let (loaded, disable_last) = self.ask(move |s| {
            let z = s.zone.as_ref();
            (
                z.and_then(|z| z.spawns.npctable.get(&npc_type).cloned()),
                s.rules.b("NPC:DisableLastNames"),
            )
        })?;
        if loaded.is_some() {
            return Some(loaded);
        }
        self.instances.write(async |db| {
            let mut own = Default::default();
            db.load_npc_types_data(&mut own, npc_type, None, disable_last)
                .await
        })
    }
}

impl ThreadHost {
    /// Upstream applies an expedition change before the call returns (DynamicZoneBase::AddLockout writes the
    /// rows and its own object), so a script writes the rows now and reads them back; only the zone's half is
    /// queued (`Some(Some)`; `Some(None)`: there is none). `None`: queue the action as it is.
    fn dz_write_now(&self, action: &HostAction) -> Option<Option<Action>> {
        use eq_quest_lua::{DzOpKind, MobOp};
        match action {
            HostAction::DzOp {
                dz_id,
                op: DzOpKind::SetLootEvent { id, kind, event },
            } => {
                // zone memory, set again when the queued action runs (a dz this script created)
                let (dz, id, kind, event) = (*dz_id, *id, *kind, event.clone());
                self.ask(move |s| s.dz_set_loot_event(dz, id, kind, event));
                None
            }
            // only world shortens an instance: nothing to write here
            HostAction::DzOp {
                op: DzOpKind::SetDuration(_),
                ..
            } => None,
            HostAction::DzOp { dz_id, op } => {
                let (id, o) = (*dz_id, op.clone());
                let (mult, zone_id, mine) = self.ask(move |s| {
                    let mult = s.rules.r("Expedition:LockoutDurationMultiplier");
                    (mult, s.dz_op_zone(&o), s.dzs.get(&id).cloned())
                })?;
                let op = op.clone();
                let done = self.instances.write(async move |db| {
                    // C++ computes from its own lockouts, which may be ahead of the rows. A failed load: all of
                    // the zone's copy, so that a later change in this event cannot overtake this one.
                    let dz = match (db.dz_load_any(id).await, mine) {
                        (Some(dz), Some(mine)) => crate::dz_db::Dz {
                            lockouts: mine.lockouts,
                            ..dz
                        },
                        (dz, mine) => dz.or(mine)?,
                    };
                    let written = crate::dz::dz_write(&db, &dz, mult, zone_id, &op).await;
                    Some(written.map(|l| Action::DzWritten(Box::new((dz, op, l)))))
                });
                let done = done.flatten();
                if let Some(Some(Action::DzWritten(w))) = &done {
                    let (op, l) = (w.1.clone(), w.2.clone());
                    self.ask(move |s| s.dz_keep_change(id, &op, l.as_ref()));
                }
                done
            }
            HostAction::DzLockoutOp {
                character,
                kind,
                expedition,
                event,
                seconds,
                uuid,
            } => {
                let (character, kind) = (*character, *kind);
                let (targets, mult) = self.ask(move |s| {
                    let mult = s.rules.r("Expedition:LockoutDurationMultiplier");
                    (s.dz_lockout_targets(character, kind), mult)
                })?;
                if targets.is_empty() {
                    return Some(None);
                }
                let seconds = *seconds;
                let (expedition, event, uuid) = (expedition.clone(), event.clone(), uuid.clone());
                self.instances.write(async move |db| {
                    crate::quest_dz_lockouts::write(
                        &db,
                        &targets,
                        kind,
                        &expedition,
                        &event,
                        seconds,
                        &uuid,
                        mult,
                    )
                    .await
                    .then_some(Action::DzLockoutRows(targets))
                })
            }
            // Client::AddDzLockout(.., update_db): the character row, then the timers
            HostAction::MobOp {
                id,
                op:
                    MobOp::AddDzLockout {
                        expedition,
                        event,
                        seconds,
                        uuid,
                    },
            } => {
                let id = u16::try_from(*id).ok()?;
                let client = self.ask(move |s| {
                    let mult = s.rules.r("Expedition:LockoutDurationMultiplier");
                    s.entity.clients.get(&id).map(|c| (c.character_id, mult))
                })?;
                let Some((cid, mult)) = client else {
                    return Some(None);
                };
                let l = crate::dz_db::DzLockout::create(
                    expedition,
                    event,
                    *seconds,
                    uuid,
                    mult,
                    crate::unix_now(),
                );
                self.instances.write(async move |db| {
                    db.dz_add_character_lockout(&[cid], &l).await;
                    Some(Action::DzLockoutRows(vec![cid]))
                })
            }
            _ => None,
        }
    }
}

impl QuestHost for ThreadHost {
    fn handlers_changed(&self) {
        self.changes.fetch_add(1, Ordering::Release);
    }

    fn zone_short_name(&self) -> String {
        self.zone.clone()
    }
    fn instance_version(&self) -> u32 {
        self.version
    }
    fn zone_loaded(&self) -> bool {
        !self.booting.get()
    }
    fn reserve_entity_id(&self) -> u32 {
        match self
            .ask(|s| s.entity.reserve_spawn(u32::MAX, false))
            .flatten()
        {
            Some(eq_quest_lua::SpawnSlot::Reserved(id)) => id,
            _ => 0,
        }
    }
    fn spawn_slot(&self, npc_type: u32, unique: bool) -> Option<eq_quest_lua::SpawnSlot> {
        // QuestManager::spawn2 / unique_spawn: a type that LoadNPCTypesData does not give (no row, or the read
        // failed) is nil and nothing is spawned, so the spawn must not be queued to try again later
        let row = match self.npc_type_row(npc_type) {
            Some(None) => {
                log!(Quests, "eq.spawn2: NPC type {npc_type} was not found");
                return Some(eq_quest_lua::SpawnSlot::Refused);
            }
            r => r.flatten(),
        };
        let slot = self
            .ask(move |s| s.entity.reserve_spawn(npc_type, unique))
            .flatten();
        // EntityList::AddNPC is inside the call: the lists this event has read get it too
        if let Some(eq_quest_lua::SpawnSlot::Reserved(id)) = slot {
            let made =
                row.and_then(|t| self.ask(move |s| s.npc_info(&Npc::new(t, 0, [0.0; 4], None))));
            let info = made.unwrap_or_else(|| crate::quest_api::pending_npc_info(npc_type));
            self.cur.borrow_mut().insert(id, Rc::new(info));
        }
        slot
    }
    fn client_item_at(
        &self,
        client: u32,
        slot: i16,
        bag: Option<u8>,
    ) -> Option<eq_quest_lua::SlotItem> {
        self.ask(move |s| {
            let c = s.entity.clients.get(&(client as u16))?;
            // Inventory::GetItem(slot, bagidx) = GetItem(CalcSlotId(slot, bagidx))
            let slot = match bag {
                Some(b) => crate::inventory_profile::InventoryProfile::calc_slot_id2(slot, b),
                None => slot,
            };
            let inst = c.items.inv.get(slot)?;
            let info = |i: &crate::item_instance::ItemInstance| crate::item_scripts::item_info(i);
            // ItemInstance::GetAugment: only a common item has augments
            let augments = if inst.is_class_common() {
                (0..6u8).map(|i| inst.get(i).map(info)).collect()
            } else {
                Vec::new()
            };
            Some(eq_quest_lua::SlotItem {
                item: info(inst),
                augments,
            })
        })
        .flatten()
    }
    fn bot_item_at(&self, bot: u32, slot: i16) -> Option<eq_quest_lua::SlotItem> {
        self.ask(move |s| {
            let inst = s.bot_worn_instance(bot as u16, slot)?;
            let info = |i: &crate::item_instance::ItemInstance| crate::item_scripts::item_info(i);
            let augments = if inst.is_class_common() {
                (0..6u8).map(|i| inst.get(i).map(info)).collect()
            } else {
                Vec::new()
            };
            Some(eq_quest_lua::SlotItem {
                item: info(&inst),
                augments,
            })
        })
        .flatten()
    }
    fn class_name_level(&self, class: u8, level: u8) -> String {
        crate::names::class_name_level(class, level).to_string()
    }
    fn spell_field(
        &self,
        spell_id: u32,
        name: &str,
        index: usize,
    ) -> Option<eq_quest_lua::ItemVal> {
        let name = name.to_string();
        self.ask(move |s| {
            let id = u16::try_from(spell_id).ok()?;
            let d = s.spells.get(id)?;
            crate::quest_spell_fields::spell_field(d, &name, index).or_else(|| {
                // the spdat.cpp predicates and getters of the `eq` table
                let get = |i: u16| s.spells.get(i).cloned();
                let ctx = crate::quest_spell_preds::Ctx {
                    get: &get,
                    zone_type: s.zone.as_ref().map_or(0, |z| i32::from(z.zone_type)),
                    resurrection_ids: [
                        s.rules.i("Character:ResurrectionSicknessSpellID"),
                        s.rules.i("Character:OldResurrectionSicknessSpellID"),
                    ],
                    max_level: s.rules.i("Character:MaxLevel"),
                };
                crate::quest_spell_preds::spell_pred(d, &ctx, &name, index)
            })
        })
        .flatten()
    }
    fn is_invisible_to(&self, me: u32, other: u32) -> bool {
        let (Ok(me), Ok(other)) = (u16::try_from(me), u16::try_from(other)) else {
            return false;
        };
        self.ask(move |s| s.is_invisible_to(me, other))
            .unwrap_or(false)
    }
    fn zone_spell_blocked(&self, spell_id: u32, at: [f32; 3]) -> bool {
        self.ask(move |s| {
            s.zone.as_ref().is_some_and(|z| {
                crate::blocked_spells::is_spell_blocked(&z.blocked_spells, spell_id, at)
            })
        })
        .unwrap_or(false)
    }
    fn zone_field(&self, name: &str) -> Option<eq_quest_lua::ItemVal> {
        let name = name.to_string();
        self.ask(move |s| {
            // WorldContentService::IsContentFlagEnabled
            if let Some(flag) = name.strip_prefix("ContentFlag:") {
                return Some(eq_quest_lua::ItemVal::Bool(
                    s.content.is_content_flag_enabled(flag),
                ));
            }
            let z = s.zone.as_ref()?;
            let row =
                s.store
                    .zone_with_fallback(&s.rules, z.zone_id, i32::from(z.instance_version));
            crate::quest_zone_fields::zone_field(z, row, &name)
        })
        .flatten()
    }
    fn item_field(&self, item_id: u32, name: &str) -> Option<eq_quest_lua::ItemVal> {
        let d = self.item(item_id)?;
        crate::quest_item_fields::item_field(&d, name)
    }
    fn item_link(&self, item_id: u32) -> String {
        self.item(item_id)
            .map(|i| crate::inventory::item_link(Some(&i)))
            .unwrap_or_default()
    }
    fn find_ground_z(&self, id: u32, x: f32, y: f32, z_offset: f32) -> f32 {
        self.ask(move |s| s.quest_find_ground_z(id as u16, x, y, z_offset))
            .unwrap_or(eq_map::BEST_Z_INVALID)
    }
    fn client_ldon_stats(&self, client: u32) -> Option<eq_quest_lua::LdonStats> {
        self.ask(move |s| {
            s.entity.clients.get(&(client as u16)).map(|c| {
                let p = &c.pp;
                eq_quest_lua::LdonStats {
                    wins: [
                        p.ldon_wins_guk,
                        p.ldon_wins_mir,
                        p.ldon_wins_mmc,
                        p.ldon_wins_ruj,
                        p.ldon_wins_tak,
                    ],
                    losses: [
                        p.ldon_losses_guk,
                        p.ldon_losses_mir,
                        p.ldon_losses_mmc,
                        p.ldon_losses_ruj,
                        p.ldon_losses_tak,
                    ],
                    points: [
                        p.ldon_points_guk,
                        p.ldon_points_mir,
                        p.ldon_points_mmc,
                        p.ldon_points_ruj,
                        p.ldon_points_tak,
                    ],
                }
            })
        })
        .flatten()
    }
    fn mob_get(&self, id: u32, key: &'static str, args: [f64; 2]) -> Option<f64> {
        if matches!(key, "LearnListCount" | "LearnListAt") && self.instances.learn_gates_active() {
            // the lists of `Client:GetLearnableDisciplines` / `GetScribeableSpells`, through the globals and
            // buckets gates (the answers of one script call share a cache for a moment)
            let packed = args[0] as u32;
            let fresh = |c: &Option<LearnCache>| {
                c.as_ref().is_some_and(|c| {
                    c.id == id
                        && c.packed == packed
                        && c.at.elapsed() < std::time::Duration::from_secs(2)
                })
            };
            if !fresh(&self.learn_cache.borrow()) {
                let (ids, cid) = self
                    .ask(move |s| s.quest_learn_ids(id as u16, packed))
                    .flatten()?;
                let ids = self.instances.filter_learnable(ids, cid);
                *self.learn_cache.borrow_mut() = Some(LearnCache {
                    id,
                    packed,
                    at: Instant::now(),
                    ids,
                });
            }
            let cache = self.learn_cache.borrow();
            let list = &cache.as_ref()?.ids;
            return Some(match key {
                "LearnListCount" => list.len() as f64,
                _ => f64::from(*list.get(args[1] as usize)?),
            });
        }
        if key == "IsDiscTome" {
            // the item by the script thread's loader (an item the zone has not read yet is still an item); the
            // spell checks by the zone
            let item = self.item(args[0] as i64 as u32)?;
            return self
                .ask(move |s| f64::from(u8::from(s.is_disc_tome_item(&item))))
                .or(Some(0.0));
        }
        if key == "GetInstrumentMod" {
            // Mob::GetInstrumentMod may roll the focus effects: it needs the zone mutably
            return self
                .ask(move |s| s.quest_instrument_mod(id as u16, args[0] as i64 as u16))
                .flatten();
        }
        let view = self.task_views.borrow_mut().remove(&id);
        let Some(mut view) = view else {
            return self
                .ask(move |s| s.quest_mob_get(id as u16, key, args))
                .flatten();
        };
        let (view, r) = self.ask(move |s| {
            let client = id as u16;
            let r = s.with_task_view(client, &mut view, |s| s.quest_mob_get(client, key, args));
            (view, r)
        })?;
        self.task_views.borrow_mut().insert(id, view);
        r
    }
    fn mob_get_list(&self, id: u32, key: &'static str) -> Option<Vec<u32>> {
        self.ask(move |s| s.quest_mob_get_list(id as u16, key))
            .flatten()
    }
    fn mob_get_str(&self, id: u32, key: &'static str, args: [f64; 2]) -> Option<String> {
        self.ask(move |s| s.quest_mob_get_str(id as u16, key, args))
            .flatten()
    }
    fn gm_command_check(&self, client: u32, message: &str, ignore_status: bool) -> Option<i32> {
        let message = message.as_bytes().to_vec();
        self.ask(move |s| {
            s.gm_commands.loaded.then(|| {
                s.command_access(client as u16, &message, ignore_status)
                    .map_or_else(|e| e.0, |_| 0)
            })
        })
        .flatten()
    }
    fn mob_query(&self, id: u32, q: eq_quest_lua::MobQuery) -> i64 {
        self.ask(move |s| {
            s.quest_mob_query_mut(id as u16, q)
                .unwrap_or_else(|| s.quest_mob_query(id as u16, q))
        })
        .unwrap_or(0)
    }
    fn check_los(&self, id: u32, to: eq_quest_lua::LosTarget) -> bool {
        // no map: everything is in sight for a script (LOS_DEFAULT_CAN_SEE, Mob::CheckLosFN)
        self.ask(move |s| {
            s.zone.as_ref().is_none_or(|z| z.spawns.map.is_none())
                || s.quest_check_los(id as u16, to)
        })
        .unwrap_or(false)
    }
    fn client_count_item(&self, client: u32, item_id: u32) -> u32 {
        self.ask(move |s| s.count_item(client as u16, item_id))
            .unwrap_or(0)
    }
    fn default_race_size(&self, race: i32, gender: i32) -> f32 {
        crate::npc::race_gender_default_height(race, gender)
    }
    fn client_can_have_skill(&self, client: u32, skill: u32) -> bool {
        // SkillCaps::GetSkillCap(class, skill, Character:MaxLevel) > 0 for any class of the character (the berserker piercing
        // swap is for clients older than RoF2 only)
        self.ask(move |s| {
            s.entity.clients.get(&(client as u16)).is_some_and(|c| {
                let level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
                s.combat_data
                    .client_cap(c.class_, c.class_mask, level, skill as usize)
                    > 0
            })
        })
        .unwrap_or(false)
    }
    fn client_mod_faction_level(&self, client: u32, faction: i32) -> i32 {
        self.ask(move |s| s.lua_mod_faction_level(client as u16, faction))
            .unwrap_or(0)
    }
    fn stat_bonuses(&self, id: u32, kind: u8) -> Option<Rc<eq_formulas::StatBonuses>> {
        // the bonuses the formulas see (`client_mob` / `npc_mob`: item, AA and buff bonuses)
        self.ask(move |s| {
            let id = u16::try_from(id).ok()?;
            let m = if let Some(c) = s.entity.clients.get(&id) {
                crate::combat::client_mob(c, &s.combat_data, &s.rules)
            } else {
                crate::combat::npc_mob(s.entity.npcs.get(&id)?, &s.combat_data, &s.rules)
            };
            Some(match kind {
                0 => m.itembonuses,
                1 => m.spellbonuses,
                _ => m.aabonuses,
            })
        })
        .flatten()
        .map(Rc::new)
    }
    fn client_stat(&self, client: u32, stat: usize) -> i32 {
        self.ask(move |s| s.lua_client_stat(client as u16, stat))
            .unwrap_or(0)
    }
    fn client_spells(&self, client: u32) -> eq_quest_lua::ClientSpells {
        self.ask(move |s| {
            s.entity.clients.get(&(client as u16)).map(|c| {
                let (book, mem, disc) = (c.pp.spell_book, c.pp.mem_spells, c.pp.disciplines.values);
                eq_quest_lua::ClientSpells {
                    book: book.to_vec(),
                    mem: mem.to_vec(),
                    disciplines: disc.to_vec(),
                }
            })
        })
        .flatten()
        .unwrap_or_default()
    }
    fn spell_name(&self, spell_id: u32) -> Option<String> {
        let id = u16::try_from(spell_id).ok()?;
        self.ask(move |s| s.spells.get(id).map(|e| e.name.clone()))
            .flatten()
    }
    fn spell_is_beneficial(&self, spell_id: u32) -> bool {
        let Ok(id) = u16::try_from(spell_id) else {
            return false;
        };
        self.ask(move |s| s.spells.get(id).is_some_and(|e| e.is_beneficial()))
            .unwrap_or(false)
    }
    fn client_max_skill(&self, client: u32, skill: u32) -> u32 {
        self.ask(move |s| s.skill_caps_of(client as u16, skill as usize).1)
            .unwrap_or(0)
    }
    fn client_faction_level(&self, client: u32, args: eq_quest_lua::FactionArgs) -> i32 {
        self.ask(move |s| s.lua_faction_level(client as u16, args))
            .unwrap_or(5)
    }
    fn npc_type_name(&self, npc_type_id: u32) -> Option<String> {
        let known = self
            .cur
            .borrow()
            .values()
            .find(|e| e.kind == Some(EntKind::Npc) && e.npc_type_id == npc_type_id)
            .map(|e| e.type_name.clone());
        if known.is_some() || self.complete.get() {
            return known;
        }
        // not among the event's entities: the zone thread looks (no need for the whole zone)
        self.ask(move |s| {
            s.entity
                .npcs
                .values()
                .find(|n| n.npc_type.npc_id == npc_type_id)
                .map(|n| n.npc_type.name.clone())
        })
        .flatten()
    }
    fn npc_type_id(&self, entity_id: u32) -> u32 {
        self.get(
            entity_id,
            |e| {
                // Mob::GetNPCTypeID: an NPC's corpse keeps it (zone/corpse.cpp)
                if matches!(e.kind, Some(EntKind::Npc | EntKind::Corpse)) {
                    e.npc_type_id
                } else {
                    0
                }
            },
            0,
        )
    }
    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn is_valid_spell(&self, spell_id: u32) -> bool {
        // Spells::is_valid
        spell_id >= 2
            && self
                .valid_spells
                .borrow()
                .get(spell_id as usize)
                .copied()
                .unwrap_or(false)
    }
    fn mob_name(&self, id: u32) -> String {
        self.get(id, |e| e.name.clone(), String::new())
    }
    fn mob_hp(&self, id: u32) -> i64 {
        self.get(id, |e| e.hp, 0)
    }
    fn mob_level(&self, id: u32) -> i32 {
        self.get(id, |e| e.level, 0)
    }
    fn mob_say(&self, id: u32, msg: &str, _language: Option<u8>) {
        self.push(Action::Say(id, msg.into()));
    }
    fn mob_shout(&self, id: u32, msg: &str, _language: Option<u8>) {
        self.push(Action::Shout(id, msg.into()));
    }
    fn mob_emote(&self, id: u32, msg: &str) {
        self.push(Action::Emote(id, msg.into()));
    }
    fn mob_message(&self, id: u32, msg_type: u32, msg: &str) {
        self.push(Action::Message(id, msg_type, msg.into()));
    }
    fn client_add_exp(&self, id: u32, exp: u32) {
        self.actions.borrow_mut().push(Action::AddExp(id, exp));
    }
    fn client_summon_item(&self, id: u32, item: &SummonItem) {
        self.actions
            .borrow_mut()
            .push(Action::Summon(id, item.clone()));
    }
    fn mob_info(&self, id: u32) -> Option<MobInfo> {
        self.ent(id).map(|e| (*e).clone())
    }
    fn mob(&self, id: u32) -> Option<Rc<MobInfo>> {
        self.ent(id)
    }
    fn entities(&self, kind: EntKind) -> Vec<EntRef> {
        self.fill();
        let mut v: Vec<EntRef> = self
            .cur
            .borrow()
            .iter()
            .filter(|(_, e)| e.kind == Some(kind))
            .map(|(&id, _)| EntRef { id, kind })
            .collect();
        v.sort_by_key(|r| r.id);
        v
    }
    fn act(&self, action: HostAction) {
        match self.dz_write_now(&action) {
            Some(Some(a)) => self.push(a),
            Some(None) => {}
            None => self.push(Action::Do(action)),
        }
    }
    fn rule(&self, name: &str) -> Option<String> {
        self.rules.borrow().get(name).cloned()
    }
    fn rule_at(&self, kind: char, index: i64) -> Option<String> {
        use crate::rules::Kind;
        let k = match kind {
            'I' => Kind::Int,
            'R' => Kind::Real,
            'B' => Kind::Bool,
            _ => Kind::Str,
        };
        let (name, _, _) = crate::rule_defaults::DEFAULTS
            .iter()
            .filter(|r| r.1 == k)
            .nth(usize::try_from(index).ok()?)?;
        self.rule(name)
    }
    fn zone_ids(&self) -> (u32, u32, String) {
        self.zone_ids.clone()
    }
    fn client_has_item(&self, id: u32, item_id: u32) -> bool {
        self.get(id, |e| e.items.contains(&item_id), false)
    }
    fn task_selector(&self, client_id: u32, mob_id: u32, tasks: &[u32], ignore_cooldown: bool) {
        self.actions.borrow_mut().push(Action::TaskSelector {
            client_id,
            mob_id,
            tasks: tasks.to_vec(),
            ignore_cooldown,
        });
    }
    fn assign_task(
        &self,
        client_id: u32,
        mob_id: u32,
        task_id: u32,
        enforce_level_requirement: bool,
    ) {
        self.push(Action::AssignTask {
            client_id,
            mob_id,
            task_id,
            enforce_level_requirement,
        });
    }
    /// `QuestInterface::AddError` (quest_interface.h:370-373): in both categories. Quests is off by default, QuestErrors goes to
    /// the console and to the GMs' chat.
    fn log_quest_error(&self, msg: &str) {
        log!(Quests, "{msg}");
        log!(QuestErrors, "{}", msg.trim());
    }
    fn log_line(&self, category: &str, msg: &str) {
        match category {
            "combat" => log!(Combat, "{}", msg.trim()),
            "spells" => log!(Spells, "{}", msg.trim()),
            "error" => log!(Error, "{}", msg.trim()),
            _ => log!(Quests, "{}", msg.trim()),
        }
    }
    fn log_debug(&self, level: i32, msg: &str) {
        match level {
            1 => eq_log::log!(General, QuestDebug, "{msg}"),
            2 => eq_log::log!(Detail, QuestDebug, "{msg}"),
            _ => {}
        }
    }
    fn timing_on(&self) -> bool {
        self.metrics.is_some()
    }
    fn quest_timing(&self, script: &str, event: &str, elapsed: Duration, failed: bool) {
        if let Some(m) = &self.metrics {
            m.lua_event(script, event, elapsed, failed);
        }
    }
    fn race_name(&self, race: u16) -> String {
        crate::names::race_name(race).to_string()
    }
    fn class_name(&self, class: u8) -> String {
        crate::names::class_name(class).to_string()
    }
    fn client_take_money(&self, client: u32, copper: u64, update_client: bool) -> bool {
        // what this event already took is still queued, so it is counted against the purse
        let taken: u64 = self
            .actions
            .borrow()
            .iter()
            .filter_map(|a| match a {
                Action::Do(HostAction::TakeMoneyFromPP {
                    client: c, copper, ..
                }) if *c == client => Some(*copper),
                _ => None,
            })
            .fold(0, u64::saturating_add);
        // C++ applies a script's adds at once: the coin this event queued is in the purse for a later take
        let added: u64 = self
            .actions
            .borrow()
            .iter()
            .filter_map(|a| match a {
                Action::Do(HostAction::AddMoneyToPP {
                    client: c,
                    copper,
                    silver,
                    gold,
                    platinum,
                    ..
                })
                | Action::Do(HostAction::GiveCash {
                    client: c,
                    copper,
                    silver,
                    gold,
                    platinum,
                }) if *c == client => Some(
                    u64::from(*copper)
                        + u64::from(*silver) * 10
                        + u64::from(*gold) * 100
                        + u64::from(*platinum) * 1000,
                ),
                // Client:AddPlatinum(platinum)
                Action::Do(HostAction::MobOp {
                    id,
                    op: eq_quest_lua::MobOp::Set { key, args },
                }) if *key == "AddPlatinum" && *id == client => {
                    Some((args[0].max(0.0) as u64).saturating_mul(1000))
                }
                _ => None,
            })
            .fold(0, u64::saturating_add);
        let Some(have) = self
            .ask(move |s| {
                s.entity
                    .clients
                    .get(&(client as u16))
                    .map(|c| c.get_carried_money())
            })
            .flatten()
        else {
            return false;
        };
        let have = have.saturating_add(added);
        if (have as i64).saturating_sub(taken as i64) < copper as i64 {
            return false;
        }
        self.act(HostAction::TakeMoneyFromPP {
            client,
            copper,
            update_client,
        });
        true
    }
    fn heading_angle(&self, from: [f32; 2], to: [f32; 2]) -> f32 {
        eq_map::position::calculate_heading_angle_between_positions(from[0], from[1], to[0], to[1])
    }
    fn eq_time(&self) -> (u8, u8) {
        let v = self.clock.load(Ordering::Relaxed);
        (((v >> 8) as u8).max(1), v as u8)
    }
    fn inventory_calc(&self, kind: u8, a: i32, b: i32) -> i32 {
        use crate::inventory_profile::InventoryProfile as P;
        match kind {
            0 => i32::from(P::calc_slot_id(a as i16)),
            1 => i32::from(P::calc_slot_id2(a as i16, b as u8)),
            2 => i32::from(P::calc_bag_idx(a as i16)),
            3 => i32::from(P::calc_slot_from_material(a as u8)),
            4 => i32::from(P::calc_material_from_slot(a as i16)),
            _ => 0,
        }
    }
    fn corpse_info(&self, id: u32) -> Option<eq_quest_lua::CorpseInfo> {
        self.ask(move |s| s.quest_corpse_info(id)).flatten()
    }
    fn object_ids(&self) -> Vec<u32> {
        self.ask(|s| s.entity.objects.keys().map(|&k| u32::from(k)).collect())
            .unwrap_or_default()
    }
    fn object_info(&self, id: u32) -> Option<eq_quest_lua::ObjectInfo> {
        self.ask(move |s| s.quest_object_info(id)).flatten()
    }
    fn spawn_ids(&self) -> Vec<u32> {
        self.ask(|s| {
            s.zone
                .as_ref()
                .map(|z| z.spawns.spawn2_list.iter().map(|p| p.spawn2_id).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default()
    }
    fn spawn_info(&self, id: u32) -> Option<eq_quest_lua::SpawnInfo> {
        self.ask(move |s| s.quest_spawn_info(id)).flatten()
    }
    fn door_ids(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .doors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .copied()
            .collect();
        v.sort_unstable();
        v
    }
    fn door_info(&self, door_id: u32) -> Option<eq_quest_lua::DoorInfo> {
        self.doors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&door_id)
            .cloned()
    }
    fn data_call(&self, call: eq_quest_lua::DataCall) -> Option<String> {
        // Client::GetAlternateCurrencyValue reads the client, whose balance may not be written yet
        if let eq_quest_lua::DataCall::AltCurrencyValue {
            char_id,
            currency_id,
        } = call
            && let Some(Some(v)) = self.ask(move |s| {
                s.entity
                    .clients
                    .values()
                    .find(|c| c.character_id == char_id && c.alt_currency_loaded)
                    .map(|c| c.alt_currency.get(&currency_id).copied().unwrap_or(0))
            })
        {
            return Some(v.to_string());
        }
        self.instances.data(call)
    }
    fn bot_row(&self, bot_id: u32) -> Option<eq_quest_lua::BotRow> {
        self.instances.bot_row(bot_id)
    }
    fn bot_ids(&self, character_id: u32, class_id: u8) -> Vec<u32> {
        self.instances.bot_ids(character_id, class_id)
    }
    fn sql_open(
        &self,
        conn: eq_quest_lua::SqlConn,
        own: bool,
    ) -> Result<Rc<dyn eq_quest_lua::SqlSession>, String> {
        Ok(self.instances.sql_open(conn, own)?)
    }
    fn sql_end_event(&self) {
        self.instances.sql_end_event();
    }
    // the entity variables and the zone variables are the zone's own stores (`quest_prox`), the ones
    // the cross zone messages and the GM commands use too
    fn entity_var(&self, id: u32, name: &str) -> Option<String> {
        let id = u16::try_from(id).ok()?;
        let key = (id, name.to_string());
        if let Some(w) = self.overlay.borrow().entity.get(&key) {
            return w.clone();
        }
        if self.overlay.borrow().entity_cleared.contains(&key.0) {
            return None;
        }
        self.ask(move |s| s.quest_prox.npc_vars.get(&key).cloned())
            .flatten()
    }
    fn set_entity_var(&self, id: u32, name: &str, value: &str) {
        let Ok(id) = u16::try_from(id) else { return };
        self.overlay
            .borrow_mut()
            .entity
            .insert((id, name.to_string()), Some(value.to_string()));
        self.push(Action::Var(VarWrite::Entity(
            id,
            name.to_string(),
            Some(value.to_string()),
        )));
    }
    fn delete_entity_var(&self, id: u32, name: &str) -> bool {
        let existed = self.entity_var(id, name).is_some();
        if let Ok(id) = u16::try_from(id) {
            self.overlay
                .borrow_mut()
                .entity
                .insert((id, name.to_string()), None);
            self.push(Action::Var(VarWrite::Entity(id, name.to_string(), None)));
        }
        existed
    }
    fn entity_var_names(&self, id: u32) -> Vec<String> {
        let Ok(id) = u16::try_from(id) else {
            return vec![];
        };
        let o = self.overlay.borrow();
        let mut names: std::collections::BTreeSet<String> = if o.entity_cleared.contains(&id) {
            Default::default()
        } else {
            self.ask(move |s| {
                s.quest_prox
                    .npc_vars
                    .keys()
                    .filter(|(m, _)| *m == id)
                    .map(|(_, n)| n.clone())
                    .collect()
            })
            .unwrap_or_default()
        };
        for ((m, k), v) in &o.entity {
            if *m == id {
                if v.is_some() {
                    names.insert(k.clone());
                } else {
                    names.remove(k);
                }
            }
        }
        names.into_iter().collect()
    }
    fn clear_entity_vars(&self, id: u32) -> bool {
        let Ok(id16) = u16::try_from(id) else {
            return false;
        };
        let had = !self.entity_var_names(id).is_empty();
        let mut o = self.overlay.borrow_mut();
        o.entity.retain(|(m, _), _| *m != id16);
        o.entity_cleared.insert(id16);
        drop(o);
        self.push(Action::Var(VarWrite::EntityClear(id16)));
        had
    }
    fn zone_var(&self, name: &str) -> Option<String> {
        {
            let o = self.overlay.borrow();
            if let Some(w) = o.zone.get(name) {
                return w.clone();
            }
            if o.zone_cleared {
                return None;
            }
        }
        let name = name.to_string();
        self.ask(move |s| s.quest_prox.zone_vars.get(&name).cloned())
            .flatten()
    }
    fn set_zone_var(&self, name: &str, value: &str) {
        self.overlay
            .borrow_mut()
            .zone
            .insert(name.to_string(), Some(value.to_string()));
        self.push(Action::Var(VarWrite::Zone(
            name.to_string(),
            Some(value.to_string()),
        )));
    }
    fn delete_zone_var(&self, name: &str) -> bool {
        let existed = self.zone_var(name).is_some();
        self.overlay
            .borrow_mut()
            .zone
            .insert(name.to_string(), None);
        self.push(Action::Var(VarWrite::Zone(name.to_string(), None)));
        existed
    }
    fn clear_zone_vars(&self) -> bool {
        let had = !self.zone_var_names().is_empty();
        let mut o = self.overlay.borrow_mut();
        o.zone.clear();
        o.zone_cleared = true;
        drop(o);
        self.push(Action::Var(VarWrite::ZoneClear));
        had
    }
    fn zone_var_names(&self) -> Vec<String> {
        let o = self.overlay.borrow();
        let mut names: std::collections::BTreeSet<String> = if o.zone_cleared {
            Default::default()
        } else {
            self.ask(|s| s.quest_prox.zone_vars.keys().cloned().collect())
                .unwrap_or_default()
        };
        for (k, v) in &o.zone {
            if v.is_some() {
                names.insert(k.clone());
            } else {
                names.remove(k);
            }
        }
        names.into_iter().collect()
    }
    fn instance_call(&self, call: eq_quest_lua::InstanceCall) -> u32 {
        self.instances.call(call)
    }
    fn client_inv_has_lore_group(&self, id: u32, loregroup: u32, wh: u8) -> i32 {
        self.ask(move |s| {
            s.entity.clients.get(&(id as u16)).map_or(-1, |c| {
                i32::from(c.items.inv.has_item_by_lore_group(loregroup, wh))
            })
        })
        .unwrap_or(-1)
    }
    fn client_inv_has_item(&self, id: u32, item_id: u32, quantity: u8, wh: u8) -> i32 {
        // a client that left meanwhile is a null Lua_Inventory: 0
        self.ask(move |s| {
            s.entity.clients.get(&(id as u16)).map_or(0, |c| {
                i32::from(c.items.inv.has_item(item_id, quantity, wh))
            })
        })
        .unwrap_or(0)
    }
    fn client_bind(&self, id: u32, index: u32) -> Option<(u32, [f32; 4])> {
        // fixed vs C++: an index past the 5 binds reads nothing (upstream reads past m_pp.binds)
        self.ask(move |s| {
            let c = s.entity.clients.get(&(id as u16))?;
            let b = { c.pp.binds }.get(index as usize).copied()?;
            Some((b.zone_id, [b.x, b.y, b.z, b.heading]))
        })
        .flatten()
    }
    fn zone_row_field(
        &self,
        zone_id: u32,
        version: i32,
        slot: u8,
        name: &str,
    ) -> Option<eq_quest_lua::ItemVal> {
        let name = name.to_string();
        self.ask(move |s| {
            let row = s.store.zone_with_fallback(&s.rules, zone_id, version);
            crate::quest_zone_rows::row_field(row, &name, slot)
        })
        .flatten()
    }
    fn zone_safe_coords(&self, zone_id: u32, version: i32) -> [f32; 4] {
        self.ask(move |s| s.store.safe_coordinates(&s.rules, zone_id, version))
            .unwrap_or_default()
    }
    fn zone_id_by_name(&self, name: &str) -> u32 {
        let name = name.to_string();
        self.ask(move |s| s.store.zone_id(&name)).unwrap_or(0)
    }
    fn zone_short_name_by_id(&self, zone_id: u32) -> Option<String> {
        self.ask(move |s| s.store.zone_name(zone_id).map(str::to_string))
            .flatten()
    }
    fn zone_weather(&self) -> i32 {
        self.ask(|s| s.zone.as_ref().map_or(0, |z| i32::from(z.zone_weather)))
            .unwrap_or(0)
    }
    fn zone_long_name_by_id(&self, zone_id: u32) -> Option<String> {
        self.ask(move |s| s.store.zone_long_name(zone_id).map(str::to_string))
            .flatten()
    }
    fn expedition_call(&self, call: eq_quest_lua::ExpCall) -> eq_quest_lua::ExpReply {
        let party = match &call {
            eq_quest_lua::ExpCall::Create { character_name, .. }
            | eq_quest_lua::ExpCall::CreateFromTemplate { character_name, .. } => {
                let name = character_name.clone();
                self.ask(move |s| s.dz_party(&name))
            }
            _ => None,
        };
        let info_of = match &call {
            eq_quest_lua::ExpCall::Info(id) => Some(*id),
            _ => None,
        };
        let (mut reply, actions) = self.instances.expedition(call, party);
        // HasLockout and the other lockout getters ask the zone's own list, which may be ahead of the rows
        // (C++ reads memory only: a failed read is answered from the zone's copy too)
        if let Some(id) = info_of
            && let Some(Some(mine)) =
                self.ask(move |s| s.dzs.get(&id).map(crate::quest_instances::dz_info))
        {
            match reply.info.as_mut() {
                Some(info) => {
                    info.lockouts = mine.lockouts;
                    info.lockout_secs = mine.lockout_secs;
                }
                None => reply.info = Some(mine),
            }
        }
        for a in actions {
            self.act(a);
        }
        reply
    }
}
