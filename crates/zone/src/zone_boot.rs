//! The process-level half of zone/zone.cpp and zone/main.cpp: startup loads, RuleManager::LoadRules,
//! Zone::Bootup / Init / Process / Shutdown, and the timers that talk to world.

use eq_db_repos::Repo;
use eq_db_repos::tables::instance_list::InstanceList;
use eq_db_repos::tables::rule_sets::RuleSets;
use eq_db_repos::tables::rule_values::RuleValues;
use eq_db_repos::tables::variables::Variables;
use eq_db_repos::tables::zone_points::ZonePoints as ZonePointRow;

use crate::db::ok;
use crate::pod;
use crate::servertalk::*;
use crate::structs::emu::UCSServerStatus_Struct;
use crate::zone::{Zone, ZonePoint, parse_loglevel};
use crate::zone_store::ZoneStore;
use crate::{Server, log, unix_now};
use std::time::Instant;

/// What a zone reads at its start that every zone of a process reads the same and none changes later:
/// what the zones of `rust-server` share (`host::ContentCache`). The spells and the combat tables are
/// behind an `Arc`; the rules, the variables and the zone table are small and each zone has its own copy
/// (a zone sets rules of its own: its zone's rule set, `#rules`).
pub(crate) struct StartupContent {
    rules: crate::rules::Rules,
    vars: std::collections::HashMap<String, String>,
    store: ZoneStore,
    spells: crate::zonedb::Spells,
    combat_data: std::sync::Arc<crate::combat_data::CombatData>,
    evolving: std::sync::Arc<crate::evolving_items::Cache>,
}

/// The readers of the spell table for the zone that reads for all zones of its process. A zone of its
/// own, or a `#reload`, takes one: many zones at once would use up the database's connections.
const SPELL_LANES: usize = 4;

/// The tables `startup_read` reads into a `StartupContent`.
fn startup_tables() -> Vec<&'static str> {
    use eq_db_repos::Entity;
    use eq_db_repos::tables as t;
    let mut tables = vec![
        RuleSets::TABLE,
        RuleValues::TABLE,
        Variables::TABLE,
        t::zone::Zone::TABLE,
        t::spells_new::SpellsNew::TABLE,
        t::damageshieldtypes::Damageshieldtypes::TABLE,
        t::items_evolving_details::ItemsEvolvingDetails::TABLE,
    ];
    tables.extend(crate::combat_data::CombatData::TABLES);
    tables
}

/// How long an idle zone waits for world to confirm that it may shut down
const RETIRE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

impl Server {
    /// main.cpp from the rules load to the content flags (the parts this port has). A zone that shares
    /// its content with the other zones of its process takes what one of them read, when the tables are
    /// still the same, and reads only what is its own (the content flags, the guilds).
    pub async fn startup(&mut self) -> bool {
        // the zone table is read (or taken from another zone) as a new store: it comes without the hooks
        // that `run` attached to the one before it
        let hooks = self.store.hooks.clone();
        let started = self.startup_content().await;
        self.store.hooks = hooks;
        started
    }

    async fn startup_content(&mut self) -> bool {
        let Some(cache) = self.hosted.as_ref().and_then(|h| h.content.clone()) else {
            return self.startup_read(1).await;
        };
        let tables = startup_tables();
        match cache
            .get::<StartupContent>("startup", &self.db, &tables)
            .await
        {
            Ok(c) => {
                self.rules = c.rules.clone();
                self.vars = c.vars.clone();
                self.store = c.store.clone();
                self.spells = c.spells.clone();
                self.combat_data = c.combat_data.clone();
                self.evolving_items = c.evolving.clone();
                crate::evolving_items::install(self.evolving_items.clone());
                log!(
                    Info,
                    "Sharing the content another zone read: [{}] zones, [{}] spell records",
                    self.store.zones.len(),
                    self.spells.records
                );
                // the static instances among the content flags change while the server runs
                self.content.set_expansion_context(&self.rules);
                self.content.reload_content_flags(&self.db).await;
                self.guilds.load_guilds(&self.db).await;
                true
            }
            Err(slot) => {
                let fails = crate::db::query_fails();
                if !self.startup_read(SPELL_LANES).await {
                    return false;
                }
                if crate::db::query_fails() != fails {
                    // some of it may be the empty default of a failed query: the next zone reads again
                    log!(
                        Warning,
                        "Queries failed while the content was read; not sharing it with other zones"
                    );
                    return true;
                }
                slot.put(StartupContent {
                    rules: self.rules.clone(),
                    vars: self.vars.clone(),
                    store: self.store.clone(),
                    spells: self.spells.clone(),
                    combat_data: self.combat_data.clone(),
                    evolving: self.evolving_items.clone(),
                });
                true
            }
        }
    }

