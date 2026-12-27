use super::*;

impl Server {
    /// Quest directories as PathManager::GetQuestPaths: server.directories.quests under the server path.
    fn quest_paths(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        (
            vec![self.cfg.dir.join(&self.cfg.quest_dir)],
            vec![self.cfg.dir.join(&self.cfg.lua_module_dir)],
        )
    }

    /// Quest engine for the zone (Zone::Init -> parse->ReloadQuests). `loaded` is `is_zone_loaded`. What the
    /// init scripts ask that needs the database is left for `quest_flush`.
    pub fn quests_start(&mut self, loaded: bool) {
        let Some(z) = self.zone.as_ref() else { return };
        let (q, m) = self.quest_paths();
        let spells = self.spells.valid();
        let backend = crate::quest_instances::InstanceCfg {
            db: self.db.clone(),
            rules: self.rules.clone(),
            zones: self
                .store
                .zones
                .iter()
                .map(|z| (z.short_name.clone(), z.zoneidnumber as u32))
                .collect(),
        };
        let quests = Quests::unloaded(
            q,
            m,
            &z.short_name,
            z.instance_version as u32,
            spells,
            self.quest_rules(),
            (z.zone_id, z.instance_id, z.long_name.clone()),
            self.hooks.lua_extension(),
            self.metrics.clone(),
            Some(backend),
        );
        quests.set_watch(self.cfg.quest_watch);
        quests.set_own_event_names(self.hooks.lua_own_event_names());
        if !loaded {
            quests.set_loaded(false);
        }
        let bridge = quests.mod_bridge();
        self.quests = Some(quests);
        self.quests_load(false);
        // PathManager: m_lua_mods_path = resolve_path("mods"), next to the server
        if let Some(q) = &self.quests {
            q.set_mods_dir(Some(self.cfg.dir.join("mods")));
        }
        std::sync::Arc::make_mut(&mut self.rules.formula).mods =
            eq_formulas::mods::Mods(Some(bridge));
    }

    /// `parse->ReloadQuests(reset_timers)`: the init scripts, and the encounters they load, act on this zone while
    /// they run. What needs the database is left for `quest_flush`. Returns the load errors.
    pub fn quests_load(&mut self, reset_timers: bool) -> Vec<String> {
        // the init scripts read the clock and the doors too
        self.snap_doors();
        let Some(q) = self.quests.take() else {
            return vec![];
        };
        let (errors, actions) = q.load(Some(self), reset_timers);
        if self.quests.is_none() {
            self.quests = Some(q);
        }
        self.quest_apply(actions);
        errors
    }

    pub(crate) fn quests_set_loaded(&self, loaded: bool) {
        if let Some(q) = self.quests.as_ref() {
            q.set_loaded(loaded);
        }
    }

    /// Hot reload (`#reload quests`): the engine thread keeps running, so quest timers and pending
    /// work survive; the scripts and the Lua state start fresh. Returns the load errors.
    pub fn quests_reload(&mut self) -> Vec<String> {
        self.quests_load(false)
    }

    /// Hot reload of one quest script file. Returns the load errors.
    pub fn quests_reload_file(&mut self, file: PathBuf) -> Vec<String> {
        self.quests
            .as_ref()
            .map(|q| q.reload_file(file))
            .unwrap_or_default()
    }

    /// The zone ends (or restarts): the engine thread stops with its Lua state.
    pub fn quests_stop(&mut self) {
        self.quests = None;
        std::sync::Arc::make_mut(&mut self.rules.formula).mods = eq_formulas::mods::Mods(None);
        self.quest_pending.clear();
        // the spawns that were queued with it are not made either
        if let Ok(mut r) = self.entity.reserved.lock() {
            r.clear();
        }
    }

    /// QuestParserCollection::EventNPC. `init` is the other party (`e.other`), `extra` the C++
    /// extra_pointers (death: corpse, killed npc). Returns the event's result (0 = none).
    /// One event on the script thread, its questions about the zone answered from `self` meanwhile (the
    /// quest engine is lent out for the call, so the answers may change the zone: rolls, numhits).
    fn quest_call(&mut self, make: impl FnOnce(Sender<Back>) -> Req) -> Reply {
        let Some(q) = self.quests.take() else {
            return Reply {
                ret: 0,
                actions: vec![],
            };
        };
        let r = q.call_on(Some(self), make);
        if self.quests.is_none() {
            self.quests = Some(q);
        }
        r
    }

    /// A mob of a mod hook's event table (nil when it is gone).
    pub(crate) fn mod_mob(&self, id: u16) -> eq_quest_lua::ModVal {
        eq_quest_lua::ModVal::Mob(self.mob_entref(id).unwrap_or(EntRef {
            id: 0,
            kind: EntKind::Null,
        }))
    }

