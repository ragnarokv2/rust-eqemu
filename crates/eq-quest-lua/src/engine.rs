//! `QuestEngine`: what the zone calls.

use super::*;

impl QuestEngine {
    /// `QuestParserCollection::Init` -> `LuaParser::Init` -> `ReloadQuests`.
    pub fn new(host: Rc<dyn QuestHost>, paths: QuestPaths) -> QuestEngine {
        Self::with_extension(host, paths, None)
    }

    /// [`QuestEngine::new`] with extra Lua registered on every fresh state (see [`LuaExtension`]).
    pub fn with_extension(
        host: Rc<dyn QuestHost>,
        paths: QuestPaths,
        ext: Option<LuaExtension>,
    ) -> QuestEngine {
        let e = Self::unloaded(host, paths, ext);
        e.0.reload(false);
        e
    }

    /// [`QuestEngine::with_extension`] that loads nothing yet: the zone calls [`QuestEngine::reload_quests`]
    /// once it can answer what the init scripts ask.
    pub fn unloaded(
        host: Rc<dyn QuestHost>,
        paths: QuestPaths,
        ext: Option<LuaExtension>,
    ) -> QuestEngine {
        let inner = Rc::new_cyclic(|me: &Weak<Inner>| Inner {
            own_event_names: Default::default(),
            me: me.clone(),
            host,
            ext,
            paths,
            mods_dir: RefCell::new(None),
            server_commands: Default::default(),
            max_mods: Default::default(),
            lua: RefCell::new(Lua::new()),
            st: RefCell::new(State::default()),
            player_extra: RefCell::new((None, None)),
            player_ed: std::cell::Cell::new(0),
            extra_items: RefCell::new(vec![]),
            loot_augments: std::cell::Cell::new([0; 6]),
            bot_items: RefCell::new(vec![]),
        });
        QuestEngine(inner)
    }

    /// `QuestParserCollection::ReloadQuests(reset_timers)`: forget every loaded script and start a fresh
    /// Lua state; scripts load again lazily on their next event.
    pub fn reload_quests(&self, reset_timers: bool) {
        self.0.reload(reset_timers);
    }

    /// Hot reload of one script file (not part of upstream): the packages loaded from `file` are
    /// loaded again now, in a fresh environment, keeping timers, the Lua globals and every other script.
    /// A script that fails to load keeps its previous version. A file nothing loaded yet clears the
    /// "no script" caches so the next event looks again. Returns the load errors (empty = fine).
    /// Limit: a new file that shadows a lower-priority script is not noticed (use `reload_quests`).
    pub fn reload_file(&self, file: &std::path::Path) -> Vec<String> {
        self.0.reload_file(file)
    }

    /// The script files loaded so far (for a file watcher).
    pub fn loaded_files(&self) -> Vec<PathBuf> {
        self.0.st.borrow().files.values().cloned().collect()
    }

    /// Loads the scripts a zone would use for these NPC types (the zone's player script, the global
    /// scripts, each NPC's script) and returns the load errors so far. Used by the boot sweep.
    pub fn check_scripts(&self, npc_type_ids: &[u32]) -> Vec<String> {
        self.0.ensure_global_npc();
        self.0.ensure_player(PlayerPkg::Local);
        self.0.ensure_player(PlayerPkg::Global);
        for id in npc_type_ids {
            self.0.ensure_npc(*id);
        }
        self.errors()
    }

    /// Script errors so far, oldest first (`GetErrors`).
    pub fn errors(&self) -> Vec<String> {
        self.0.st.borrow().errors.iter().cloned().collect()
    }

    /// Keep `event_aggro`, `event_attack` and `event_npc_slay` under their own names (`ZoneHooks::lua_own_event_names`)
    /// instead of upstream's Lua conversion
    pub fn set_own_event_names(&self, on: bool) {
        self.0.own_event_names.set(on);
        self.0.host.handlers_changed();
    }

    pub(super) fn converted(&self, event: Event) -> Option<Event> {
        event.converted(self.0.own_event_names.get())
    }