    /// `startup`, reading everything from the database, the spells with `lanes` readers.
    async fn startup_read(&mut self, lanes: usize) -> bool {
        // GetVariable("RuleSet") runs before LoadVariables fills the cache, so the zone always
        // loads "default" here (kept C++ behavior).
        match self.variable("RuleSet").map(str::to_string) {
            Some(set) => {
                log!(Info, "Loading rule set [{set}]");
                if !self.load_rules(&set, false).await {
                    log!(
                        Error,
                        "Failed to load ruleset [{set}], falling back to defaults"
                    );
                }
            }
            None => {
                if !self.load_rules("default", false).await {
                    log!(Info, "No rule set configured, using default rules");
                }
            }
        }
        self.vars = self.db.load_variables().await;
        if let Some(h) = self.variable("hotfix_name")
            && !h.is_empty()
        {
            log!(Info, "Current hotfix in use: [{h}]");
        }
        self.store = ZoneStore::load(&self.db).await;
        if self.store.zones.is_empty() {
            log!(
                Error,
                "Failed to load zones data, check your schema for possible errors"
            );
            return false;
        }
        // WorldContentService::SetExpansionContext reloads the "default" rule set first
        self.load_rules("default", true).await;
        self.content.set_expansion_context(&self.rules);
        self.content.reload_content_flags(&self.db).await;
        self.store = ZoneStore::load(&self.db).await;
        // at once: the spells are read and decoded on threads of their own
        let (spells, mut combat_data) = tokio::join!(
            crate::zonedb::Spells::load_in_lanes(&self.db, lanes),
            crate::combat_data::CombatData::load(&self.db)
        );
        // `if (!database.LoadSpells(..)) return 1` (zone/main.cpp:362). Going on without some of them deletes
        // players' buffs: those of a missing spell are dropped at zone-in and the next save writes the rest.
        if spells.failed_reads > 0 {
            log!(Error, "Loading spells failed!");
            return false;
        }
        self.spells = spells;
        combat_data.formulas = self.rules.formulas.clone();
        self.combat_data = std::sync::Arc::new(combat_data);
        self.guilds.load_guilds(&self.db).await;
        self.load_evolving_items().await;
        true
    }

    /// RuleI(EvolvingItems, DelayUponEquipping) for the item instances of this zone, which have no access to
    /// the rules. The C++ reads the rule where it uses it, so every loop pass takes the zone's rules as they
    /// are now (another zone's rule set, `#rules`).
    pub(crate) fn sync_evolving_delay(&self) {
        crate::evolving_items::set_delay_upon_equipping(
            self.rules.i("EvolvingItems:DelayUponEquipping").max(0) as u32,
        );
    }