    /// `LuaParser::<hook>` (lua_mod.cpp): the Lua mods that define `hook` run with the event table `e`;
    /// `mobs` are the entities it names. None when no mod defines the hook (the zone's own code runs).
    pub(crate) fn mod_hook(
        &mut self,
        hook: &'static str,
        mobs: &[u16],
        e: impl FnOnce(&Server) -> Vec<(&'static str, eq_quest_lua::ModVal)>,
    ) -> Option<eq_quest_lua::ModOut> {
        if !self.quests.as_ref()?.has_mod_hook(hook) {
            return None;
        }
        let e = e(self);
        let mut snap = self.snap_begin();
        for &m in mobs {
            self.snap_add(&mut snap, u32::from(m));
        }
        let out = Arc::new(Mutex::new(eq_quest_lua::ModOut::default()));
        let o = out.clone();
        let r = self.quest_call(|reply| Req::ModHook {
            hook,
            e,
            out: o,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        let out = out.lock().map(|o| o.clone()).unwrap_or_default();
        Some(out)
    }

    /// `parse->EventBot(event, bot, init, data, extra_data, &items)` with the items the event carries (the trade
    /// slots of EVENT_TRADE with null where empty, the item of EVENT_EQUIP_ITEM_BOT / EVENT_UNEQUIP_ITEM_BOT).
    pub(crate) fn quest_event_bot_items(
        &mut self,
        event: Event,
        bot: u16,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        items: Vec<Option<ItemInfo>>,
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        }
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(bot));
        if let Some(i) = init {
            self.snap_add(&mut snap, i.id);
        }
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Bot {
            event,
            npc: u32::from(bot),
            init,
            data,
            extra_data,
            extra: vec![],
            items,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    pub fn quest_event_npc(
        &mut self,
        event: Event,
        npc: u16,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra: &[EntRef],
    ) -> i32 {
        self.quest_event_npc_with(event, npc, None, init, data, extra_data, extra)
    }

    /// `quest_event_npc` for an NPC that is not in the NPC list (anymore): `known` is its state and whether a corpse was made
    /// for it (see `dying_info`).
    #[allow(clippy::too_many_arguments)]
    pub fn quest_event_npc_with(
        &mut self,
        event: Event,
        npc: u16,
        known: Option<(&Npc, bool)>,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra: &[EntRef],
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        };
        // no Lua handler can run for these two (`ConvertLuaEvent`): not worth the snapshot and the thread
        if matches!(event, Event::Aggro | Event::Attack) && !self.hooks.lua_own_event_names() {
            return 0;
        }
        // No handler for this NPC type (`HasQuestSub`): not worth the snapshot and the round trip.
        // Not for bots and mercs (their own scripts) nor the ids `has_quest_sub` and dispatch convert.
        let npc_type = known
            .map(|k| k.0)
            .filter(|n| n.id == npc)
            .or_else(|| self.entity.npcs.get(&npc).map(|n| &**n))
            .filter(|n| n.bot.is_none() && n.merc.is_none() && event.lua_event() == event)
            .map(|n| n.npc_type.npc_id);
        if let (Some(t), Some(q)) = (npc_type, &self.quests)
            && q.cached_npc_sub(t, event) == Some(false)
        {
            return self.skip_event();
        }
        let mut snap = self.snap_begin();
        // (`known` can be another NPC than the event's: the zone controller hears of a dying one)
        if known.is_none_or(|(n, _)| n.id != npc) {
            self.snap_add(&mut snap, npc as u32);
        }
        if let Some(i) = init {
            self.snap_add(&mut snap, i.id);
        }
        for e in extra {
            self.snap_add(&mut snap, e.id);
        }
        // last: a dying NPC's corpse has its entity id, and the script's `self` is the NPC
        if let Some((n, corpse)) = known {
            snap.insert(u32::from(n.id), self.dying_info(n, corpse));
        }
        let (data, extra_v) = (data.to_string(), extra.to_vec());
        // a bot's events are `parse->EventBot`: `bot.lua`, not the NPC scripts
        // (the zone controller's event knows the dying NPC without being about its own scripts)
        let known_npc = known.map(|k| k.0).filter(|n| n.id == npc);
        let is_bot = known_npc
            .or_else(|| self.entity.npcs.get(&npc).map(|n| &**n))
            .is_some_and(|n| n.bot.is_some());
        // a merc's are `parse->EventMerc`: `merc.lua` (a merc is never `IsBot()`)
        let is_merc = !is_bot
            && known_npc
                .or_else(|| self.entity.npcs.get(&npc).map(|n| &**n))
                .is_some_and(|n| n.merc.is_some());
        // set before the call: what the script says goes out while it still runs
        let departed = known_npc.map(|n| {
            let name = clean_mob_name(&String::from_utf8_lossy(&n.name));
            (npc, name, [n.position[0], n.position[1], n.position[2]])
        });
        let before = std::mem::replace(&mut self.quest_prox.departed, departed);
        let r = if is_merc {
            self.quest_call(|reply| Req::Merc {
                event,
                npc: npc as u32,
                init,
                data,
                extra_data,
                extra: extra_v,
                snap,
                reply,
            })
        } else if is_bot {
            self.quest_call(|reply| Req::Bot {
                event,
                npc: npc as u32,
                init,
                data,
                extra_data,
                extra: extra_v,
                items: vec![],
                snap,
                reply,
            })
        } else {
            self.quest_call(|reply| Req::Npc {
                event,
                npc: npc as u32,
                init,
                data,
                extra_data,
                extra: extra_v,
                trade: None,
                snap,
                reply,
            })
        };
        self.quest_apply(r.actions);
        self.quest_prox.departed = before;
        // asked after the event ran, so the scripts load in an event
        if let (Some(t), Some(q)) = (npc_type, &self.quests) {
            q.npc_has_sub_cached(t, event, || self.snap_begin());
        }
        r.ret
    }

    /// EVENT_LOOT_ZONE of the zone controller NPC `npc`: `looter` takes `item` from `corpse`.
    pub(crate) fn quest_event_npc_loot_zone(
        &mut self,
        npc: u16,
        looter: u16,
        data: &str,
        item: eq_quest_lua::ItemInfo,
        corpse: EntRef,
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        self.snap_add(&mut snap, u32::from(looter));
        self.snap_add(&mut snap, corpse.id);
        let init = Some(EntRef::client(u32::from(looter)));
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::NpcLootZone {
            npc: u32::from(npc),
            init,
            data,
            item,
            corpse,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// EVENT_LOOT_ADDED: `NPC::AddLootDrop` put an item on the NPC (already in the NPC list)
    pub(crate) fn quest_event_loot_added(
        &mut self,
        npc: u16,
        item_id: u32,
        charges: u16,
        augs: [u32; 6],
    ) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let type_id = self.entity.npcs.get(&npc).map_or(0, |n| n.npc_type.npc_id);
        let has = q.npc_has_sub_cached(type_id, Event::LootAdded, || {
            let mut snap = self.snap_begin();
            self.snap_add(&mut snap, u32::from(npc));
            snap
        });
        if !has {
            return;
        }
        let Some(data) = self.get_item(item_id) else {
            return;
        };
        let item = eq_quest_lua::ItemInfo {
            id: item_id,
            charges: i32::from(charges),
            name: crate::item_data::ItemDataExt::name(&*data),
            stackable: data.Stackable != 0,
            ext: None,
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        let r = self.quest_call(|reply| Req::NpcLoot {
            npc: u32::from(npc),
            item,
            augments: augs,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
    }

    /// EVENT_TRADE: `from` handed `trade` to the NPC.
    pub fn quest_event_trade(&mut self, npc: u16, from: u16, trade: TradeData) -> i32 {
        if self.quests.is_none() {
            return 0;
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(npc));
        self.snap_add(&mut snap, u32::from(from));
        let r = self.quest_call(|reply| Req::Npc {
            event: Event::Trade,
            npc: npc as u32,
            init: Some(EntRef::client(from as u32)),
            data: String::new(),
            extra_data: 0,
            extra: vec![],
            trade: Some(trade),
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// QuestParserCollection::EventPlayer.
    /// The quest events a client function queued (AA points and AA experience gained)
    /// The experience gain message of `Client::SetEXP`: with `Character:ShowExpValues` the amounts
    /// (1) and the percent of the level (2), else the stock string (party, raid, hot zone bonus).
    pub(crate) fn send_exp_message(&mut self, id: u16) {
        const GAIN_XP: u32 = 138;
        const GAIN_GROUPXP: u32 = 139;
        const GAIN_RAIDEXP: u32 = 5085;
        const CHAT_EXPERIENCE: u32 = 334;
        let Some((exp, aa)) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.combat.exp_gain.take())
        else {
            return;
        };
        let show = self.rules.i("Character:ShowExpValues");
        let hotzone = self.zone.as_ref().is_some_and(|z| z.is_hotzone);
        let name = self.name_of(id);
        let grouped = self
            .groups
            .get_group_by_client_name(&name)
            .is_some_and(|g| g.count() > 1);
        let raided = self.raid_of_client(id).is_some();
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let r = &self.rules.formula;
        let f = self.rules.f();
        let level_exp = f
            .exp_for_level(&m, r, u16::from(c.level) + 1)
            .saturating_sub(f.exp_for_level(&m, r, u16::from(c.level)));
        let exp_percent = exp as f32 / level_exp.max(1) as f32 * 100.0;
        let aa_percent = aa as f32 / self.rules.i("AA:ExpPerPoint").max(1) as f32 * 100.0;
        let (amount, percent) = exp_amount_texts(show, exp, aa, exp_percent, aa_percent);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let (kind, text) = if grouped {
            ("party ", "You gain party experience (with a bonus)!")
        } else if raided {
            ("raid ", "You gained raid experience (with a bonus)!")
        } else {
            ("", "You gain experience (with a bonus)!")
        };
        if show > 0 {
            c.message(
                CHAT_EXPERIENCE,
                &format!("You have gained {amount} {kind}experience! {percent}"),
            );
        } else if hotzone {
            c.message(CHAT_EXPERIENCE, text);
        } else {
            c.message_string(
                CHAT_EXPERIENCE,
                if grouped {
                    GAIN_GROUPXP
                } else if raided {
                    GAIN_RAIDEXP
                } else {
                    GAIN_XP
                },
            );
        }
    }

    /// `Client::SetEXP` when the experience goes down: the lose message (`Character:ShowExpValues`
    /// 1 adds the amount, 2 the percent of the level too). `span` is the experience of the level.
    pub(crate) fn send_exp_lost_message(&mut self, id: u16, lost: u64, span: u64) {
        const CHAT_YELLOW: u32 = 15;
        let show = self.rules.i("Character:ShowExpValues");
        let pct = lost as f32 / span.max(1) as f32 * 100.0;
        let text = if show == 1 && lost > 0 {
            format!("You have lost {lost} experience.")
        } else if show == 2 && lost > 0 {
            format!("You have lost {lost} experience. ({pct:.3}%)")
        } else {
            "You have lost experience.".to_string()
        };
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(CHAT_YELLOW, &text);
        }
    }

    pub(crate) fn flush_client_events(&mut self, client: u16) {
        self.send_exp_message(client);
        if let Some(c) = self.entity.clients.get_mut(&client) {
            let points = std::mem::take(&mut c.combat.aa_points_gained);
            if points > 0 && self.rules.b("QueryServ:PlayerLogAARate") {
                let q = aa_rate_query(c.character_id, points);
                self.qs_send_query(&q);
            }
        }
        let events = self
            .entity
            .clients
            .get_mut(&client)
            .map(|c| std::mem::take(&mut c.pending_events))
            .unwrap_or_default();
        for (event, data) in events {
            self.quest_event_player(event, client, &data);
        }
    }

    pub fn quest_event_player(&mut self, event: Event, client: u16, data: &str) -> i32 {
        self.quest_event_player_with(event, client, data, None, None)
    }

    /// EventPlayer with the extra pointers some events carry (loot: item and corpse, click door: the door).
    pub fn quest_event_player_with(
        &mut self,
        event: Event,
        client: u16,
        data: &str,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.quest_event_player_ex(event, client, data, 0, item, other)
    }

    /// EventPlayer with the event's `extra_data` (the recipe id of a combine) and extra pointers.
    pub fn quest_event_player_ex(
        &mut self,
        event: Event,
        client: u16,
        data: &str,
        extra_data: u32,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.quest_event_player_items(event, client, data, extra_data, item, other, vec![])
    }

    /// A skipped event sends no snapshot, but a Lua mod hook still reads the clock and doors of the last one.
    fn skip_event(&self) -> i32 {
        let mods = |q: &Quests| q.mod_hooks.lock().is_ok_and(|m| !m.is_empty());
        if self.quests.as_ref().is_some_and(mods) {
            self.snap_doors();
        }
        0
    }

    /// [`quest_event_player_ex`](Self::quest_event_player_ex) with the further items of an augment event.
    #[allow(clippy::too_many_arguments)]
    pub fn quest_event_player_items(
        &mut self,
        event: Event,
        client: u16,
        data: &str,
        extra_data: u32,
        item: Option<ItemInfo>,
        other: Option<EntRef>,
        extra_items: Vec<ItemInfo>,
    ) -> i32 {
        // no player handler for it: not worth the snapshot and the round trip
        if self.quests.as_ref().is_none_or(|q| {
            q.cached_player_sub(event) == Some(false)
                && !(event == Event::Command && q.is_script_command(data))
        }) {
            return self.skip_event();
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, u32::from(client));
        if let Some(o) = other {
            self.snap_add(&mut snap, o.id);
        }
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Player {
            event,
            client: client as u32,
            data,
            extra_data,
            item,
            other,
            extra_items,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        if let Some(q) = &self.quests {
            q.learn_player_sub(event);
        }
        r.ret
    }

    /// A dying NPC as the death events see it (the C++ death code, attack.cpp): its hate list is wiped (`WipeHateList()` runs in both
    /// branches, so it is not engaged either), and when a corpse was made it is out of `npc_list` with its id zeroed
    /// (`RemoveNPC` + `SetID(0)`, the corpse branch only; a pet, a swarm pet, a merchant or an NPC killed by an NPC keeps both).
    fn dying_info(&self, n: &Npc, corpse: bool) -> EntInfo {
        let mut info = self.npc_info(n);
        info.id_zeroed = corpse;
        if corpse {
            // `e.corpse` shares the id: it answers to the corpse's name
            let name = crate::death::corpse_name(n, b'`');
            info.corpse_name = String::from_utf8_lossy(&name).into_owned();
        }
        info.hate_list.clear();
        info.hate_entries.clear();
        info.engaged = false;
        info
    }

    /// `parse->ZoneHasQuestSub(event)` and `parse->EventZone(event, zone, data, extra_data, args)`: the
    /// zone script's result (0 when there is no script). The entities the args name are put in the
    /// snapshot.
    pub(crate) fn quest_event_zone(
        &mut self,
        event: Event,
        data: &str,
        extra_data: u32,
        args: eq_quest_lua::ZoneArgs,
    ) -> i32 {
        self.quest_event_zone_with(event, data, extra_data, args, None)
    }

    /// [`quest_event_zone`](Self::quest_event_zone) for an NPC that is not in the NPC list (a dying
    /// one): `known` is its state.
    pub(crate) fn quest_event_zone_with(
        &mut self,
        event: Event,
        data: &str,
        extra_data: u32,
        args: eq_quest_lua::ZoneArgs,
        known: Option<(&Npc, bool)>,
    ) -> i32 {
        let Some(q) = self.quests.as_ref() else {
            return 0;
        };
        if !q.zone_has_sub(event) {
            return 0;
        }
        let mut snap = self.snap_begin();
        for r in [args.other, args.corpse, args.killed].into_iter().flatten() {
            self.snap_add(&mut snap, r.id);
        }
        if let Some((n, corpse)) = known {
            snap.insert(u32::from(n.id), self.dying_info(n, corpse));
        }
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Zone {
            event,
            data,
            extra_data,
            args,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// `parse->SpellHasQuestSub(spell_id, event)`.
    pub(crate) fn quest_spell_has_sub(&self, spell_id: u16, event: Event) -> bool {
        self.quests
            .as_ref()
            .is_some_and(|q| q.spell_has_sub(u32::from(spell_id), event))
    }

    /// `parse->EventSpell(event, mob, client, spell_id, data, 0)`: `target` is the mob the event is
    /// about (the client of the client events, the NPC of the NPC ones).
    pub(crate) fn quest_event_spell(
        &mut self,
        event: Event,
        target: u16,
        spell_id: u16,
        data: &str,
    ) -> i32 {
        // what a test reads to tell the BOT events from the NPC ones (both run the same script handler)
        #[cfg(test)]
        RAISED_SPELL_EVENTS.with(|v| v.borrow_mut().push(event));
        if self.quests.is_none() {
            return 0;
        };
        let target = if self.entity.clients.contains_key(&target) {
            EntRef::client(u32::from(target))
        } else {
            EntRef::npc(u32::from(target))
        };
        let mut snap = self.snap_begin();
        self.snap_add(&mut snap, target.id);
        let data = data.to_string();
        let r = self.quest_call(|reply| Req::Spell {
            event,
            target,
            spell_id: u32::from(spell_id),
            data,
            snap,
            reply,
        });
        self.quest_apply(r.actions);
        r.ret
    }

    /// QuestManager::Process (timers), once per zone loop pass.
    pub async fn quest_process(&mut self) {
        self.quest_poll_state_events();
        for (client, mob, tasks, ignore_cooldown) in
            std::mem::take(&mut self.pending_task_selectors)
        {
            // TaskQuestSetSelector's cooldown comes before SharedTaskSelector's checks
            let cooling = !ignore_cooldown && self.has_task_request_cooldown(client);
            if !cooling && self.shared_task_member_has_task(client).await {
                continue;
            }
            self.prefetch_shared_task_levels(client).await;
            self.handle_task_quest_set_selector(client, mob, &tasks, ignore_cooldown);
        }
        // STimerList: each signal whose time has come goes to every NPC of its type
        // (EntityList::SignalMobsByNPCID), in the order the scripts sent them
        if !self.signal_timers.is_empty() {
            let now = std::time::Instant::now();
            let (due, wait): (Vec<_>, Vec<_>) =
                self.signal_timers.drain(..).partition(|t| t.0 <= now);
            self.signal_timers = wait;
            for (_, npc_type, signal) in due {
                let mut ids: Vec<u16> = self
                    .entity
                    .npcs
                    .values()
                    .filter(|n| n.npc_type.npc_id == npc_type)
                    .map(|n| n.id)
                    .collect();
                ids.sort_unstable();
                for id in ids {
                    self.quest_event_npc(Event::Signal, id, None, &signal.to_string(), 0, &[]);
                }
            }
        }
        if self.quests.as_ref().is_some_and(|q| q.timer_due()) {
            // the timers that fire name their own mobs: the script thread asks for them
            let snap = self.snap_begin();
            if self.quests.is_some() {
                let r = self.quest_call(|reply| Req::Timers { snap, reply });
                self.quest_apply(r.actions);
            }
        }
        self.quest_flush().await;
    }

    /// A mob left the zone: its quest timers go (QuestManager drops timers of missing mobs).
    pub fn quest_mob_removed(&mut self, id: u16) {
        self.quest_prox_removed(id);
        // (also for a mob without timers: its entity variables go with it)
        if let Some(q) = self.quests.as_ref() {
            q.bridge.forget(id);
            if let Ok(t) = q.tx.lock() {
                let _ = t.send(Req::StopTimers(id as u32));
            }
        }
    }

    /// A client got a new entity id (its death; the corpse keeps the old one): what the quest side keeps
    /// for it by id follows it.
    pub(crate) fn quest_client_rekeyed(&mut self, old: u16, new: u16) {
        self.quest_prox_rekey(old, new);
        self.handin_rekey(old, new);
        if let Some(q) = self.quests.as_ref() {
            q.bridge.rekey(old, new);
            if let Ok(t) = q.tx.lock() {
                let _ = t.send(Req::RekeyClient(u32::from(old), u32::from(new)));
            }
        }
    }

    /// Does what a script asked for. Chat lines go out now; items need the database, so they wait
    /// for `quest_flush` (the events fire from synchronous code too, e.g. NPC spawn).
    pub(crate) fn quest_apply(&mut self, actions: Vec<Action>) {
        let promised = self.entity.pending_npcs();
        let pending = |id: u32| promised.iter().any(|&(p, _)| u32::from(p) == id);
        for a in actions {
            match a {
                // said by (or to) an NPC still being made: it waits behind the spawn, and the chat after it waits
                // too, so the lines keep their order
                Action::Say(id, _)
                | Action::Emote(id, _)
                | Action::Shout(id, _)
                | Action::Message(id, ..)
                    if pending(id) || self.quest_pending.iter().any(Action::is_chat) =>
                {
                    // the NPC of a death event is gone by the flush: its line waits under its name
                    let departed = (self.quest_prox.departed.as_ref())
                        .filter(|d| u32::from(d.0) == id && !matches!(a, Action::Message(..)));
                    self.quest_pending.push(match departed {
                        Some(d) => {
                            let listeners = self.quest_prox.departed_listeners.clone();
                            Action::Left(Box::new((d.clone(), a, listeners)))
                        }
                        None => a,
                    })
                }
                // GENERIC_SAY / GENERIC_EMOTE through MessageCloseString(dist 200, type 10)
                Action::Var(w) => match w {
                    VarWrite::Entity(id, name, Some(v)) => {
                        self.quest_prox.npc_vars.insert((id, name), v);
                    }
                    VarWrite::Entity(id, name, None) => {
                        self.quest_prox.npc_vars.remove(&(id, name));
                    }
                    VarWrite::EntityClear(id) => {
                        self.quest_prox.npc_vars.retain(|(m, _), _| *m != id);
                    }
                    VarWrite::Zone(name, Some(v)) => {
                        self.quest_prox.zone_vars.insert(name, v);
                    }
                    VarWrite::Zone(name, None) => {
                        self.quest_prox.zone_vars.remove(&name);
                    }
                    VarWrite::ZoneClear => self.quest_prox.zone_vars.clear(),
                },
                // Lua_Door: what a script changes about a door is there for the click that raised the event.
                // (The save is async and waits; what follows it waits too, so it saves what C++ saves. So does
                // eq.create_door, and EntityList::CreateDoor reads the doors again: a change after it waits, or is lost.)
                Action::Do(HostAction::DoorOp { door_id, op })
                    if op != eq_quest_lua::DoorOp::CreateDatabaseEntry
                        && !self.quest_pending.iter().any(|p| match p {
                            Action::Do(HostAction::DoorOp {
                                door_id: d,
                                op: eq_quest_lua::DoorOp::CreateDatabaseEntry,
                            }) => *d == door_id,
                            p => matches!(p, Action::Do(HostAction::CreateDoor { .. })),
                        }) =>
                {
                    self.quest_door_op(door_id, op)
                }
                Action::Say(id, msg) => {
                    if self.rules.b("Chat:QuestDialogueUsesDialogueWindow") {
                        self.say_in_dialogue_windows(id as u16, &msg);
                    } else {
                        self.mob_message_close(id as u16, 200.0, 10, 1032, &msg);
                    }
                }
                // Mob::Emote: GENERIC_EMOTE to the clients within 200
                Action::Emote(id, msg) => self.mob_message_close(id as u16, 200.0, 10, 1036, &msg),
                // Mob::Shout: GENERIC_SHOUT to every client
                // EntityList::MessageString (Mob::Shout: GENERIC_SHOUT to every client)
                Action::Shout(id, msg) => {
                    let name = self.mob_clean_name(id as u16);
                    let args: [&[u8]; 2] = [name.as_bytes(), msg.as_bytes()];
                    // GENERIC_SHOUT through MessageString: every client, Chat::Shout
                    for c in self.entity.clients.values_mut() {
                        c.message_string_args(262, 1034, &args);
                    }
                }
                Action::Message(id, ty, msg) => {
                    // Mob::Message of a client with Chat:QuestDialogueUsesDialogueWindow: a dialogue window
                    if self.rules.b("Chat:QuestDialogueUsesDialogueWindow")
                        && self.entity.clients.contains_key(&(id as u16))
                    {
                        self.dialogue_window(id as u16, &msg);
                    } else if let Some(c) = self.entity.clients.get_mut(&(id as u16)) {
                        c.message(ty, &msg);
                    }
                }
                Action::TaskSelector {
                    client_id,
                    mob_id,
                    tasks,
                    ignore_cooldown,
                } => {
                    // a shared task list waits for the request's levels from the database (quest_process);
                    // the others open now
                    let shared = tasks.iter().any(|&t| {
                        self.tasks
                            .get_task(t)
                            .is_some_and(|k| k.type_ == crate::tasks::TaskType::Shared)
                    });
                    if tasks.is_empty() {
                        // TaskQuestSetSelector says nothing for no tasks
                    } else if shared {
                        self.pending_task_selectors.push((
                            client_id as u16,
                            mob_id as u16,
                            tasks,
                            ignore_cooldown,
                        ));
                    } else {
                        self.handle_task_quest_set_selector(
                            client_id as u16,
                            mob_id as u16,
                            &tasks,
                            ignore_cooldown,
                        )
                    }
                }
                Action::AddExp(..)
                | Action::Summon(..)
                | Action::Do(_)
                | Action::AssignTask { .. }
                | Action::SpeakWith(..)
                | Action::DzWritten(..)
                | Action::DzLockoutRows(..)
                | Action::Left(..) => self.quest_pending.push(a),
            }
        }
    }

    /// A line `id` said that still waits behind a spawn outlives `id` (the C++ said it at once): it keeps its place
    /// in the queue, with the name and position `id` leaves from.
    pub(crate) fn quest_keep_lines_of(&mut self, id: u16) {
        let pos = (self.entity.npcs.get(&id).map(|n| n.position))
            .or_else(|| self.entity.clients.get(&id).map(|c| c.position));
        let Some(p) = pos else {
            return;
        };
        let name = self.mob_clean_name(id);
        // asked now: the targets are cleared before the flush
        let listeners = self.dialogue_listeners(id, [p[0], p[1], p[2]]);
        for a in &mut self.quest_pending {
            if matches!(a, Action::Say(who, _) | Action::Shout(who, _) | Action::Emote(who, _)
                if *who == u32::from(id))
            {
                let line = std::mem::replace(a, Action::Var(VarWrite::ZoneClear));
                let from = (id, name.clone(), [p[0], p[1], p[2]]);
                *a = Action::Left(Box::new((from, line, listeners.clone())));
            }
        }
    }

    pub(crate) fn mob_clean_name(&self, id: u16) -> String {
        if let Some((_, name, _)) = self.quest_prox.departed.as_ref().filter(|d| d.0 == id) {
            name.clone()
        } else if let Some(n) = self.entity.npcs.get(&id) {
            clean_mob_name(&String::from_utf8_lossy(&n.name))
        } else if let Some(c) = self.entity.clients.get(&id) {
            clean_mob_name(&String::from_utf8_lossy(&c.name))
        } else {
            String::new()
        }
    }

    /// `Mob::Say` with `Chat:QuestDialogueUsesDialogueWindow`: every client within 200 units that targets the
    /// speaker gets the text as a dialogue window, nobody else hears it.
    pub(crate) fn say_in_dialogue_windows(&mut self, talker: u16, msg: &str) {
        let Some(pos) = self
            .quest_prox
            .departed
            .as_ref()
            .filter(|d| d.0 == talker)
            .map(|(_, _, p)| [p[0], p[1], p[2], 0.0])
            .or_else(|| self.entity.npcs.get(&talker).map(|n| n.position))
            .or_else(|| self.entity.clients.get(&talker).map(|c| c.position))
        else {
            return;
        };
        let mut listeners = std::mem::take(&mut self.quest_prox.departed_listeners);
        if listeners.is_empty() {
            listeners = self.dialogue_listeners(talker, [pos[0], pos[1], pos[2]]);
        }
        for id in listeners {
            self.dialogue_window(id, msg);
        }
    }

    fn dialogue_listeners(&self, talker: u16, pos: [f32; 3]) -> Vec<u16> {
        self.entity
            .clients
            .iter()
            .filter(|(_, c)| {
                c.combat.target == Some(talker)
                    && (0..3)
                        .map(|k| (c.position[k] - pos[k]).powi(2))
                        .sum::<f32>()
                        <= 200.0 * 200.0
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// EntityList::MessageCloseString(sender, false, dist, type, string_id, clean name, msg).
    pub(crate) fn mob_message_close(
        &mut self,
        sender: u16,
        dist: f32,
        typ: u32,
        string_id: u32,
        msg: &str,
    ) {
        let departed = self.quest_prox.departed.as_ref().filter(|d| d.0 == sender);
        let pos = if let Some((_, _, p)) = departed {
            [p[0], p[1], p[2], 0.0]
        } else if let Some(n) = self.entity.npcs.get(&sender) {
            n.position
        } else if let Some(c) = self.entity.clients.get(&sender) {
            c.position
        } else {
            return;
        };
        let name = self.mob_clean_name(sender);
        let args: [&[u8]; 2] = [name.as_bytes(), msg.as_bytes()];
        let d2 = dist * dist;
        for c in self.entity.clients.values_mut() {
            let (dx, dy, dz) = (
                c.position[0] - pos[0],
                c.position[1] - pos[1],
                c.position[2] - pos[2],
            );
            if dx * dx + dy * dy + dz * dz <= d2 {
                c.message_string_args(typ, string_id, &args);
            }
        }
    }

    /// Client::AddLevelBasedExp: percent of the experience of the level (capped at `max_level`, 0 = the client's
    /// level) as quest experience, times the zone's `level_exp_mod` of the client's level with
    /// `Zone:LevelBasedEXPMods` unless `ignore_mods` (`TaskSystem:ExpRewardsIgnoreLevelBasedEXPMods` for a task
    /// reward).
    pub(crate) async fn client_add_level_based_exp(
        &mut self,
        id: u16,
        percent: u8,
        max_level: u8,
        ignore_mods: bool,
        source: u8,
    ) {
        let mod_of = |s: &Self, level: u8| {
            if s.rules.b("Zone:LevelBasedEXPMods") && !ignore_mods {
                s.zone
                    .as_ref()
                    .and_then(|z| z.level_exp_mod.get(&level))
                    .map(|e| f64::from(e.0))
                    .filter(|m| *m != 0.0)
            } else {
                None
            }
        };
        let award = self.entity.clients.get(&id).map(|c| {
            let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
            let (f, r) = (self.rules.f(), self.rules.formula_rules());
            let max = if max_level == 0 || c.level < max_level {
                u16::from(c.level)
            } else {
                u16::from(max_level)
            };
            let (hi, lo) = (f.exp_for_level(&m, r, max + 1), f.exp_for_level(&m, r, max));
            let award = u64::from(hi.wrapping_sub(lo)) * u64::from(percent.min(100)) / 100;
            (award, c.level)
        });
        if let Some((mut a, level)) = award {
            if let Some(m) = mod_of(self, level) {
                a = (a as f64 * m) as u64;
            }
            let fin = f64::from(self.rules.r("Character:FinalExpMultiplier"));
            if fin >= 0.0 {
                a = (a as f64 * fin) as u64;
            }
            // SetEXP(exp + award): the quest experience skips the kill formulas
            let total = u64::from(self.entity.clients.get(&id).map_or(0, |c| c.pp.exp)) + a;
            self.client_set_exp(id, total.min(u64::from(u32::MAX)) as u32, source)
                .await;
        }
    }

    /// Client::AddEXP(ExpSource::Quest, exp): the same path as kill experience (con 0xFF = none),
    /// then SetEXP's GAIN_XP message, the level-ups (`apply_exp`) and the evolving items (`process_evolve_exp`).
    pub(crate) async fn client_add_exp(&mut self, id: u16, exp: u32) {
        self.client_add_exp_con(id, exp, 0xFF, crate::death::EXP_SOURCE_QUEST)
            .await;
    }

    /// `Client::AddEXP(source, exp, conlevel)`: `consider` is the con level of the kill (0xFF: none).
    pub(crate) async fn client_add_exp_con(&mut self, id: u16, exp: u32, consider: u8, source: u8) {
        self.client_add_exp_rez(id, exp, consider, source, false)
            .await;
    }

    /// `Client::AddEXP(source, exp, conlevel, resexp)`
    pub(crate) async fn client_add_exp_rez(
        &mut self,
        id: u16,
        exp: u32,
        consider: u8,
        source: u8,
        resexp: bool,
    ) {
        let Some(zone) = &self.zone else { return };
        let z = eq_formulas::exp::ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            ..Default::default()
        };
        let Some(c) = self
            .entity
            .clients
            .get_mut(&id)
            .filter(|c| c.exp_enabled && c.data_loaded)
        else {
            crate::log!(
                Debug,
                "[Exp] client_add_exp early return: client {} not found or exp disabled/not loaded",
                id
            );
            return;
        };
        let (old_level, old_exp) = (c.level, c.pp.exp);
        if crate::death::apply_exp_rez(
            c,
            &self.combat_data,
            &self.rules,
            &zone.exp_zone(&z, c.level),
            exp as u64,
            (source, consider),
            0,
            Default::default(),
            resexp,
        ) {
            self.client_exp_changed(id, old_level, old_exp).await;
            self.process_evolve_exp(id, None).await;
            self.flush_client_events(id);
            self.client_save_character_data(id).await;
        }
    }

    /// `quest_flush` on the heap, for a caller deep in the zone boot or a command: `Box::pin` builds the future
    /// on the stack of the function it is written in, so here that frame is gone before the flush runs.
    pub(crate) fn quest_flush_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.quest_flush())
    }

    /// The scripts' item summons (Client::SummonItem): need the database, so they run here.
    pub async fn quest_flush(&mut self) {
        if let Some(a) = self.quests.as_ref().map(Quests::take_mod_actions)
            && !a.is_empty()
        {
            self.quest_apply(a);
        }
        self.trade_flush_returns().await;
        // a script's own actions may raise events (signals): a few rounds at most
        for _ in 0..8 {
            if self.quest_pending.is_empty() {
                break;
            }
            self.quest_flush_once().await;
        }
        // only now: an NPC made meanwhile must not get the id that actions still queued name
        for id in std::mem::take(&mut self.quest_failed_spawns) {
            self.entity.release_reserved(id);
            self.quest_mob_removed(id);
        }
        if self.quest_pending.is_empty() {
            self.quest_prox.stat_events.clear();
        }
    }

    async fn quest_flush_once(&mut self) {
        for a in std::mem::take(&mut self.quest_pending) {
            if let Action::Do(h) = a {
                // upstream runs an event raised by an earlier action at once (EVENT_TASK_COMPLETE, a signal): the coin
                // it gives counts for the hand-in's note, so it is done before what was not used goes back
                if matches!(h, eq_quest_lua::HostAction::ReturnHandin { .. }) {
                    for _ in 0..8 {
                        if self.quest_pending.is_empty() {
                            break;
                        }
                        Box::pin(self.quest_flush_once()).await;
                    }
                }
                Box::pin(self.quest_do(h)).await;
            } else if let Action::DzWritten(w) = a {
                let (dz, op, lockout) = *w;
                self.dz_written(&dz, &op, lockout).await;
            } else if let Action::DzLockoutRows(characters) = a {
                self.dz_lockout_written(&characters).await;
            } else if let Action::AddExp(id, exp) = a {
                self.client_add_exp(id as u16, exp).await;
            } else if let Action::Summon(id, it) = a {
                let augs = [
                    it.augments[0],
                    it.augments[1],
                    it.augments[2],
                    it.augments[3],
                    it.augments[4],
                    0,
                ];
                // to_slot -1 = SlotCursor, no ornament
                self.summon_item(
                    id as u16,
                    it.item_id,
                    it.charges,
                    augs,
                    it.attuned,
                    u16::try_from(it.to_slot)
                        .unwrap_or(crate::inventory_profile::invslot::slotCursor as u16),
                    (0, 0, 0),
                )
                .await;
            } else if let Action::AssignTask {
                client_id,
                mob_id,
                task_id,
                enforce_level_requirement,
            } = a
            {
                self.handle_assign_task(
                    client_id as u16,
                    mob_id as u16,
                    task_id,
                    enforce_level_requirement,
                )
                .await;
            } else if let Action::Left(l) = a {
                // as for the NPC of a death event: said under its name, from where it stood
                let (from, line, listeners) = *l;
                let before = self.quest_prox.departed.replace(from);
                self.quest_prox.departed_listeners = listeners;
                self.quest_apply(vec![line]);
                self.quest_prox.departed_listeners.clear();
                self.quest_prox.departed = before;
            } else if a.is_chat() {
                self.quest_apply(vec![a]);
            } else if let Action::SpeakWith(client_id, _, npc) = a
                && self.handle_task_speak_with(client_id as u16, npc).await
            {
                self.npc_do_quest_pause(npc, client_id as u16);
            }
        }
    }

    /// The EVENT_SAY of Client::ChannelMessageReceived: the player scripts, then the targeted NPC
    /// when it is within Range:Say and not engaged (EventBotMercNPC -> EventNPC).
    pub fn quest_say(&mut self, id: u16, message: &[u8], language: u8) {
        if self.quests.is_none() {
            return;
        }
        let msg = eq_db_repos::latin1_decode(message);
        self.quest_event_player(Event::Say, id, &msg);
        self.quest_proximity_say(id, &msg, language);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (pos, target) = (c.position, c.combat.target.unwrap_or(0));
        let Some(t) = self.entity.npcs.get(&target) else {
            return;
        };
        // DistanceNoZ <= Range:Say, and `!IsInvisible(t)`: the NPC has to see who talks
        let range = self.rules.i("Range:Say") as f32;
        let (dx, dy) = (pos[0] - t.position[0], pos[1] - t.position[1]);
        if (dx * dx + dy * dy).sqrt() > range || self.is_invisible_to(id, target) {
            return;
        }
        let npc_type_id = t.npc_type.npc_id;
        // an engaged NPC gets EVENT_AGGRO_SAY instead of EVENT_SAY, and nothing of the hail follow-ups
        if t.is_engaged() {
            // the handler of `EVENT_AGGRO_SAY` is `handle_npc_event_say`: it pauses the NPC too
            self.quest_say_pause(target, id, npc_type_id, Event::AggroSay);
            self.quest_event_npc(
                Event::AggroSay,
                target,
                Some(EntRef::client(id as u32)),
                &msg,
                language as u32,
                &[],
            );
            return;
        }
        self.quest_say_pause(target, id, npc_type_id, Event::Say);
        self.quest_event_npc(
            Event::Say,
            target,
            Some(EntRef::client(id as u32)),
            &msg,
            language as u32,
            &[],
        );
        self.quest_pending
            .push(Action::SpeakWith(id as u32, npc_type_id, target));
    }

    /// `handle_npc_event_say`: the NPC pauses for the speaker only when a script of it (or the global NPC
    /// script) handles the say; the task speak-with update pauses it on its own.
    fn quest_say_pause(&mut self, npc: u16, speaker: u16, npc_type_id: u32, event: Event) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let has = q.npc_has_sub_cached(npc_type_id, event, || {
            let mut snap = self.snap_begin();
            self.snap_add(&mut snap, u32::from(npc));
            snap
        });
        if has {
            self.npc_do_quest_pause(npc, speaker);
        }
    }

    fn killer_ref(&self, killer: Option<u16>) -> Option<EntRef> {
        killer.map(|k| {
            if self.entity.clients.contains_key(&k) {
                EntRef::client(k as u32)
            } else {
                EntRef::npc(k as u32)
            }
        })
    }

    /// EVENT_DEATH of NPC::Death: the NPC is still in the zone. A non-zero result from a script
    /// stops the death (the caller leaves the NPC alive at 0 hp, as upstream does).
    pub fn quest_npc_death(
        &mut self,
        npc: u16,
        killer: Option<u16>,
        hit: &eq_formulas::combat::DamageHitInfo,
        spell: Option<u16>,
    ) -> i32 {
        if self.quests.is_none() {
            return 0;
        }
        let k = killer.unwrap_or(0);
        // "killer damage spell skill": no corpse yet; a swing's spell is SPELL_UNKNOWN
        let spell = spell.unwrap_or(0xFFFF);
        let data = format!("{k} {} {spell} {}", hit.damage_done, hit.skill);
        // `killer_mob->GetOwnerOrSelf()` (attack.cpp:2480): a pet's kill is its owner's, the data names the pet
        let init = self.killer_ref(killer.map(|k| self.owner_or_self(k)));
        self.quest_event_npc(Event::Death, npc, init, &data, 0, &[])
    }

    /// EVENT_KILLED_MERIT of NPC::Death (`Client::GetRaidOrGroupOrSelf(true)` of the client that
    /// got the experience): the NPC's script is told about each member, data "killed". `n` is the
    /// NPC, already out of the NPC list.
    pub fn quest_npc_killed_merit(&mut self, n: &Npc, winner: u16, corpse: bool) {
        if self.quests.is_none() {
            return;
        }
        for m in self.raid_group_or_self_clients(winner) {
            self.quest_event_npc_with(
                Event::KilledMerit,
                n.id,
                Some((n, corpse)),
                Some(EntRef::client(u32::from(m))),
                "killed",
                0,
                &[],
            );
        }
    }

    /// `Client::GetRaidOrGroupOrSelf(true)`: the raid's clients in this zone, else the group's,
    /// else the client.
    pub(crate) fn raid_group_or_self_clients(&self, id: u16) -> Vec<u16> {
        let Some(name) = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return vec![];
        };
        let ids = |names: Vec<String>| -> Vec<u16> {
            names
                .iter()
                .filter_map(|n| self.entity.by_name(n.as_bytes()))
                .filter(|i| self.entity.clients.contains_key(i))
                .collect()
        };
        if let Some(r) = self.raids.by_member(&name) {
            return ids(r.members.iter().map(|m| m.name.clone()).collect());
        }
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            return ids(g.members.iter().map(|m| m.name.clone()).collect());
        }
        vec![id]
    }

    /// EVENT_DEATH_COMPLETE of NPC::Death: `n` is the NPC, already out of the NPC list;
    /// `corpse` the corpse entity id when one was made. `slayer` is the `owner_or_self` NPC::Death took of the killer
    /// before anything died (attack.cpp:2480): the initiator here and of EVENT_DEATH_ZONE, while the data names the killer.
    pub fn quest_npc_death_complete(
        &mut self,
        n: &Npc,
        killer: Option<u16>,
        slayer: Option<u16>,
        hit: &eq_formulas::combat::DamageHitInfo,
        corpse: Option<u16>,
        spell: Option<u16>,
    ) {
        if self.quests.is_none() {
            self.quest_mob_removed(n.id);
            return;
        }
        let k = killer.unwrap_or(0);
        // "killer damage spell skill entity combat_start combat_end damage_received healing_received"
        let r = &n.combat_record;
        let data = format!(
            "{k} {} {} {} {} {} {} {} {}",
            hit.damage_done,
            spell.unwrap_or(0xFFFF),
            hit.skill,
            n.id,
            r.start_time(),
            r.end_time(),
            r.damage_received(),
            r.healing_received()
        );
        let null = EntRef {
            id: 0,
            kind: EntKind::Null,
        };
        let extra = [
            corpse.map_or(null, |c| EntRef::corpse(c as u32)),
            EntRef::npc(n.id as u32),
        ];
        let init = self.killer_ref(slayer);
        self.quest_event_npc_with(
            Event::DeathComplete,
            n.id,
            Some((n, corpse.is_some())),
            init,
            &data,
            0,
            // the NPC's own script gets the corpse alone (`args = { corpse }`): no `e.killed`
            &extra[..1],
        );
        // EVENT_DEATH_ZONE for the zone controller NPC, which reads the dying one as `e.killed`
        if let Some(c) = self.zone_controller_for(Event::DeathZone, init) {
            let known = Some((n, corpse.is_some()));
            self.quest_event_npc_with(Event::DeathZone, c, known, init, &data, 0, &extra);
        }
        // EVENT_DEATH_ZONE: the same data for the zone script
        self.quest_event_zone_with(
            Event::DeathZone,
            &data,
            0,
            eq_quest_lua::ZoneArgs {
                other: init,
                corpse: corpse.map(|c| EntRef::corpse(u32::from(c))),
                killed: Some(EntRef::npc(u32::from(n.id))),
                ..Default::default()
            },
            Some((n, corpse.is_some())),
        );
        // the dying NPC's variables and timers end with it; what scripts set on `e.corpse` is the
        // corpse's, which has the same id
        let of_corpse: Vec<_> = self
            .quest_prox
            .npc_vars
            .iter()
            .filter(|((id, _), _)| *id == n.id)
            .filter_map(|((_, k), v)| Some((k.strip_prefix(CORPSE_VAR)?.to_string(), v.clone())))
            .collect();
        self.quest_mob_removed(n.id);
        for (k, v) in of_corpse {
            self.quest_prox.npc_vars.insert((n.id, k), v);
        }
    }
}
