//! Running the handlers of an event.

use super::*;

impl Inner {
    // ---- running a handler (LuaParser::_EventNPC / _EventPlayer / _EventEncounter) ----------------------

    /// Calls `func({...})` inside a running-quest context; a Lua error is logged (`AddError`) and the
    /// event returns 0, a numeric return value is the event's result.
    pub(super) fn run(
        &self,
        (script, event): (&str, Event),
        func: Function,
        running: Running,
        fill: impl FnOnce(&Lua, &Table) -> mlua::Result<()>,
    ) -> i32 {
        let t = self.host.timing_on().then(std::time::Instant::now);
        let lua = self.lua();
        {
            self.st.borrow_mut().running.push(running);
        }
        let result = (|| -> mlua::Result<Value> {
            let args = lua.create_table()?;
            fill(&lua, &args)?;
            func.call::<Value>(args)
        })();
        let done = {
            // the NPCs the event spawned are made once it returns: from then on the zone's lists hold them
            let mut st = self.st.borrow_mut();
            st.running.pop();
            if st.running.is_empty() && !st.loading {
                st.reserved.clear();
            }
            st.running.is_empty()
        };
        if done {
            self.host.sql_end_event();
        }
        if let Some(t) = t {
            self.host
                .quest_timing(script, event.lua_name(), t.elapsed(), result.is_err());
        }
        match result {
            Ok(Value::Integer(i)) => i as i32,
            Ok(Value::Number(n)) => n as i32,
            Ok(Value::String(s)) => s
                .to_str()
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map_or(0, |n| n as i32),
            Ok(_) => 0,
            // PushErrorHandler (debug.traceback): mlua's error text carries the stack traceback
            Err(e) => {
                self.add_error(e.to_string());
                0
            }
        }
    }

    fn running_for_npc(&self, a: &NpcArgs) -> Running {
        Running {
            owner: Some(EntRef::npc(a.npc)),
            initiator: a.init,
            encounter: String::new(),
            ..Default::default()
        }
    }

    pub(super) fn event_npc_all(&self, a: &NpcArgs) -> i32 {
        let local = self.event_npc_local(a);
        let global = self.event_npc_global(a);
        let default = self.dispatch_event_npc(a);
        [local, global, default]
            .into_iter()
            .find(|r| *r != 0)
            .unwrap_or(0)
    }

    fn event_npc_local(&self, a: &NpcArgs) -> i32 {
        let type_id = self.host.npc_type_id(a.npc);
        if !self.ensure_npc(type_id) {
            return 0;
        }
        self.call_npc(&format!("npc_{type_id}"), a)
    }

    fn event_npc_global(&self, a: &NpcArgs) -> i32 {
        if !self.ensure_global_npc() {
            return 0;
        }
        self.call_npc("global_npc", a)
    }

    pub(super) fn call_npc(&self, package: &str, a: &NpcArgs) -> i32 {
        match self.package_function(a.event.lua_name(), package) {
            Some(f) => self.run((package, a.event), f, self.running_for_npc(a), |lua, t| {
                self.fill_npc_args(lua, t, a)
            }),
            None => 0,
        }
    }

    /// `DispatchEventNPC`: handlers an encounter registered for this NPC type, then for npc id -1.
    fn dispatch_event_npc(&self, a: &NpcArgs) -> i32 {
        let type_id = self.host.npc_type_id(a.npc);
        let mut ret = 0;
        for key in [format!("npc_{type_id}"), "npc_-1".to_string()] {
            for r in self.registered_for(&key, a.event) {
                let i = self.run(
                    (&key, a.event),
                    r.func,
                    self.running_for_npc(a),
                    |lua, t| self.fill_npc_args(lua, t, a),
                );
                if i != 0 {
                    ret = i;
                }
            }
        }
        ret
    }

