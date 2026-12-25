//! Finding and loading script files.

use super::*;

impl Inner {
    // ---- LuaParser::ReloadQuests -------------------------------------------------------------

    pub(super) fn reload(&self, reset_timers: bool) {
        {
            let mut st = self.st.borrow_mut();
            if reset_timers {
                st.timers.clear();
            } else {
                st.timers
                    .retain(|t| !matches!(t.owner, TimerOwner::Encounter(_)));
            }
            st.loaded.clear();
            st.files.clear();
            st.errors.clear();
            st.npc.clear();
            st.player = None;
            st.global_player = None;
            st.bot = None;
            st.global_bot = None;
            st.merc = None;
            st.global_merc = None;
            st.global_npc = None;
            st.zone_script = None;
            st.global_zone = None;
            st.encounter.clear();
            st.spell.clear();
            st.item.clear();
            st.encounters_loaded.clear();
            st.registered.clear();
            st.running.clear();
            st.reg.clear();
        }
        // luaL_newstate + luaL_openlibs (all libraries, debug included, like upstream)
        // SAFETY: loading the debug library is what upstream does; scripts are trusted server content.
        let lua = unsafe { Lua::unsafe_new() };
        *self.lua.borrow_mut() = lua.clone();
        // userdata made without a host of their own (`ItemInst:GetItem()`) find it here
        lua.set_app_data(self.host.clone());
        lua.set_app_data(self.me.clone());
        if let Err(e) = lua.load("math.randomseed(os.time())").exec() {
            self.add_error(e.to_string());
        }
        self.set_module_paths(&lua);
        bindings::install(&lua, self.me.clone());
        if let Err(e) = self.watch_handlers(&lua) {
            self.add_error(e.to_string());
        }
        self.host.handlers_changed();
        if let Some(ext) = &self.ext {
            ext(&lua, &self.host);
        }
        self.st.borrow_mut().loading = true;
        self.run_init_scripts(&lua);
        self.load_mods();
        self.load_registering_globals();
        // as after an event: what the init scripts spawned is made once this returns
        let mut st = self.st.borrow_mut();
        st.loading = false;
        st.reserved.clear();
    }

    /// A script that defines `event_*` while running, in its own environment or in `_G`, is reported.
    /// shortcut: not through `rawset`, over a key that already holds a non-function, or after a script
    /// gives the table a metatable of its own. `#reload quests` does not cover those either; no quest
    /// script does that.
    fn watch_handlers(&self, lua: &Lua) -> mlua::Result<()> {
        let host = self.host.clone();
        let watch = lua.create_function(move |_, (t, k, v): (Table, Value, Value)| {
            let event = matches!(&k, Value::String(s) if s.as_bytes().starts_with(b"event_"));
            t.raw_set(k, v)?;
            if event {
                host.handlers_changed();
            }
            Ok(())
        })?;
        lua.set_named_registry_value(HANDLER_WATCH, watch.clone())?;
        let meta = lua.create_table()?;
        meta.set("__newindex", watch)?;
        lua.globals().set_metatable(Some(meta));
        Ok(())
    }