    /// EvolvingItemsManager::LoadEvolvingItems
    async fn load_evolving_items(&mut self) {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<eq_db_repos::tables::items_evolving_details::ItemsEvolvingDetails>()
                .all(&mut c)
                .await
        }
        .await;
        let cache = std::sync::Arc::make_mut(&mut self.evolving_items);
        for row in ok(r, "LoadEvolvingItems") {
            cache.entry(row.item_id).or_insert(row);
        }
        crate::evolving_items::install(self.evolving_items.clone());
    }

    /// RuleManager::LoadRules: the "default" set first unless loading it, then the named set.
    pub async fn load_rules(&mut self, name: &str, reload: bool) -> bool {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let sets: Repo<RuleSets> = db.repo();
            let id = sets.get_rule_set_id(&mut c, name).await?;
            if id < 0 {
                return Ok(None);
            }
            let def = if name != "default" {
                let d = sets.get_rule_set_id(&mut c, "default").await?;
                if d < 0 {
                    return Ok(Some((id, None, vec![])));
                }
                let l = db
                    .repo::<RuleValues>()
                    .get_where(&mut c, &format!("ruleset_id = {d}"))
                    .await?;
                Some(l)
            } else {
                Some(vec![])
            };
            let l = db
                .repo::<RuleValues>()
                .get_where(&mut c, &format!("ruleset_id = {id}"))
                .await?;
            Ok(Some((id, def, l)))
        }
        .await;
        let Some((id, def, l)) = ok(r, "LoadRules") else {
            log!(
                Rules,
                "Failed to find Rule Set {name} for load operation. Canceling."
            );
            return false;
        };
        self.rules.active_ruleset = id;
        self.rules.active_name = name.to_string();
        let Some(def) = def else {
            log!(
                Rules,
                "Failed to load default Rule Set default for load operation."
            );
            return false;
        };
        if name != "default" && def.is_empty() {
            return false;
        }
        let skip = |n: &str| {
            reload
                && (n.eq_ignore_ascii_case("World:UseClientBasedExpansionSettings")
                    || n.eq_ignore_ascii_case("World:ExpansionSettings"))
        };
        for e in def.iter().chain(l.iter()) {
            if !skip(&e.rule_name) && !self.rules.set(&e.rule_name, &e.rule_value) {
                log!(
                    Rules,
                    "Unable to interpret rule record for '{}'.",
                    e.rule_name
                );
            }
        }
        // the script thread follows when a script reads `Mod:` settings from these rows
        if let Some(q) = &self.quests
            && q.has_settings()
        {
            q.set_mod_values(self.rules.mod_values().clone());
        }
        if l.is_empty() {
            return false;
        }
        log!(
            Info,
            "Loaded [{}] rules(s) in rule_set [{name}] id [{id}]",
            l.len()
        );
        true
    }

    /// WorldServer::SetZoneData
    pub fn set_zone_data(&self, zone_id: u32, instance_id: u32) {
        let mut s: crate::structs::emu::SetZone_Struct = pod::zeroed();
        s.zoneid = zone_id;
        s.instanceid = instance_id as u16;
        if let Some(z) = &self.zone {
            s.staticzone = z.static_zone as u8;
        }
        self.world.send(OP_SET_ZONE, pod::bytes(&s));
    }

    /// Zone::Bootup. It waits for database connections (nobody is in the zone yet); one refused all the
    /// same leaves tables empty, so the zone is taken down and the process ends, to be started again.
    pub async fn zone_bootup(&mut self, zone_id: u32, instance_id: u32, is_static: bool) -> bool {
        let boot = self.boot_zone(zone_id, instance_id, is_static);
        let (booted, refused) = crate::db::waiting(boot).await;
        if !refused {
            return booted;
        }
        log!(
            Error,
            "Zone boot was refused a database connection, shutting down"
        );
        if self.zone.is_some() {
            self.zone_destroy();
            self.set_zone_data(0, 0);
        }
        self.boot_refused = true;
        self.running = false;
        false
    }

    async fn boot_zone(&mut self, zone_id: u32, instance_id: u32, is_static: bool) -> bool {
        self.asleep = false;
        let Some(name) = self.store.zone_name(zone_id).map(str::to_string) else {
            return false;
        };
        if zone_id == 0 {
            return false;
        }
        if self.zone.is_some() {
            log!(Error, "Error: Zone::Bootup call when zone already booted!");
            self.set_zone_data(0, 0);
            return false;
        }
        log!(Info, "Booting [{name}] ([{zone_id}]:[{instance_id}])");
        self.numclients = 0;
        let instance_version = self.instance_version(instance_id).await;
        let server_type = self.server_type().await;
        let z = Zone::new(
            &self.store,
            &self.rules,
            zone_id,
            instance_id,
            instance_version,
            &name,
            server_type,
            unix_now(),
        );
        self.zone = Some(z);
        self.zone_instance_timer_init().await;
        self.dz_cache_all().await;
        // boxed: the boot's future is large, and the small-stack tests run it
        if !Box::pin(self.zone_init(is_static)).await {
            // safe_delete(zone): the destructor tells world, then Bootup tells it again
            self.zone_destroy();
            log!(Error, "Zone->Init failed");
            self.set_zone_data(0, 0);
            return false;
        }
        // Zone::Init ends with the origination info; Zone::Bootup starts the per-zone file log
        if let Some(z) = &self.zone {
            let ls = eq_log::instance();
            ls.set_origination_info(eq_log::OriginationInfo {
                zone_short_name: z.short_name.clone(),
                zone_long_name: z.long_name.clone(),
                instance_id: z.instance_id as i32,
            });
            ls.start_file_logs(&format!(
                "{}_version_{}_inst_id_{}_port_{}",
                z.short_name, z.instance_version, z.instance_id, self.cfg.zone_port
            ));
        }
        if let Some(v) = self.variable("loglevel") {
            let l = parse_loglevel(v);
            log!(Info, "General logging level: [{}]", l[0]);
        }
        self.set_zone_data(zone_id, instance_id);
        if instance_id != 0 {
            self.world
                .send(OP_ADVENTURE_ZONE_DATA, &(instance_id as u16).to_le_bytes());
        }
        log!(
            Info,
            "Zone server [{name}] listening on port [{}]",
            self.cfg.zone_port
        );
        log!(
            Info,
            "Zone bootup type [{}] short_name [{name}] zone_id [{zone_id}] instance_id [{instance_id}]",
            if is_static { "Static" } else { "Dynamic" }
        );
        // dynamic zones sync time here; static ones when they connect to world
        if !is_static {
            self.get_time_sync();
        }
        self.request_ucs_server_status();
        let d = self.rules.i("Zone:AutoShutdownDelay") as u32;
        self.start_shutdown_timer(d);
        true
    }

    /// Zone::Init (the loads this port has; see PORTING_STATUS.md for the rest).
    pub async fn zone_init(&mut self, is_static: bool) -> bool {
        let mut tm = crate::zone_entry::StepTimer::new("Zone boot");
        let (short, file, version) = {
            let Some(z) = self.zone.as_mut() else {
                return false;
            };
            z.static_zone = is_static;
            (
                z.short_name.clone(),
                z.file_name.clone(),
                z.instance_version,
            )
        };
        let (store, rules) = (&self.store, &self.rules);
        if let Some(z) = self.zone.as_mut()
            && !z.load_zone_cfg(store, rules, &short, version)
        {
            z.load_zone_cfg(store, rules, &file, version);
        }
        let default_ruleset = self.zone.as_ref().map_or(0, |z| z.default_ruleset);
        if self.rules.active_ruleset != default_ruleset as i32 {
            let db = self.db.clone();
            let name = ok(
                async {
                    let mut c = db.conn().await?;
                    db.repo::<RuleSets>()
                        .get_rule_set_name(&mut c, default_ruleset as i32)
                        .await
                }
                .await,
                "GetRuleSetName",
            );
            if !name.is_empty() {
                self.load_rules(&name, false).await;
            }
        }
        if self.zone.as_ref().is_none_or(|z| z.map_name.is_none()) {
            log!(Error, "No map name found for zone [{short}]");
            return false;
        }
        tm.step("config and rules");
        // Map::LoadMapFile, WaterMap::LoadWaterMapfile, IPathfinder::Load
        if let Some(z) = self.zone.as_mut() {
            let name = z.map_name.clone().unwrap_or_default();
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
        tm.step("map, water and navmesh");
        log!(Info, "Loading timezone data");
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let tz = self.zone_timezone(zone_id, version as u32).await;
        // before the spawn conditions, as in the C++: event times are in zone time
        if let Some(z) = self.zone.as_mut() {
            z.zone_time.timezone = tz;
        }
        // before any NPC spawns, as in Zone::Init: a chest rolls its trap as it spawns
        self.load_ldon_traps().await;
        let points = self.load_static_zone_points(&short, version as u32).await;
        // Zone::LoadAlternateAdvancement (one copy for the zones of a process that share their content)
        let aa = match self.hosted.as_ref().and_then(|h| h.content.clone()) {
            None => std::sync::Arc::new(crate::aa::AaData::load(&self.db).await),
            Some(cache) => match cache
                .get::<crate::aa::AaData>("aa", &self.db, &crate::aa::AaData::TABLES)
                .await
            {
                Ok(aa) => aa,
                Err(slot) => {
                    let fails = crate::db::query_fails();
                    let aa = crate::aa::AaData::load(&self.db).await;
                    if crate::db::query_fails() == fails {
                        slot.put(aa)
                    } else {
                        std::sync::Arc::new(aa)
                    }
                }
            },
        };
        if let Some(z) = self.zone.as_mut() {
            z.aa = aa;
        }
        tm.step("zone points and AAs");
        // before the scripts load, which may make doors and ground objects (Zone::Init loads the zone's after them)
        self.entity.doors.clear();
        self.entity.objects.clear();
        if !self.zone_init_npcs().await {
            return false;
        }
        tm.step("NPCs");
        self.load_merchants().await;
        self.load_temp_merchants().await;
        if self.rules.b("Mercs:AllowMercs") {
            self.load_mercenary_templates().await;
            self.load_mercenary_spells().await;
        }
        tm.step("merchants and mercenaries");
        self.load_adventure_flavor().await;
        // Zone::Init: LoadGroundSpawns, LoadZoneObjects, LoadZoneDoors
        self.load_ground_spawns().await;
        self.load_zone_objects().await;
        self.load_zone_doors().await;
        self.load_zone_blocked_spells().await;
        self.load_traps().await;
        tm.step("objects, doors and traps");
        self.load_npc_scale_data().await;
        self.load_character_corpses().await;
        if self.rules.b("TaskSystem:EnableTaskSystem") {
            // an error is logged and remembered there (`TaskManager::unread`)
            let _ = self.tasks.load_tasks(&self.db).await;
            self.task_reward_links().await;
        }
        tm.step("corpses and tasks");
        log!(Info, "{}", tm.line());
        let Some(z) = self.zone.as_mut() else {
            return false;
        };
        z.virtual_zone_point_list = points
            .iter()
            .filter(|p| p.is_virtual != 0)
            .cloned()
            .collect();
        z.zone_point_list = static_zone_point_list(&points);
        log!(Info, "Loaded [{}] zone_points", points.len());
        log!(
            Info,
            "Zone booted successfully zone_id [{zone_id}] time_offset [{}]",
            z.zone_time.timezone
        );
        true
    }

    /// ZoneDatabase::LoadStaticZonePoints: every row, virtual ones included (the caller splits).
    pub async fn load_static_zone_points(&self, zone: &str, version: u32) -> Vec<ZonePointRow> {
        // a fork's instance template versions apply here as they do to spawn data
        let version = self.npc_hooks.content_version(&self.rules, version as u16) as u32;
        // the C++ pastes the short name unescaped; it comes from the zone table
        let w = format!(
            "zone = '{}' AND (version = {version} OR version = -1) {} ORDER BY number",
            eq_db_repos::escape(zone),
            self.content.filter_criteria()
        );
        let db = &self.db;
        ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<ZonePointRow>().get_where(&mut c, &w).await
            }
            .await,
            "LoadStaticZonePoints",
        )
    }

    /// ZoneDatabase::GetZoneTimezone: the version's row, else version 0.
    pub async fn zone_timezone(&self, zone_id: u32, version: u32) -> i32 {
        let db = &self.db;
        let l = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<eq_db_repos::tables::zone::Zone>()
                    .get_where(
                        &mut c,
                        &format!(
                            "`zoneidnumber` = {zone_id} AND (`version` = {version} OR `version` = 0) ORDER BY `version` DESC"
                        ),
                    )
                    .await
            }
            .await,
            "GetZoneTimezone",
        );
        l.first()
            .map_or(0, |z| if z.id != 0 { z.timezone } else { 0 })
    }

    /// Database::GetInstanceVersion
    pub async fn instance_version(&self, instance_id: u32) -> u16 {
        if instance_id == 0 {
            return 0;
        }
        let db = &self.db;
        let i = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<InstanceList>()
                    .find_one(&mut c, instance_id as i32)
                    .await
            }
            .await,
            "GetInstanceVersion",
        );
        if i.id == 0 { 0 } else { i.version as u16 }
    }

    /// Database::GetServerType
    pub async fn server_type(&self) -> u32 {
        let db = &self.db;
        let l = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Variables>()
                    .get_where(&mut c, "`varname` = 'ServerType' LIMIT 1")
                    .await
            }
            .await,
            "GetServerType",
        );
        l.first()
            .map_or(0, |e| crate::strings::to_unsigned_int(&e.value))
    }

    /// Zone::GetTimeSync
    pub fn get_time_sync(&self) {
        if let Some(z) = &self.zone
            && !z.zone_has_current_time
        {
            log!(Info, "Requesting world time");
            self.world.send(OP_GET_WORLD_TIME, &[0]);
        }
    }

    /// Zone::RequestUCSServerStatus
    pub fn request_ucs_server_status(&self) {
        // available = 0, port = ZonePort, unused = 0: {port, unused} is a union with timestamp
        let mut u: UCSServerStatus_Struct = pod::zeroed();
        u.timestamp = self.cfg.zone_port as u32;
        self.world
            .send(OP_UCS_SERVER_STATUS_REQUEST, pod::bytes(&u));
    }

    /// Zone::StartShutdownTimer: the zone row's shutdowndelay replaces the rule default.
    pub fn start_shutdown_timer(&mut self, mut set_time: u32) {
        let rule = self.rules.i("Zone:AutoShutdownDelay") as u32;
        let Some(z) = self.zone.as_ref() else { return };
        if set_time == rule {
            let delay = self
                .store
                .zone_with_fallback(&self.rules, z.zone_id, z.instance_version as i32)
                .map_or(rule as i64, |r| r.shutdowndelay as i64) as u32;
            if delay != rule {
                set_time = delay;
            }
        }
        if let Some(z) = self.zone.as_mut() {
            if set_time != z.autoshutdown_timer.duration() {
                log!(
                    Info,
                    "Reset to [{set_time}] ms from original remaining time [{}] duration [{}] zone [{}]",
                    z.autoshutdown_timer.remaining(),
                    z.autoshutdown_timer.duration(),
                    z.description()
                );
            }
            z.autoshutdown_timer.set_timer(set_time);
        }
    }

    /// `OP_ZONE_ENDING`: from here world holds this zone's clients back (`true`), or lets them in
    /// again (`false`). The byte also says whether the process survives the shutdown.
    pub(crate) fn tell_world_ending(&self, ending: bool) {
        let exits = !self.running
            || self.hosted.is_some()
            || self.rules.b("Zone:KillProcessOnDynamicShutdown");
        let state: u8 = match (ending, exits) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        };
        self.world.send(OP_ZONE_ENDING, &[state]);
    }

    /// World has answered (or not in time): true = still nobody here or on the way, shut down
    pub(crate) fn retire_decide(&mut self) -> bool {
        let Some(z) = self.zone.as_mut() else {
            return false;
        };
        if z.retiring.take().is_none() {
            return false;
        }
        if self.numclients == 0 && !z.expects_client() {
            return true;
        }
        self.tell_world_ending(false);
        false
    }

    /// Zone::Process (the parts this port has). False = shut the zone down.
    pub async fn zone_process(&mut self) -> bool {
        let numclients = self.numclients;
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        // shortcut: a world that does not answer in time (stalled, or C++) is not waited for
        if z.retiring.is_some_and(|t| t.elapsed() >= RETIRE_LIMIT) && self.retire_decide() {
            return false;
        }
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        if !z.static_zone && z.autoshutdown_timer.check() {
            // ResetShutdownTimer
            let d = z.autoshutdown_timer.duration();
            z.autoshutdown_timer.start(d);
            // (guard, the C++ counts only connected clients) an admission not yet used is a client on
            // the way: the zone stays until it arrives or the auth sweep drops it
            if numclients == 0 && !z.expects_client() {
                if !self.world.connected() {
                    return false;
                }
                // (guard) world may have sent someone that is still on the link: ask first
                if z.retiring.is_none() {
                    z.retiring = Some(Instant::now());
                    self.tell_world_ending(true);
                }
            }
        }
        if !self.zone_instance_process().await {
            return false;
        }
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        if z.weather_timer.check() {
            z.weather_timer.disable();
            let slot = rand::random_range(0..=3usize);
            let roll = rand::random_range(0..=100u8);
            let intensity = rand::random_range(1..=10u8);
            if z.change_weather(&self.rules, slot, roll, intensity) {
                let p = z.weather_packet();
                self.queue_clients_weather(&p);
                if let Some(z) = self.zone.as_mut() {
                    z.after_weather_send();
                }
            }
        }
        if let Some(z) = self.zone.as_mut() {
            z.process_auth();
        }
        // Zone::Process: one queued Zones:Signal a pass is EVENT_SIGNAL of the zone script
        if let Some(sig) = self.zone.as_mut().and_then(|z| z.zone_signals.pop_front()) {
            self.quest_event_zone(
                crate::quest::Event::Signal,
                &sig.to_string(),
                0,
                Default::default(),
            );
        }
        // spawn_conditions.Process, the spawn2 pass, delayed grids; MobMovementManager last
        self.zone_spawn_process().await;
        Box::pin(self.client_charm_process()).await;
        self.client_fear_process();
        self.movement_process();
        self.scheduler_process().await;
        true
    }

    /// Zone::Shutdown
    pub async fn zone_shutdown(&mut self, quiet: bool) {
        if self.zone.is_none() {
            return;
        }
        // for the shutdowns that did not ask first (#zoneshutdown, signals).
        // shortcut: a client world sent just before it reads this is lost, as in C++
        self.tell_world_ending(true);
        let hooks = self.hooks.clone();
        hooks.shutdown(self).await;
        self.save_and_world_kick_all().await;
        self.save_unsaved_corpses().await;
        if self.zone.as_ref().is_some_and(|z| z.spawns.save_state)
            && self.rules.b("Zone:StateSavingOnShutdown")
        {
            self.save_zone_state().await;
        }
        if let Some(z) = &self.zone {
            log!(
                Info,
                "Zone [{}] zone_id [{}] version [{}] instance_id [{}]",
                z.short_name,
                z.zone_id,
                z.instance_version,
                z.instance_id
            );
            if !quiet {
                log!(
                    Info,
                    "Zone [{}] zone_id [{}] version [{}] instance_id [{}] Going to sleep",
                    z.short_name,
                    z.zone_id,
                    z.instance_version,
                    z.instance_id
                );
            }
        }
        self.zone_destroy();
        self.asleep = true;
        if self.rules.b("Zone:KillProcessOnDynamicShutdown") {
            log!(Info, "Shutting down");
            self.running = false;
        }
    }

    /// Zone::~Zone (safe_delete(zone)): world hears SetZoneData(0) while `zone` is still set.
    pub fn zone_destroy(&mut self) {
        if let Some(z) = &self.zone {
            log!(Info, "Zone destructor called for zone [{}]", z.short_name);
        }
        if self.world.connected() {
            self.set_zone_data(0, 0);
        }
        self.reset_zone_state();
        self.zone = None;
    }

    /// Everything of the booted zone that lives outside `Zone`, back to a fresh process's state:
    /// the C++ zone is a process that exits when the zone sleeps, so any of this that survived
    /// into the next `Zone::Bootup` of a reused process (`Zone:KillProcessOnDynamicShutdown`
    /// off) would show the old zone in the new one (its NPCs, doors, objects, merchants, quest
    /// state, entity ids). Add new per-zone state here.
    pub fn reset_zone_state(&mut self) {
        // the clients leave (their streams are released), then the whole entity list is new
        self.entity_clear();
        self.entity = crate::entity::EntityList::default();
        self.npcs = crate::zone_npcs::NpcList::default();
        self.merchants = Default::default();
        // Zone::Init reads them again (zone.cpp:1206)
        self.alt_currency_list = None;
        self.vet_rewards = None;
        self.adv_data = None;
        self.did_adventure_actions = false;
        self.dzs.clear();
        self.groups.groups.clear();
        self.raids.raids.clear();
        self.raid_invites.clear();
        self.tradeskills.objects.clear();
        self.quest_prox = Default::default();
        self.attack_ctx = Default::default();
        self.quests_stop();
    }

    /// `zone_shutdown` of a process that is ending: its own queries (not the queued saves) are given up
    /// when the database does not answer them.
    pub(crate) async fn zone_shutdown_at_exit(&mut self) {
        let limit = EXIT_QUERY_LIMIT;
        if tokio::time::timeout(limit, self.zone_shutdown(true))
            .await
            .is_err()
        {
            log!(
                Error,
                "The zone did not shut down within {limit:?}: given up; what it had not queued is lost"
            );
        }
    }

    /// ServerOP_ShutdownAll / CatchSignal: Shutdown()
    pub async fn shutdown_process(&mut self) {
        // first: the zone's shutdown tells world whether this process stays
        self.running = false;
        // (main.cpp's SetSaveZoneState(false) runs after this has unloaded the zone: the state is saved)
        if self.zone.is_some() {
            // the limit of the whole shutdown runs from here, the zone's saves included
            if !self.writer.is_shared() {
                self.writer.close(crate::writer::SHUTDOWN_FLUSH);
            }
            self.zone_shutdown_at_exit().await;
        }
        self.log_unhandled_opcodes();
        // (a shared queue stays open: the host's other zones use it)
        if self.writer.is_shared() {
            // the host writes it: an outage does not keep this zone's loop
            let _ = self.writer.flush_all().await;
        } else {
            self.writer.close(crate::writer::SHUTDOWN_FLUSH);
            let _ = self.writer.hold_all().await;
            if let Some(lost) = self.writer.unwritten() {
                log!(Error, "Saves not written at shutdown: {lost}");
            }
        }
        log!(Info, "Shutting down...");
    }

    /// Zone::GetSafePoint
    pub fn safe_point(&self) -> [f32; 4] {
        self.zone.as_ref().map_or([0.0; 4], |z| z.safe_points)
    }
}