    pub(super) fn registered_for(&self, key: &str, event: Event) -> Vec<RegEvent> {
        // snapshot: a handler may (un)register events while we iterate
        let st = self.st.borrow();
        st.registered
            .get(key)
            .map(|l| {
                l.iter()
                    .filter(|r| r.event == event.id())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn running_for_player(client: u32) -> Running {
        Running {
            owner: Some(EntRef::client(client)),
            initiator: Some(EntRef::client(client)),
            encounter: String::new(),
            ..Default::default()
        }
    }

    fn event_player_pkg(&self, pkg: PlayerPkg, event: Event, client: u32, data: &str) -> i32 {
        if !self.ensure_player(pkg) {
            return 0;
        }
        let package = match pkg {
            PlayerPkg::Local => "player",
            PlayerPkg::Global => "global_player",
        };
        match self.package_function(event.lua_name(), package) {
            Some(f) => self.run(
                (package, event),
                f,
                Self::running_for_player(client),
                |lua, t| self.fill_player_args(lua, t, event, client, data),
            ),
            None => 0,
        }
    }

    fn dispatch_event_player(&self, event: Event, client: u32, data: &str) -> i32 {
        let mut ret = 0;
        for r in self.registered_for("player", event) {
            let i = self.run(
                ("player", event),
                r.func,
                Self::running_for_player(client),
                |lua, t| self.fill_player_args(lua, t, event, client, data),
            );
            if i != 0 {
                ret = i;
            }
        }
        ret
    }

    // ---- spells (LuaParser::EventSpell / _EventSpell / DispatchEventSpell) ------------------------------

    pub(super) fn event_spell(
        &self,
        event: Event,
        target: Option<EntRef>,
        spell_id: u32,
        data: &str,
    ) -> i32 {
        let lua_event = event.lua_event();
        let loaded = self.ensure_spell(spell_id);
        let mut ret = 0;
        for key in [format!("spell_{spell_id}"), "spell_-1".to_string()] {
            for r in self.registered_for(&key, lua_event) {
                let i = self.run_spell(&key, lua_event, r.func, target, spell_id, data);
                if i != 0 {
                    ret = i;
                }
            }
        }
        if loaded
            && let Some(f) =
                self.package_function(lua_event.lua_name(), &format!("spell_{spell_id}"))
        {
            let i = self.run_spell(
                &format!("spell_{spell_id}"),
                lua_event,
                f,
                target,
                spell_id,
                data,
            );
            if i != 0 {
                ret = i;
            }
        }
        ret
    }

    /// `_EventSpell` with `handle_spell_event`: `self` is the spell, `target`, `spell_id`, the four
    /// export fields and `spell`.
    fn run_spell(
        &self,
        script: &str,
        event: Event,
        func: Function,
        target: Option<EntRef>,
        spell_id: u32,
        data: &str,
    ) -> i32 {
        let client = target.filter(|t| t.kind == EntKind::Client);
        let running = Running {
            owner: client,
            initiator: client,
            encounter: String::new(),
            spell: Some(spell_id),
            ..Default::default()
        };
        let spell = || bindings::Spell {
            id: spell_id,
            valid: self.host.is_valid_spell(spell_id),
        };
        self.run((script, event), func, running, |lua, t| {
            t.set("self", lua.create_userdata(spell())?)?;
            t.set("target", self.ent(lua, target.unwrap_or(EntRef::null()))?)?;
            t.set("spell_id", spell_id)?;
            // Seperator + Strings::ToUnsignedInt / ToInt: a missing or bad field is 0
            let f: Vec<i64> = data
                .split_whitespace()
                .map(|s| s.parse().unwrap_or(0))
                .collect();
            let n = |i: usize| f.get(i).copied().unwrap_or(0);
            t.set("caster_id", n(0) as u32)?;
            t.set("tics_remaining", n(1) as i32)?;
            t.set("caster_level", n(2) as u32)?;
            t.set("buff_slot", n(3) as i32)?;
            t.set("spell", lua.create_userdata(spell())?)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn event_item(
        &self,
        event: Event,
        client: Option<EntRef>,
        item: &ItemInfo,
        script: &str,
        data: &str,
        extra_data: u32,
        exp: u32,
        mob: Option<EntRef>,
    ) -> (i32, u32) {
        let cell = Rc::new(std::cell::Cell::new(exp));
        let loaded = self.ensure_item(item.id, script);
        let mut ret = 0;
        for key in [format!("item_{}", item.id), "item_-1".to_string()] {
            for r in self.registered_for(&key, event) {
                let i = self.run_item(
                    &key, event, r.func, client, item, &cell, data, extra_data, mob,
                );
                if i != 0 {
                    ret = i;
                }
            }
        }
        let pkg = format!("item_{}", item.id);
        if loaded && let Some(f) = self.package_function(event.lua_name(), &pkg) {
            let i = self.run_item(&pkg, event, f, client, item, &cell, data, extra_data, mob);
            if i != 0 {
                ret = i;
            }
        }
        (ret, cell.get())
    }

    /// `_EventItem`: `self` is the item instance, `owner` the client, then the event's own fields.
    #[allow(clippy::too_many_arguments)]
    fn run_item(
        &self,
        script: &str,
        event: Event,
        func: Function,
        client: Option<EntRef>,
        item: &ItemInfo,
        exp: &Rc<std::cell::Cell<u32>>,
        data: &str,
        extra_data: u32,
        mob: Option<EntRef>,
    ) -> i32 {
        let running = Running {
            owner: client,
            initiator: client,
            encounter: String::new(),
            item: Some((item.clone(), exp.clone())),
            ..Default::default()
        };
        self.run((script, event), func, running, |lua, t| {
            let mut inst = api::ItemInst::new(item.clone());
            inst.exp = exp.clone();
            t.set("self", lua.create_userdata(inst)?)?;
            t.set("owner", self.ent(lua, client.unwrap_or(EntRef::client(0)))?)?;
            match event {
                Event::ItemClick | Event::ItemClickCast | Event::EquipItem | Event::UnequipItem => {
                    t.set("slot_id", extra_data)?
                }
                Event::Timer | Event::TimerStop => t.set("timer", data)?,
                // handle_item_proc: the target and the spell (the extra data)
                Event::WeaponProc => {
                    t.set("target", self.ent(lua, mob.unwrap_or(EntRef::null()))?)?;
                    t.set(
                        "spell",
                        lua.create_userdata(bindings::Spell {
                            id: extra_data,
                            valid: self.host.is_valid_spell(extra_data),
                        })?,
                    )?;
                }
                // handle_item_augment / _insert / _remove: the other item (the data of a remove is `destroyed`)
                Event::AugmentItem
                | Event::UnaugmentItem
                | Event::AugmentInsert
                | Event::AugmentRemove => {
                    let other = self.extra_items.borrow().first().cloned();
                    let key = if matches!(event, Event::AugmentItem | Event::UnaugmentItem) {
                        "aug"
                    } else {
                        "item"
                    };
                    if let Some(o) = other {
                        t.set(key, lua.create_userdata(api::ItemInst::new(o))?)?;
                    }
                    t.set("slot_id", extra_data)?;
                    if event == Event::AugmentRemove {
                        t.set("destroyed", matches!(data, "1" | "true"))?;
                    }
                }
                // handle_item_loot: the corpse
                Event::Loot => t.set("corpse", self.ent(lua, mob.unwrap_or(EntRef::null()))?)?,
                _ => {}
            }
            Ok(())
        })
    }

    // ---- encounters ------------------------------------------------------------------------------------

    pub(super) fn event_encounter(
        &self,
        event: Event,
        name: &str,
        data: &str,
        info: Option<&str>,
    ) -> i32 {
        if !self.ensure_encounter(name) {
            return 0;
        }
        let Some(f) = self.package_function(event.lua_name(), &format!("encounter_{name}")) else {
            return 0;
        };
        let running = Running {
            owner: None,
            initiator: None,
            encounter: name.to_string(),
            ..Default::default()
        };
        self.run((&format!("encounter_{name}"), event), f, running, |_, t| {
            t.set("name", name)?;
            match event {
                Event::Timer => t.set("timer", data)?,
                Event::EncounterLoad | Event::EncounterUnload => {
                    if let Some(info) = info {
                        t.set("data", info)?;
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }

    pub(crate) fn running_initiator(&self) -> Option<EntRef> {
        self.st.borrow().running.last().and_then(|r| r.initiator)
    }

    pub(crate) fn running_owner(&self) -> Option<EntRef> {
        self.st.borrow().running.last().and_then(|r| r.owner)
    }

    pub(crate) fn task_selector(&self, tasks: &[u32], ignore_cooldown: bool) {
        if let Some(init) = self.running_initiator()
            && init.kind == EntKind::Client
        {
            let owner_id = self.running_owner().map(|o| o.id).unwrap_or(0);
            self.host
                .task_selector(init.id, owner_id, tasks, ignore_cooldown);
        }
    }

    pub(crate) fn assign_task(&self, task_id: u32, enforce_level_req: bool) {
        if let Some(init) = self.running_initiator()
            && init.kind == EntKind::Client
        {
            let owner_id = self.running_owner().map(|o| o.id).unwrap_or(0);
            self.host
                .assign_task(init.id, owner_id, task_id, enforce_level_req);
        }
    }

    /// `Zone::PauseTimer` / `StopTimer`: a timer that is running (a paused one is left alone)
    pub(crate) fn zone_pause_stop(&self, name: &str, stop: bool) {
        if self.timer_of(name, TimerOwner::Zone).is_none() {
            return;
        }
        if stop {
            self.stop_timer(name, Some(TimerOwner::Zone));
        } else {
            self.pause_timer(name, Some(TimerOwner::Zone));
        }
    }

    pub(super) fn event_player_all(&self, event: Event, client: u32, data: &str) -> i32 {
        // a registered command is its script's alone: no EVENT_COMMAND
        if event == Event::Command
            && let Some(ret) = self.run_script_command(client, data)
        {
            return ret;
        }
        let local = self.event_player_pkg(PlayerPkg::Local, event, client, data);
        let global = self.event_player_pkg(PlayerPkg::Global, event, client, data);
        let default = self.dispatch_event_player(event, client, data);
        [local, global, default]
            .into_iter()
            .find(|r| *r != 0)
            .unwrap_or(0)
    }
}