    /// `LuaParser::HasQuestSub` after the collection has loaded the NPC's script.
    pub fn has_npc_sub(&self, npc_type_id: u32, event: Event) -> bool {
        let Some(event) = self.converted(event) else {
            return false;
        };
        self.0.ensure_npc(npc_type_id)
            && self
                .0
                .has_function(event.lua_name(), &format!("npc_{npc_type_id}"))
    }

    /// `QuestParserCollection::EventNPC`: the NPC's own script, then `global/global_npc.lua`, then
    /// encounter-registered handlers; the first non-zero return wins. `init` is the other party
    /// (`e.other`), `extra_pointers` the C++ `extra_pointers` (death: `[corpse, killed npc]`).
    pub fn event_npc(
        &self,
        event: Event,
        npc: u32,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra_pointers: &[EntRef],
    ) -> i32 {
        // NPC::Death asks `HasQuestSub` before this one (attack.cpp:2948)
        if event == Event::NpcSlay && !self.has_quest_sub(self.0.host.npc_type_id(npc), event) {
            return 0;
        }
        let Some(event) = self.converted(event) else {
            return 0;
        };
        self.0.event_npc_all(&NpcArgs {
            event,
            npc,
            init,
            data,
            extra_data,
            extra_pointers,
            trade: None,
        })
    }

    /// EVENT_LOOT_ZONE of the zone controller NPC: `init` is the looter, `e.item` and `e.corpse` as for the zone script.
    pub fn event_npc_loot_zone(
        &self,
        npc: u32,
        init: Option<EntRef>,
        data: &str,
        item: &ItemInfo,
        corpse: EntRef,
    ) -> i32 {
        self.0
            .player_extra
            .replace((Some(item.clone()), Some(corpse)));
        let r = self.0.event_npc_all(&NpcArgs {
            event: Event::LootZone,
            npc,
            init,
            data,
            extra_data: 0,
            extra_pointers: &[],
            trade: None,
        });
        self.0.player_extra.replace((None, None));
        r
    }

    /// EVENT_LOOT_ADDED: an item was added to the NPC's loot (`NPC::AddLootDrop`); `e.item`, `item_id`,
    /// `item_name`, `item_charges` and the six `augment_*` of the instance
    pub fn event_npc_loot_added(&self, npc: u32, item: &ItemInfo, augments: [u32; 6]) -> i32 {
        self.0.player_extra.replace((Some(item.clone()), None));
        self.0.loot_augments.set(augments);
        let r = self.0.event_npc_all(&NpcArgs {
            event: Event::LootAdded,
            npc,
            init: None,
            data: "",
            extra_data: 0,
            extra_pointers: &[],
            trade: None,
        });
        self.0.player_extra.replace((None, None));
        r
    }

    /// EVENT_TRADE: what a client handed to an NPC (`e.trade`), with the hand-in bookkeeping of
    /// Client::FinishTrade around it: the hand-in bucket is started before the event (so
    /// `NPC:CheckHandin` sees what was handed), and after it whatever no hand-in used goes back
    /// (`Items:AlwaysReturnHandins`, also for an NPC with no EVENT_TRADE), then the bucket is reset.
    pub fn event_npc_trade(&self, npc: u32, from: EntRef, trade: &TradeData) -> i32 {
        let inn = &self.0;
        // m_external_handin_money_returned = {}; m_external_handin_items_returned = {};
        handin::with(&inn.lua.borrow(), |h| {
            h.external.remove(&from.id);
        });
        let type_id = inn.host.npc_type_id(npc);
        let mut ret = 0;
        if self.has_quest_sub(type_id, Event::Trade) {
            handin::begin(&inn.lua.borrow(), &inn.host, npc, trade);
            ret = inn.event_npc_all(&NpcArgs {
                event: Event::Trade,
                npc,
                init: Some(from),
                data: "",
                extra_data: 0,
                extra_pointers: &[],
                trade: Some(trade),
            });
        }
        handin::end(&inn.lua.borrow(), &inn.host, npc, from.id, trade);
        ret
    }