/// Under `writer::SHUTDOWN_FLUSH`, the limit of the queued saves it runs beside.
const EXIT_QUERY_LIMIT: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 3 } else { 30 });

/// zone_point_list->Insert(zp) pushes at the head of the LinkedList, so the C++ list (and every
/// iteration over it: SendZonepoints, closest-point searches) runs in reverse load order.
pub(crate) fn static_zone_point_list(points: &[ZonePointRow]) -> Vec<ZonePoint> {
    points
        .iter()
        .filter(|p| p.is_virtual == 0)
        .map(ZonePoint::from_row)
        .rev()
        .collect()
}

#[cfg(test)]
mod zone_point_order_tests {
    use super::*;

    #[test]
    fn zone_points_sent_in_descending_load_order() {
        let rows: Vec<ZonePointRow> = [(1, 0), (2, 1), (3, 0), (4, 0)]
            .iter()
            .map(|&(n, v)| ZonePointRow {
                number: n,
                is_virtual: v,
                client_version_mask: u32::MAX,
                ..Default::default()
            })
            .collect();
        let numbers: Vec<_> = static_zone_point_list(&rows)
            .iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, [4, 3, 1]); // virtual #2 skipped, rest reversed
    }
}

#[cfg(test)]
mod zone_reset_tests {
    use std::sync::Arc;