    pub(super) fn reload_file(&self, file: &std::path::Path) -> Vec<String> {
        self.host.handlers_changed();
        let canon =
            |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let want = canon(file);
        let packages: Vec<String> = {
            let st = self.st.borrow();
            st.files
                .iter()
                .filter(|(_, f)| canon(f) == want)
                .map(|(p, _)| p.clone())
                .collect()
        };
        self.st.borrow_mut().errors.clear();
        if packages.is_empty() {
            let mut st = self.st.borrow_mut();
            st.npc.retain(|_, v| *v);
            st.spell.retain(|_, v| *v);
            st.item.retain(|_, v| *v);
            st.encounter.retain(|_, v| *v);
            if st.global_npc == Some(false) {
                st.global_npc = None;
            }
            return vec![];
        }
        for package in packages {
            let lua = self.lua();
            let old: Option<Table> = lua.named_registry_value(&package).ok();
            let was_loaded = self.st.borrow().loaded.contains(&package);
            self.st.borrow_mut().loaded.remove(&package);
            let encounter = package.strip_prefix("encounter_").map(str::to_string);
            let was_active = encounter
                .as_ref()
                .is_some_and(|n| self.st.borrow().encounters_loaded.contains(n));
            if let Some(n) = &encounter {
                let mut st = self.st.borrow_mut();
                for list in st.registered.values_mut() {
                    list.retain(|r| r.encounter != *n);
                }
                st.registered.retain(|_, l| !l.is_empty());
                st.encounters_loaded.remove(n);
            }
            // the file is already known, so the host (which has no event snapshot here) is not asked
            let file = self.st.borrow().files.get(&package).cloned();
            let mut registered = Default::default();
            if let Some(file) = file {
                registered = self.st.borrow_mut().reg.take(&file);
                self.load_script(&file, &package);
            }
            if let (Some(n), true) = (&encounter, was_active) {
                self.load_encounter(n, None);
            }
            if was_loaded
                && !self.st.borrow().loaded.contains(&package)
                && let Some(old) = old
            {
                let _ = lua.set_named_registry_value(&package, old);
                let mut st = self.st.borrow_mut();
                st.reg.restore(registered);
                st.loaded.insert(package);
            }
        }
        self.st.borrow().errors.iter().cloned().collect()
    }

    fn set_module_paths(&self, lua: &Lua) {
        let result: mlua::Result<()> = (|| {
            let package: Table = lua.globals().get("package")?;
            let mut path: String = package.get("path")?;
            let mut cpath: String = package.get("cpath")?;
            for dir in &self.paths.lua_module_dirs {
                let d = dir.display();
                path += &format!(
                    ";{d}/?.lua;{d}/?/init.lua;{d}/share/lua/5.1/?.lua;{d}/share/lua/5.1/?/init.lua"
                );
                cpath += &format!(";{d}/?.dll;{d}/lib/lua/5.1/?.dll");
            }
            package.set("path", path)?;
            package.set("cpath", cpath)
        })();
        if let Err(e) = result {
            self.add_error(e.to_string());
        }
    }

    /// `quests/global/script_init.lua`, then the zone's `script_init_v<version>.lua` (else
    /// `script_init.lua`), for every quest directory, in the global environment.
    fn run_init_scripts(&self, lua: &Lua) {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        let mut files = Vec::new();
        for dir in &self.paths.quest_dirs {
            files.push(dir.join("global").join("script_init.lua"));
        }
        for dir in &self.paths.quest_dirs {
            let versioned = dir.join(&zone).join(format!("script_init_v{ver}.lua"));
            files.push(if versioned.exists() {
                versioned
            } else {
                dir.join(&zone).join("script_init.lua")
            });
        }
        for f in files.into_iter().filter(|f| f.exists()) {
            self.st.borrow_mut().reg.file = Some(f.clone());
            let r = std::fs::read(&f)
                .map_err(mlua::Error::external)
                .and_then(|src| lua.load(src).set_name(format!("@{}", f.display())).exec());
            let mut st = self.st.borrow_mut();
            st.reg.file = None;
            if let Err(e) = r {
                st.reg.take(&f);
                drop(st);
                self.add_error(e.to_string());
            }
        }
    }

    // ---- script discovery (GetQIBy*Quest, Lua is the only interface) -------------------------------