    /// `QuestParserCollection::HasQuestSub`: the NPC's script, `global_npc`, or an encounter
    /// registered for the NPC type (or for every NPC) has a handler for the event.
    pub fn has_quest_sub(&self, npc_type_id: u32, event: Event) -> bool {
        let inn = &self.0;
        // `HasQuestSubLocal` / `Global` convert the id (`LuaParser`); `NPCHasEncounterSub` compares it as raised
        self.converted(event).is_some_and(|script| {
            self.has_npc_sub(npc_type_id, script)
                || (inn.ensure_global_npc() && inn.has_function(script.lua_name(), "global_npc"))
        }) || !inn
            .registered_for(&format!("npc_{npc_type_id}"), event)
            .is_empty()
            || !inn.registered_for("npc_-1", event).is_empty()
    }

    /// `EventPlayer` with the extra pointers of the player events (loot: item and corpse, click door: the door).
    pub fn event_player_with(
        &self,
        event: Event,
        client: u32,
        data: &str,
        item: Option<&ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.event_player_ex(event, client, data, 0, item, other)
    }

    /// [`event_player_with`](Self::event_player_with) with the event's `extra_data` too.
    pub fn event_player_ex(
        &self,
        event: Event,
        client: u32,
        data: &str,
        extra_data: u32,
        item: Option<&ItemInfo>,
        other: Option<EntRef>,
    ) -> i32 {
        self.0.player_extra.replace((item.cloned(), other));
        self.0.player_ed.set(extra_data);
        let r = self.0.event_player_all(event, client, data);
        self.0.player_extra.replace((None, None));
        self.0.player_ed.set(0);
        r
    }

    /// The extra items of the augment events (`[item, augment]`) for the next event call; cleared by
    /// passing an empty list.
    pub fn set_extra_items(&self, items: Vec<ItemInfo>) {
        self.0.extra_items.replace(items);
    }

    /// `QuestParserCollection::EventPlayer`: `player.lua`, then `global_player.lua`, then
    /// encounter-registered handlers.
    pub fn event_player(&self, event: Event, client: u32, data: &str, extra_data: u32) -> i32 {
        let _ = extra_data;
        self.0.event_player_all(event, client, data)
    }

    /// `QuestParserCollection::BotHasQuestSub`: `bot.lua` or `global_bot.lua` has the event's function.
    pub fn bot_has_sub(&self, event: Event) -> bool {
        let Some(event) = self.converted(event) else {
            return false;
        };
        let name = event.lua_name();
        (self.0.ensure_bot(false) && self.0.has_function(name, "bot"))
            || (self.0.ensure_bot(true) && self.0.has_function(name, "global_bot"))
    }

    /// `QuestParserCollection::EventBot`: `bot.lua`, then `global_bot.lua` (first non-zero return wins).
    /// The script's `e.self` is the bot; the other event fields are the NPC event's.
    #[allow(clippy::too_many_arguments)]
    pub fn event_bot(
        &self,
        event: Event,
        bot: u32,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra_pointers: &[EntRef],
        items: Vec<Option<ItemInfo>>,
    ) -> i32 {
        let Some(event) = self.converted(event) else {
            return 0;
        };
        self.0.bot_items.replace(items);
        let a = NpcArgs {
            event,
            npc: bot,
            init,
            data,
            extra_data,
            extra_pointers,
            trade: None,
        };
        let mut ret = 0;
        for (global, package) in [(false, "bot"), (true, "global_bot")] {
            if ret == 0 && self.0.ensure_bot(global) {
                ret = self.0.call_npc(package, &a);
            }
        }
        self.0.bot_items.replace(vec![]);
        ret
    }

    /// `QuestParserCollection::MercHasQuestSub`: `merc.lua` or `global_merc.lua` has the event's function.
    pub fn merc_has_sub(&self, event: Event) -> bool {
        let Some(event) = self.converted(event) else {
            return false;
        };
        let name = event.lua_name();
        (self.0.ensure_merc(false) && self.0.has_function(name, "merc"))
            || (self.0.ensure_merc(true) && self.0.has_function(name, "global_merc"))
    }