    use crate::Server;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn zone_with_npcs(s: &mut Server, short: &str, names: &[&str]) -> Vec<u16> {
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, short, 0, 0,
        ));
        names
            .iter()
            .map(|n| {
                let t = NpcType {
                    name: (*n).into(),
                    max_hp: 10,
                    current_hp: 10,
                    ..Default::default()
                };
                s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None))
            })
            .collect()
    }

    /// The zone sleeps and a reused process boots another one: nothing of the first is left.
    #[test]
    fn a_sleeping_zone_leaves_nothing_for_the_next_one() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let a = zone_with_npcs(&mut s, "qeytoqrg", &["Orc_a", "Orc_b", "Orc_c"]);
        assert_eq!(s.entity.npcs.len(), 3);
        // what the NPCs and the zone left around them
        s.merchants.permanent.insert(7, vec![]);
        s.quest_prox
            .npc_vars
            .insert((a[0], "var".into()), "A".into());
        s.tradeskills.objects.clear();
        s.zone_destroy();
        assert!(s.zone.is_none());
        assert!(s.entity.npcs.is_empty() && s.entity.corpses.is_empty());
        assert!(s.entity.doors.is_empty() && s.entity.objects.is_empty());
        assert!(s.merchants.permanent.is_empty());
        assert!(s.quest_prox.npc_vars.is_empty());
        // the second zone starts from the first entity id, like a new process
        let b = zone_with_npcs(&mut s, "sleeper", &["a_sleeper_guard"]);
        assert_eq!(b, vec![1]);
        let names: Vec<String> = s
            .entity
            .npcs
            .values()
            .map(|n| n.npc_type.name.clone())
            .collect();
        assert_eq!(names, vec!["a_sleeper_guard".to_string()]);
    }
}

#[cfg(test)]
mod startup_table_tests {
    /// `Spells::load` reads the damage shield types into the spells: an edit there reads the content again.
    #[test]
    fn the_damage_shield_types_are_part_of_the_shared_content() {
        use eq_db_repos::Entity;
        type T = eq_db_repos::tables::damageshieldtypes::Damageshieldtypes;
        assert!(super::startup_tables().contains(&T::TABLE));
    }
}

#[cfg(test)]
mod refused_boot_tests {
    /// A boot that was refused a connection does not stay up with empty tables: the process ends.
    #[tokio::test]
    async fn a_refused_boot_takes_the_zone_down() {
        let (db, _) = crate::itest::full_db(1040, usize::MAX).await;
        let (mut s, _rx) = crate::itest::server(0, db, vec![crate::itest::test_zone_row()]);
        assert!(!s.zone_bootup(2, 0, true).await);
        assert!(!s.is_zone_loaded() && !s.running && s.boot_refused);
    }
}