    pub(super) fn dirs(&self) -> impl Iterator<Item = String> + '_ {
        self.paths
            .quest_dirs
            .iter()
            .map(|d| d.display().to_string())
    }

    pub(super) fn find_npc_script(&self, npc_id: u32) -> Option<PathBuf> {
        let name = if npc_id == ZONE_CONTROLLER_NPC_ID {
            "zone_controller".to_string()
        } else {
            self.host.npc_type_name(npc_id)?
        }
        .replace('`', "-");
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let id_name = format!("{name}_{npc_id}");
            let g = format!("{dir}/global");
            let zp = format!("{dir}/{zone}");
            let zv = format!("{dir}/{zone}/v{ver}");
            let c = [
                format!("{zv}/{npc_id}"),
                format!("{zv}/{name}"),
                format!("{zv}/{id_name}"),
                format!("{zp}/{npc_id}"),
                format!("{zp}/{name}"),
                format!("{zp}/{id_name}"),
                format!("{g}/{npc_id}"),
                format!("{g}/{name}"),
                format!("{g}/{id_name}"),
                format!("{zv}/default"),
                format!("{zp}/default"),
                format!("{g}/default"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    pub(super) fn player_candidates(&self) -> Vec<String> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        self.dirs()
            .flat_map(|dir| {
                [
                    format!("{dir}/{zone}/v{ver}/player"),
                    format!("{dir}/{zone}/player_v{ver}"),
                    format!("{dir}/{zone}/player"),
                    format!("{dir}/global/player"),
                ]
            })
            .collect()
    }

    fn find_player_script(&self) -> Option<PathBuf> {
        if !self.host.zone_loaded() {
            return None;
        }
        first_existing(&self.player_candidates())
    }

    pub(super) fn find_global(&self, file: &str) -> Option<PathBuf> {
        self.dirs()
            .map(|d| PathBuf::from(format!("{d}/global/{file}.lua")))
            .find(|p| p.exists())
    }

    fn find_encounter_script(&self, name: &str) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/encounters/{name}"),
                format!("{dir}/{zone}/encounters/{name}"),
                format!("{dir}/global/encounters/{name}"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    /// `GetQIBySpellQuest`: `<zone>/v<ver>/spells/<id>`, `<zone>/spells/<id>`, `global/spells/<id>`,
    /// `<zone>/spells/default`, `global/spells/default`, per quest dir.
    fn find_spell_script(&self, spell_id: u32) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let g = format!("{dir}/global/spells");
            let zp = format!("{dir}/{zone}/spells");
            let c = [
                format!("{dir}/{zone}/v{ver}/spells/{spell_id}"),
                format!("{zp}/{spell_id}"),
                format!("{g}/{spell_id}"),
                format!("{zp}/default"),
                format!("{g}/default"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    // ---- loading (LuaParser::LoadScript, QuestParserCollection status caches) ------------------------

    /// Each script runs in its own environment table (`__index = _G`), kept in the Lua registry under
    /// the package name; a script that fails to run is not marked loaded (so it has no subs).
    pub(super) fn load_script(&self, file: &std::path::Path, package: &str) {
        if self.st.borrow().loaded.contains(package) {
            return;
        }
        self.st
            .borrow_mut()
            .files
            .insert(package.to_string(), file.to_path_buf());
        let lua = self.lua();
        let outer = {
            let mut st = self.st.borrow_mut();
            let may = matches!(package, "global_npc" | "global_player")
                || st.mods.iter().any(|m| m == package);
            std::mem::replace(&mut st.reg.file, may.then(|| file.to_path_buf()))
        };
        let result: mlua::Result<()> = (|| {
            let src = std::fs::read(file).map_err(mlua::Error::external)?;
            let env = lua.create_table()?;
            let meta = lua.create_table()?;
            meta.set("__index", lua.globals())?;
            meta.set(
                "__newindex",
                lua.named_registry_value::<Function>(HANDLER_WATCH)?,
            )?;
            env.set_metatable(Some(meta));
            lua.set_named_registry_value(package, env.clone())?;
            lua.load(src)
                .set_name(format!("@{}", file.display()))
                .set_environment(env)
                .exec()
        })();
        self.st.borrow_mut().reg.file = outer;
        match result {
            Ok(()) => {
                self.st.borrow_mut().loaded.insert(package.to_string());
            }
            Err(e) => {
                self.st.borrow_mut().reg.take(file);
                self.add_error(e.to_string());
            }
        }
    }

    /// `HasFunction`: the package loaded and its environment (or `_G` behind it) has a function `sub`.
    pub(super) fn has_function(&self, sub: &str, package: &str) -> bool {
        self.package_function(sub, package).is_some()
    }

    pub(super) fn package_function(&self, sub: &str, package: &str) -> Option<Function> {
        if !self.st.borrow().loaded.contains(package) {
            return None;
        }
        let env: Table = self.lua().named_registry_value(package).ok()?;
        match env.get::<Value>(sub) {
            Ok(Value::Function(f)) => Some(f),
            _ => None,
        }
    }

    pub(super) fn ensure_npc(&self, npc_type_id: u32) -> bool {
        let cached = self.st.borrow().npc.get(&npc_type_id).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        match self.find_npc_script(npc_type_id) {
            Some(file) => {
                self.st.borrow_mut().npc.insert(npc_type_id, true);
                self.load_script(&file, &format!("npc_{npc_type_id}"));
                true
            }
            None => {
                self.st.borrow_mut().npc.insert(npc_type_id, false);
                false
            }
        }
    }

    /// `_spell_quest_status`: found scripts load as `spell_<id>`; a missing one is cached as failed.
    pub(super) fn ensure_spell(&self, spell_id: u32) -> bool {
        let cached = self.st.borrow().spell.get(&spell_id).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        let file = self.find_spell_script(spell_id);
        self.st.borrow_mut().spell.insert(spell_id, file.is_some());
        if let Some(file) = &file {
            self.load_script(file, &format!("spell_{spell_id}"));
        }
        file.is_some()
    }

    /// `LuaParser::HasEncounterSub`: the raw event id (not converted, so an NPC spell event does not
    /// match a registration of `Event.spell_effect`, as upstream).
    pub(super) fn has_encounter_sub(&self, package: &str, event: Event) -> bool {
        self.st
            .borrow()
            .registered
            .get(package)
            .is_some_and(|l| l.iter().any(|r| r.event == event.id()))
    }

    pub(super) fn ensure_global_npc(&self) -> bool {
        self.ensure_simple(
            |s| &mut s.global_npc,
            || self.find_global("global_npc"),
            "global_npc",
        )
    }

    pub(super) fn ensure_bot(&self, global: bool) -> bool {
        if global {
            self.ensure_simple(
                |s| &mut s.global_bot,
                || self.find_global("global_bot"),
                "global_bot",
            )
        } else {
            self.ensure_simple(|s| &mut s.bot, || self.find_bot_script(), "bot")
        }
    }

    /// `GetQIByBotQuest`
    fn find_bot_script(&self) -> Option<PathBuf> {
        if !self.host.zone_loaded() {
            return None;
        }
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/bot"),
                format!("{dir}/{zone}/bot_v{ver}"),
                format!("{dir}/{zone}/bot"),
                format!("{dir}/global/bot"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    pub(super) fn ensure_merc(&self, global: bool) -> bool {
        if global {
            self.ensure_simple(
                |s| &mut s.global_merc,
                || self.find_global("global_merc"),
                "global_merc",
            )
        } else {
            self.ensure_simple(|s| &mut s.merc, || self.find_merc_script(), "merc")
        }
    }

    /// `GetQIByMercQuest`
    fn find_merc_script(&self) -> Option<PathBuf> {
        if !self.host.zone_loaded() {
            return None;
        }
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let c = [
                format!("{dir}/{zone}/v{ver}/merc"),
                format!("{dir}/{zone}/merc_v{ver}"),
                format!("{dir}/{zone}/merc"),
                format!("{dir}/global/merc"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    pub(super) fn ensure_player(&self, pkg: PlayerPkg) -> bool {
        match pkg {
            PlayerPkg::Local => {
                self.ensure_simple(|s| &mut s.player, || self.find_player_script(), "player")
            }
            PlayerPkg::Global => self.ensure_simple(
                |s| &mut s.global_player,
                || self.find_global("global_player"),
                "global_player",
            ),
        }
    }

    fn ensure_simple(
        &self,
        slot: impl Fn(&mut State) -> &mut Option<bool>,
        find: impl FnOnce() -> Option<PathBuf>,
        package: &str,
    ) -> bool {
        if let Some(v) = *slot(&mut self.st.borrow_mut()) {
            return v;
        }
        match find() {
            Some(file) => {
                *slot(&mut self.st.borrow_mut()) = Some(true);
                self.load_script(&file, package);
                true
            }
            None => {
                // upstream only caches "failed" for global_npc and encounters; player scripts are looked
                // up again on every event until one exists (cheap stat calls), so leave them unloaded.
                if package == "global_npc" {
                    *slot(&mut self.st.borrow_mut()) = Some(false);
                }
                false
            }
        }
    }

    pub(super) fn ensure_encounter(&self, name: &str) -> bool {
        let cached = self.st.borrow().encounter.get(name).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        match self.find_encounter_script(name) {
            Some(file) => {
                self.st
                    .borrow_mut()
                    .encounter
                    .insert(name.to_string(), true);
                self.load_script(&file, &format!("encounter_{name}"));
                true
            }
            None => {
                self.st
                    .borrow_mut()
                    .encounter
                    .insert(name.to_string(), false);
                false
            }
        }
    }

    // ---- items (LuaParser::EventItem / _EventItem / DispatchEventItem) -------------------------------

    /// `GetQIByItemQuest`: `<zone>/v<ver>/items/<script>`, `<zone>/items/<script>`,
    /// `global/items/<script>`, `<zone>/items/default`, `global/items/default`, per quest dir.
    fn find_item_script(&self, script: &str) -> Option<PathBuf> {
        let zone = self.host.zone_short_name();
        let ver = self.host.instance_version();
        for dir in self.dirs() {
            let g = format!("{dir}/global/items");
            let zp = format!("{dir}/{zone}/items");
            let c = [
                format!("{dir}/{zone}/v{ver}/items/{script}"),
                format!("{zp}/{script}"),
                format!("{g}/{script}"),
                format!("{zp}/default"),
                format!("{g}/default"),
            ];
            if let Some(p) = first_existing(&c) {
                return Some(p);
            }
        }
        None
    }

    /// `_item_quest_status`: found scripts load as `item_<id>` (the file is chosen by the first
    /// instance seen); a missing one is cached as failed.
    pub(super) fn ensure_item(&self, item_id: u32, script: &str) -> bool {
        let cached = self.st.borrow().item.get(&item_id).copied();
        if let Some(loaded) = cached {
            return loaded;
        }
        let file = self.find_item_script(script);
        self.st.borrow_mut().item.insert(item_id, file.is_some());
        if let Some(file) = &file {
            self.load_script(file, &format!("item_{item_id}"));
        }
        file.is_some()
    }

    pub(crate) fn load_encounter(&self, name: &str, info: Option<&str>) {
        if !self
            .st
            .borrow_mut()
            .encounters_loaded
            .insert(name.to_string())
        {
            return;
        }
        self.event_encounter(Event::EncounterLoad, name, "", info);
    }

    pub(crate) fn unload_encounter(&self, name: &str, info: Option<&str>) {
        if !self.st.borrow().encounters_loaded.contains(name) {
            return;
        }
        {
            let mut st = self.st.borrow_mut();
            for list in st.registered.values_mut() {
                list.retain(|r| r.encounter != name);
            }
            st.registered.retain(|_, l| !l.is_empty());
            st.timers
                .retain(|t| t.owner != TimerOwner::Encounter(name.to_string()));
            st.encounters_loaded.remove(name);
        }
        self.event_encounter(Event::EncounterUnload, name, "", info);
    }
}