    /// `QuestParserCollection::EventMerc`: `merc.lua`, then `global_merc.lua` (first non-zero return wins).
    /// The script's `e.self` is the merc; the other event fields are the NPC event's.
    pub fn event_merc(
        &self,
        event: Event,
        merc: u32,
        init: Option<EntRef>,
        data: &str,
        extra_data: u32,
        extra_pointers: &[EntRef],
    ) -> i32 {
        let Some(event) = self.converted(event) else {
            return 0;
        };
        let a = NpcArgs {
            event,
            npc: merc,
            init,
            data,
            extra_data,
            extra_pointers,
            trade: None,
        };
        let mut ret = 0;
        for (global, package) in [(false, "merc"), (true, "global_merc")] {
            if ret == 0 && self.0.ensure_merc(global) {
                ret = self.0.call_npc(package, &a);
            }
        }
        ret
    }

    /// `QuestParserCollection::PlayerHasQuestSub`: `player.lua` or `global_player.lua` has the event's
    /// function, or an encounter registered a player handler for it.
    pub fn player_has_sub(&self, event: Event) -> bool {
        let name = event.lua_name();
        (self.0.ensure_player(PlayerPkg::Local) && self.0.has_function(name, "player"))
            || (self.0.ensure_player(PlayerPkg::Global)
                && self.0.has_function(name, "global_player"))
            || self.0.has_encounter_sub("player", event)
    }

    /// The files `player_has_sub` did not find: upstream looks for them again at every check
    /// (`PlayerHasQuestSubLocal` leaves `QuestUnloaded`), so whoever remembers a "no" has to.
    pub fn missing_player_scripts(&self) -> Vec<PathBuf> {
        let (local, global) = {
            let st = self.0.st.borrow();
            (st.player.is_none(), st.global_player.is_none())
        };
        let mut names = if local {
            self.0.player_candidates()
        } else {
            vec![]
        };
        if global {
            names.extend(self.0.dirs().map(|d| format!("{d}/global/global_player")));
        }
        names
            .into_iter()
            .map(|n| format!("{n}.lua").into())
            .collect()
    }

    /// `QuestParserCollection::EventEncounter`; `info` is the string `eq.load_encounter_with_data` passes
    /// (the `e.data` of event_encounter_load/unload).
    pub fn event_encounter(&self, event: Event, name: &str, data: &str, info: Option<&str>) -> i32 {
        self.0.event_encounter(event, name, data, info)
    }

    /// `eq.load_encounter` / `load_encounter_with_data` (also reachable from the zone side).
    pub fn load_encounter(&self, name: &str, info: Option<&str>) {
        self.0.load_encounter(name, info);
    }

    pub fn unload_encounter(&self, name: &str, info: Option<&str>) {
        self.0.unload_encounter(name, info);
    }

    /// `QuestParserCollection::SpellHasQuestSub`: an encounter registered the event (raw id, as
    /// upstream's `HasEncounterSub` compares it) for this spell or spell -1, or the spell's script
    /// (loaded here on first use) has the event's Lua function.
    pub fn spell_has_sub(&self, spell_id: u32, event: Event) -> bool {
        let pkg = format!("spell_{spell_id}");
        if self.0.has_encounter_sub(&pkg, event) || self.0.has_encounter_sub("spell_-1", event) {
            return true;
        }
        self.0.ensure_spell(spell_id) && self.0.has_function(event.lua_event().lua_name(), &pkg)
    }

    /// `QuestParserCollection::EventSpell`: the encounter-registered handlers, then the spell's
    /// script; the script's non-zero return wins. `target` is the mob the spell landed on (`e.target`;
    /// a client is also the running quest's owner and initiator), `data` the export string
    /// "caster_id tics_remaining caster_level buff_slot".
    pub fn event_spell(
        &self,
        event: Event,
        target: Option<EntRef>,
        spell_id: u32,
        data: &str,
    ) -> i32 {
        self.0.event_spell(event, target, spell_id, data)
    }

    /// `QuestParserCollection::ItemHasQuestSub`: an encounter registered the event for this item (or
    /// item -1), or the item's script (`script` is `script_<ScriptFileID>`, the charm file or the id;
    /// loaded here on first use) has the event's function.
    pub fn item_has_sub(&self, item_id: u32, script: &str, event: Event) -> bool {
        let pkg = format!("item_{item_id}");
        if self.0.has_encounter_sub(&pkg, event) || self.0.has_encounter_sub("item_-1", event) {
            return true;
        }
        self.0.ensure_item(item_id, script) && self.0.has_function(event.lua_name(), &pkg)
    }

    /// `QuestParserCollection::EventItem`: the registered handlers, then the item's script; the
    /// script's non-zero return wins. `client` is `e.owner` (and the quest's owner), `data` the
    /// string of the event (the timer name), `extra_data` its number (the slot). Returns the result
    /// and the item's scale factor after the handlers ran (`e.self:SetScale`).
    #[allow(clippy::too_many_arguments)]
    pub fn event_item(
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
        self.0
            .event_item(event, client, item, script, data, extra_data, exp, mob)
    }

    /// `QuestParserCollection::ZoneHasQuestSub`: the zone script or the global zone script has the
    /// event's function.
    pub fn zone_has_sub(&self, event: Event) -> bool {
        self.0.zone_has_sub(event)
    }

    /// `QuestParserCollection::EventZone` (see [`ZoneArgs`]): the first non-zero result of the zone
    /// script, the global zone script and the registered handlers.
    pub fn event_zone(&self, event: Event, data: &str, extra_data: u32, args: &ZoneArgs) -> i32 {
        self.0.event_zone(event, data, extra_data, args)
    }

    /// `QuestManager::Process` for the timer list: fires every due timer (reads `QuestHost::now_ms`).
    pub fn process_timers(&self) {
        self.0.process_timers();
    }

    /// True while any quest timer is set (the zone only builds entity snapshots for the timer pass then).
    pub fn has_timers(&self) -> bool {
        !self.0.st.borrow().timers.is_empty()
    }

    /// When the next quest timer is due, on the host's clock (`QuestHost::now_ms`); None without
    /// timers. Before that time `process_timers` has nothing to do.
    pub fn next_timer_ms(&self) -> Option<u64> {
        self.0.st.borrow().timers.iter().map(|t| t.next).min()
    }

    /// Drop every quest timer of a mob (done when the mob is removed from the zone).
    pub fn stop_mob_timers(&self, entity_id: u32) {
        handin::forget(&self.0.lua.borrow(), entity_id);
        self.0
            .st
            .borrow_mut()
            .timers
            .retain(|t| !matches!(&t.owner, TimerOwner::Mob(m) if m.id == entity_id));
    }

    /// A client got a new entity id (its death: the corpse keeps the old one). Its timers, running and
    /// paused, and what a hand-in still owes it follow it: the C++ keeps them by `Mob*`, which a death does
    /// not change. Without this they stayed with the old id, the corpse's, and never fired for the client.
    pub fn rekey_client(&self, old: u32, new: u32) {
        handin::rekey(&self.0.lua.borrow(), old, new);
        let mut st = self.0.st.borrow_mut();
        let st = &mut *st;
        let owners = st
            .timers
            .iter_mut()
            .map(|t| &mut t.owner)
            .chain(st.paused.iter_mut().map(|p| &mut p.0));
        for owner in owners {
            if let TimerOwner::Mob(m) = owner
                && m.id == old
                && m.kind == EntKind::Client
            {
                m.id = new;
            }
        }
    }

    /// Names of the timers currently set for a mob (test/diagnostic helper).
    pub fn mob_timers(&self, entity_id: u32) -> Vec<String> {
        let st = self.0.st.borrow();
        st.timers
            .iter()
            .filter(|t| matches!(&t.owner, TimerOwner::Mob(m) if m.id == entity_id))
            .map(|t| t.name.clone())
            .collect()
    }
}
