//! The zone's NPCs, wired into the server: what zone.cpp (Init's spawn loads, Process's spawn2
//! and initgrids timers, Depop/Repop/Despawn, SpawnConditionChanged), spawn2.cpp (Spawn2::Process,
//! ForceDespawn, PopulateZoneSpawnList, the condition loads) and entity.cpp (AddNPC, the spawn
//! queue, MobProcess for NPCs, RemoveNPC and the despawn packet) do with the global state.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use eq_db_repos::tables::grid::Grid;
use eq_db_repos::tables::grid_entries::GridEntries;
use eq_db_repos::tables::respawn_times::RespawnTimes;
use eq_db_repos::tables::spawn_condition_values::SpawnConditionValues;
use eq_db_repos::tables::spawn_conditions::SpawnConditions;
use eq_db_repos::tables::spawn_events::SpawnEvents;
use eq_db_repos::tables::spawn2::Spawn2 as Spawn2Row;
use eq_db_repos::tables::spawn2_disabled::Spawn2Disabled;
use eq_map::pathfinder::{Pathfinder, PathfinderNavmesh, PathfinderNull};
use eq_map::water::WaterMap;
use eq_map::{Map, Vec3, ZoneLimits};
use eq_rof2::ops::*;

use crate::db::ok;
use crate::movement::{self, Ctx, Outcome, Update};
use crate::npc::{APPEARANCE_ANIMATION, Npc, appearance_value, make_name_unique};
use crate::npc_types::{NpcTable, NpcType};
use crate::pod;
use crate::random::{StdRandom, ZoneRandom};
use crate::spawn2::{CondAction, CondEffect, Spawn2, SpawnConditionManager, condition_action};
use crate::spawngroup::{LimitList, SpawnGroupList};
use crate::structs::emu::{NewSpawn_Struct, SpawnAppearance_Struct, TimeOfDay_Struct};
use crate::timer::{Timer, current_time, current_time64};
use crate::{Server, log, unix_now};

/// The NPC half of Zone and EntityList.
pub struct ZoneSpawns {
    /// spawn2_list, in the C++ list order (LinkedList::Insert puts each new point first)
    pub spawn2_list: Vec<Spawn2>,
    pub spawn_group_list: SpawnGroupList,
    pub conditions: SpawnConditionManager,
    pub npctable: NpcTable,
    /// ZoneDatabase::npc_spells_cache, npc_spellseffects_cache
    pub spell_lists: crate::npc_spells::SpellListCache,
    pub grids: Vec<Grid>,
    pub grid_entries: Vec<GridEntries>,
    pub initgrids_timer: Timer,
    pub spawn2_timer: Timer,
    /// The types `unique_spawn` made at this boot, until the saved state is read (`load_zone_state`)
    pub boot_unique: Option<Vec<u32>>,
    pub random: Box<dyn ZoneRandom>,
    /// Zone::m_loottables and friends
    pub loot: crate::loot::LootCache,
    /// Zone::m_global_loot
    pub global_loot: Vec<crate::loot::GlobalLootEntry>,
    /// Zone::npc_emote_list
    pub npc_emotes: Vec<crate::npc_emotes::NpcEmote>,
    pub map: Option<Map>,
    pub water: Option<WaterMap>,
    pub pathing: Box<dyn Pathfinder + Send + Sync>,
    /// EntityList::MobProcess's statics
    pub mob_settle_timer: Timer,
    pub old_client_count: u32,
    pub quest_idle_override: bool,
    pub frame_prev: Option<std::time::Instant>,
    /// main.cpp frame_time (seconds); tests set it
    pub frame_time: f64,
    pub fixed_frame_time: Option<f64>,
    /// Zone::m_save_zone_state: set once the zone is up, cleared by process shutdown
    pub save_state: bool,
    /// the saved state could not be read: its rows are left alone (`keep_zone_state`)
    pub state_kept: bool,
}

impl Default for ZoneSpawns {
    fn default() -> Self {
        ZoneSpawns {
            spawn2_list: vec![],
            spawn_group_list: SpawnGroupList::new(),
            conditions: SpawnConditionManager::default(),
            npctable: NpcTable::new(),
            spell_lists: Default::default(),
            grids: vec![],
            grid_entries: vec![],
            initgrids_timer: Timer::new(10000),
            boot_unique: None,
            spawn2_timer: Timer::new(1000),
            random: Box::new(StdRandom::default()),
            loot: Default::default(),
            global_loot: Vec::new(),
            npc_emotes: Vec::new(),
            map: None,
            water: None,
            pathing: Box::new(PathfinderNull),
            mob_settle_timer: Timer::disabled(),
            old_client_count: 0,
            quest_idle_override: false,
            frame_prev: None,
            frame_time: 0.0,
            fixed_frame_time: None,
            save_state: false,
            state_kept: false,
        }
    }
}

/// The NPC side of EntityList.
#[derive(Default)]
pub struct NpcList {
    /// npc_limit_list
    pub limits: LimitList,
    /// SpawnQueue / tsFirstSpawnOnQueue
    pub spawn_queue: Vec<NewSpawn_Struct>,
    pub ts_first_spawn: Option<u32>,
}

/// `IPathfinder::Load`'s navmesh file: `<server>/maps/nav/<zone>.nav`, whatever `MapDir` says
pub fn nav_file(server_dir: &Path, zone: &str) -> std::path::PathBuf {
    server_dir
        .join("maps")
        .join("nav")
        .join(format!("{zone}.nav"))
}

/// The version a map file says it is (`Map::Load` reads a uint32: 0x01000000 or 0x02000000), when it can be read
fn map_file_version(file: &Path) -> Option<u32> {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    // the whole word, as `Map::Load` and the parser compare it
    match u32::from_le_bytes(head) {
        0x0100_0000 => Some(1),
        0x0200_0000 => Some(2),
        _ => None,
    }
}

/// Zone::LoadZoneCFG's map, water map and pathfinder for `map_name`: the map and water files under `maps_dir`
/// (`PathManager::GetMapsPath`), the navmesh under `<server_dir>/maps/nav` whatever the maps folder is called
/// (`IPathfinder::Load`).
pub fn load_geometry(
    server_dir: &Path,
    maps_dir: &Path,
    map_name: &str,
    limits: ZoneLimits,
    max_navmesh_nodes: i32,
) -> (
    Option<Map>,
    Option<WaterMap>,
    Box<dyn Pathfinder + Send + Sync>,
) {
    // Map::LoadMapFile: the path is told first, then what became of it
    let map_file = maps_dir
        .join("base")
        .join(format!("{}.map", map_name.to_ascii_lowercase()));
    log!(Info, "Attempting to load Map File [{}]", map_file.display());
    let map = match Map::load_map_file(maps_dir, map_name) {
        Ok(mut m) => {
            // Map::Load: V1 is told twice (before and after the load), V2 "Loading" then "Loaded"
            match m.version() {
                1 => {
                    log!(Info, "Loaded V1 Map File [{}]", map_file.display());
                    log!(Info, "Loaded V1 Map File [{}]", map_file.display());
                }
                v => {
                    log!(Info, "Loading V{v} Map File [{}]", map_file.display());
                    log!(Info, "Loaded V{v} Map File [{}]", map_file.display());
                }
            }
            m.limits = limits;
            Some(m)
        }
        Err(_) => {
            // Map::Load: a file of a known version is told, then the failure of its parse is an error
            match map_file_version(&map_file) {
                Some(1) => {
                    log!(Info, "Loaded V1 Map File [{}]", map_file.display());
                    log!(Error, "Failed to load V1 Map File [{}]", map_file.display());
                }
                Some(2) => {
                    log!(Info, "Loading V2 Map File [{}]", map_file.display());
                    log!(Error, "Failed to load V2 Map File [{}]", map_file.display());
                }
                // no file, or a file that is no map: upstream says nothing more than "Attempting to load Map File"
                _ => {}
            }
            None
        }
    };
    let water = WaterMap::load_water_map_file(maps_dir, map_name).ok();
    let nav = nav_file(server_dir, map_name);
    let pathing: Box<dyn Pathfinder + Send + Sync> = if std::fs::metadata(&nav).is_ok() {
        let mut p = PathfinderNavmesh::new(&nav);
        if p.mesh().is_some() {
            log!(Info, "Loaded Navmesh V[2] file [{}]", nav.display());
        }
        // dtNavMeshQuery::init(RuleI(Pathing, MaxNavmeshNodes))
        p.max_navmesh_nodes = max_navmesh_nodes;
        Box::new(p)
    } else {
        Box::new(PathfinderNull)
    };
    (map, water, pathing)
}

impl Server {
    /// `NPC::NPC`'s `if (maxlevel > level) LevelScale()` (npc.cpp:208-211): a type whose `maxlevel` is above its level
    /// rolls a level between the two and has the stats of that level (`NpcType::level_scaled`). The type to build the NPC
    /// from and the roll it is given.
    pub(crate) fn npc_roll_level(&mut self, t: Arc<NpcType>) -> (Arc<NpcType>, Option<u8>) {
        if t.maxlevel <= t.level {
            return (t, None);
        }
        let new_scaling = self.rules.b("NPC:NewLevelScaling");
        let Some(z) = self.zone.as_mut() else {
            return (t, None);
        };
        let roll = z
            .spawns
            .random
            .int(i32::from(t.level), i32::from(t.maxlevel)) as u8;
        let scaled = Arc::new(t.level_scaled(roll, new_scaling, z.zone_id));
        (scaled, Some(roll))
    }
}

impl Server {
    pub(crate) fn tod(&self) -> TimeOfDay_Struct {
        self.zone
            .as_ref()
            .and_then(|z| z.zone_time.get_current_eq_time_of_day(unix_now()))
            .unwrap_or(pod::zeroed())
    }

    /// The zone part of `ai::FearArea`.
    pub(crate) fn fear_area(&self) -> crate::ai::FearArea {
        self.zone
            .as_ref()
            .map_or_else(Default::default, |z| crate::ai::FearArea {
                zone_id: z.zone_id,
                open_outdoor: !z.can_castoutdoor && !z.is_city,
                target_moving: false,
            })
    }

    pub(crate) fn here(&self) -> (String, u32) {
        self.zone.as_ref().map_or((String::new(), 0), |z| {
            (z.short_name.clone(), z.instance_id)
        })
    }

    /// The spawn-data instance version (the fork hook's mapping of GetInstanceVersion()).
    pub(crate) fn content_version(&self) -> u16 {
        let v = self.zone.as_ref().map_or(0, |z| z.instance_version);
        self.npc_hooks.content_version(&self.rules, v)
    }

    /// Zone::Init from LoadGrids to PopulateZoneSpawnList (map loading happens before, in
    /// zone_init). False when the spawn groups fail to load (the C++ fails Init).
    pub async fn zone_init_npcs(&mut self) -> bool {
        let mut tm = crate::zone_entry::StepTimer::new("NPC boot");
        #[cfg(any(test, feature = "test-support"))]
        let skip = self.skip_npc_load;
        #[cfg(not(any(test, feature = "test-support")))]
        let skip = false;
        // Zone::Init (zone.cpp:1126) loads global loot, scale data, grids, level exp mods and zone variables
        // before `parse->ReloadQuests` (zone.cpp:1181): the NPCs an init script spawns have them
        if !skip {
            self.load_global_loot().await;
            self.load_npc_scale_data().await;
            self.load_grids().await;
        }
        if self.rules.b("Zone:LevelBasedEXPMods") {
            self.load_level_exp_mods().await;
        }
        if !skip {
            // RespawnTimesRepository::ClearExpiredRespawnTimers
            let _ = self
                .db
                .raw(&format!(
                    "DELETE FROM `{}` WHERE `expire_at` < UNIX_TIMESTAMP(NOW())",
                    self.db.t("respawn_times")
                ))
                .await;
        }
        // Zone variables are loaded first so scripts (encounter_load) see them
        if self.rules.b("Zone:StateSavingOnShutdown") {
            self.boot_zone_variables().await;
        }
        // Zone::Init runs before `is_zone_loaded`: the scripts' load and the first spawns
        let saving = self.rules.b("Zone:StateSavingOnShutdown");
        if let Some(z) = self.zone.as_mut() {
            z.spawns.boot_unique = saving.then(Vec::new);
        }
        // a script spawns NPCs as it loads: the hook's "before any NPC spawns" holds for those too
        let hooks = self.npc_hooks.clone();
        hooks.before_populate(self).await;
        self.quests_start(false);
        self.quest_flush_boxed().await;
        tm.step("quests");
        if skip {
            self.quests_set_loaded(true);
            return true;
        }
        self.load_npc_emotes().await;
        self.load_spawn_conditions().await;
        if !self.load_zone_spawn_groups().await {
            log!(Error, "Loading spawn groups failed");
            return false;
        }
        tm.step("emotes and spawn groups");
        self.populate_zone_spawn_list().await;
        self.quests_set_loaded(true);
        tm.step("NPC types, loot and spawns");
        log!(Info, "{}", tm.line());
        if let Some(z) = self.zone.as_mut() {
            z.spawns.save_state = !z.spawns.state_kept;
        }
        true
    }

    /// Zone::LoadLevelEXPMods (only read with `Zone:LevelBasedEXPMods`, as at upstream's boot)
    /// False: the read failed, and what the zone had stays.
    pub(crate) async fn load_level_exp_mods(&mut self) -> bool {
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<eq_db_repos::tables::level_exp_mods::LevelExpMods>()
                .all(&mut c)
                .await
        }
        .await;
        let Some(rows) = ok(r.map(Some), "LoadLevelEXPMods") else {
            return false;
        };
        if let Some(z) = self.zone.as_mut() {
            z.level_exp_mod = rows
                .iter()
                .map(|e| (e.level as u8, (e.exp_mod, e.aa_exp_mod)))
                .collect();
        }
        true
    }

    /// Zone::LoadGrids
    pub async fn load_grids(&mut self) {
        let zid = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let g = db
                .repo::<Grid>()
                .get_where(&mut c, &format!("zoneid = {zid}"))
                .await?;
            let e = db
                .repo::<GridEntries>()
                .get_where(&mut c, &format!("zoneid = {zid} ORDER BY gridid, number"))
                .await?;
            Ok((g, e))
        }
        .await;
        let (g, e) = ok(r, "LoadGrids");
        log!(
            Info,
            "Loaded [{}] grids and [{}] grid_entries",
            g.len(),
            e.len()
        );
        if let Some(z) = self.zone.as_mut() {
            z.spawns.grids = g;
            z.spawns.grid_entries = e;
        }
    }

    async fn load_zone_spawn_groups(&mut self) -> bool {
        let (short, _) = self.here();
        let version = self.content_version();
        let crit = self.content.filter_criteria();
        let crit_se = self.content.filter_criteria_for("spawnentry");
        let mut list = self
            .zone
            .as_mut()
            .map(|z| std::mem::take(&mut z.spawns.spawn_group_list))
            .unwrap_or_default();
        let okay = self
            .db
            .load_spawn_groups(&short, version, &crit, &crit_se, &mut list)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.spawn_group_list = list;
        }
        okay
    }

    /// SpawnConditionManager::LoadSpawnConditions (and the effects of its SetCondition calls).
    pub async fn load_spawn_conditions(&mut self) {
        let (short, inst) = self.here();
        let esc = eq_db_repos::escape(&short);
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            let conds = db
                .repo::<SpawnConditions>()
                .get_where(&mut c, &format!("`zone` = '{esc}'"))
                .await?;
            let vals = db
                .repo::<SpawnConditionValues>()
                .get_where(
                    &mut c,
                    &format!("`zone` = '{esc}' AND `instance_id` = {inst}"),
                )
                .await?;
            let evs = db
                .repo::<SpawnEvents>()
                .get_where(&mut c, &format!("`zone` = '{esc}'"))
                .await?;
            Ok((conds, vals, evs))
        }
        .await;
        let (conds, vals, evs) = ok(r, "LoadSpawnConditions");
        log!(Info, "Loaded [{}] spawn_conditions", conds.len());
        log!(Info, "Loaded [{}] spawn_events", evs.len());
        let c: Vec<(u32, i32, u8)> = conds.iter().map(|e| (e.id, e.value, e.onchange)).collect();
        let v: Vec<(u32, u8)> = vals.iter().map(|e| (e.id, e.value)).collect();
        let tod = self.tod();
        let Some(z) = self.zone.as_mut() else { return };
        let fx = z.spawns.conditions.load((&short, inst), &c, &v, &evs, &tod);
        self.apply_cond_effects(fx).await;
    }

    /// The side effects SetCondition / event processing asked for, in order.
    pub async fn apply_cond_effects(&mut self, fx: Vec<CondEffect>) {
        for e in fx {
            match e {
                CondEffect::SaveValue(zone, inst, id, value) => {
                    let row = SpawnConditionValues {
                        id: id as u32,
                        value: value as u8,
                        zone,
                        instance_id: inst,
                    };
                    let db = self.db.clone();
                    ok(
                        async {
                            let mut c = db.conn().await?;
                            db.repo::<SpawnConditionValues>()
                                .replace_one(&mut c, &row)
                                .await
                        }
                        .await,
                        "UpdateSpawnCondition",
                    );
                }
                CondEffect::SaveEvent(ev) => {
                    let db = self.db.clone();
                    ok(
                        async {
                            let mut c = db.conn().await?;
                            let repo = db.repo::<SpawnEvents>();
                            let mut e = repo.find_one(&mut c, ev.id).await?;
                            if e.id == 0 {
                                return Ok(0);
                            }
                            e.next_minute = ev.next.minute;
                            e.next_hour = ev.next.hour;
                            e.next_day = ev.next.day;
                            e.next_month = ev.next.month;
                            e.next_year = ev.next.year;
                            e.enabled = ev.enabled as i8;
                            e.strict = ev.strict as i8;
                            repo.update_one(&mut c, &e).await
                        }
                        .await,
                        "UpdateSpawnEvent",
                    );
                }
                CondEffect::ToWorld(zone, inst, id, value) => {
                    let mut b = self.store.zone_id(&zone).to_le_bytes().to_vec();
                    b.extend(inst.to_le_bytes());
                    b.extend(id.to_le_bytes());
                    b.extend(value.to_le_bytes());
                    self.world.send(crate::servertalk::OP_SPAWN_CONDITION, &b);
                }
                CondEffect::Changed(ch) => self.spawn_condition_changed(ch).await,
            }
        }
    }

    /// Zone::SpawnConditionChanged: every spawn point on the condition reacts.
    pub(crate) async fn spawn_condition_changed(&mut self, ch: crate::spawn2::ConditionChange) {
        let n = self.zone.as_ref().map_or(0, |z| z.spawns.spawn2_list.len());
        for i in 0..n {
            let Some(z) = self.zone.as_mut() else { return };
            let s = &z.spawns.spawn2_list[i];
            if s.condition_id != ch.cond.condition_id {
                continue;
            }
            let act = condition_action(s, &ch.cond, ch.old_value);
            let npc = s.npc;
            let id = s.spawn2_id;
            match act {
                CondAction::None => {}
                CondAction::Signal(sig) => {
                    log!(Spawns, "Spawn2 [{id}]: signaling our mob with [{sig}]");
                    // NPC::SignalNPC: EVENT_SIGNAL of the spawn point's NPC
                    if let Some(nid) = npc {
                        self.quest_event_npc(
                            crate::quest::Event::Signal,
                            nid,
                            None,
                            &sig.to_string(),
                            0,
                            &[],
                        );
                    }
                }
                CondAction::DepopReset | CondAction::DepopRepop => {
                    if let Some(nid) = npc {
                        self.npc_depop(nid, false).await;
                    }
                    let Some(z) = self.zone.as_mut() else { return };
                    let sp = &mut z.spawns;
                    if act == CondAction::DepopReset {
                        sp.spawn2_list[i].reset(sp.random.as_mut());
                    } else {
                        sp.spawn2_list[i].repop(0);
                    }
                }
                CondAction::DepopRepopIfReady(enabled) => {
                    if let Some(nid) = npc {
                        self.npc_depop(nid, false).await;
                        if let Some(z) = self.zone.as_mut() {
                            z.spawns.spawn2_list[i].npc = None;
                            z.spawns.spawn2_list[i].current_npc_id = 0;
                        }
                    }
                    if enabled
                        && self.spawn_time_left(id).await == 0
                        && let Some(z) = self.zone.as_mut()
                    {
                        z.spawns.spawn2_list[i].repop(0);
                    }
                }
            }
        }
    }

    /// ZoneDatabase::GetSpawnTimeLeft (RespawnTimesRepository::GetTimeRemaining), seconds.
    pub async fn spawn_time_left(&self, spawn2_id: u32) -> u32 {
        let inst = self.zone.as_ref().map_or(0, |z| z.instance_id);
        let db = &self.db;
        let l = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<RespawnTimes>()
                    .get_where(
                        &mut c,
                        &format!("`id` = {spawn2_id} AND `instance_id` = {inst}"),
                    )
                    .await
            }
            .await,
            "GetSpawnTimeLeft",
        );
        let Some(r) = l.first() else { return 0 };
        let now = unix_now();
        let end = r.start + r.duration as i64;
        if end <= now { 0 } else { (end - now) as u32 }
    }

    /// ZoneDatabase::UpdateRespawnTime: delete for 0, else REPLACE the row.
    pub async fn update_respawn_time(&self, spawn2_id: u32, time_left: u32) {
        let inst = self.zone.as_ref().map_or(0, |z| z.instance_id);
        // taken when queued: a row that waited out an outage must not start the respawn over
        let start = unix_now();
        let now = start as u32;
        // queued: the row is only read at the next zone boot
        self.writer
            .submit(0x2000_0000 | spawn2_id, move |db| async move {
                ok(
                    async {
                        let mut c = db.conn().await?;
                        let repo = db.repo::<RespawnTimes>();
                        if time_left == 0 {
                            return repo
                                .delete_where(
                                    &mut c,
                                    &format!(
                                        "`id` = {spawn2_id} AND `instance_id` = {}",
                                        inst as u16
                                    ),
                                )
                                .await;
                        }
                        let row = RespawnTimes {
                            id: spawn2_id as i32,
                            start,
                            duration: time_left as i32,
                            expire_at: now.wrapping_add(time_left),
                            instance_id: inst as i16,
                        };
                        repo.replace_one(&mut c, &row).await
                    }
                    .await,
                    "UpdateRespawnTime",
                );
            })
            .await;
    }

    /// ZoneDatabase::PopulateZoneSpawnList.
    pub async fn populate_zone_spawn_list(&mut self) {
        let (short, inst) = self.here();
        let version = self.content_version();
        let zone_version = self.zone.as_ref().map_or(0, |z| z.instance_version);
        let disable_last = self.rules.b("NPC:DisableLastNames");
        // Bulk load NPC Types Data into the cache
        if let Some(z) = self.zone.as_mut() {
            let mut t = std::mem::take(&mut z.spawns.npctable);
            self.db
                .load_npc_types_data(&mut t, 0, Some((&short, version)), disable_last)
                .await;
            // the end of the bulk LoadNPCTypesData: zone->LoadLootTables(loottable_ids)
            let mut loot: Vec<u32> = t.values().map(|n| n.loottable_id).collect();
            loot.sort_unstable();
            loot.dedup();
            if let Some(z) = self.zone.as_mut() {
                z.spawns.npctable = t;
            }
            self.load_loot_tables(&loot).await;
        }
        let db = self.db.clone();
        let crit = self.content.filter_criteria();
        let esc = short.clone();
        let r = async {
            let mut c = db.conn().await?;
            let times = db
                .repo::<RespawnTimes>()
                .get_where(&mut c, &format!("`instance_id` = {inst}"))
                .await?;
            // the zone name is pasted unescaped, as the C++ (it comes from the zone table)
            let spawns = db
                .repo::<Spawn2Row>()
                .get_where(
                    &mut c,
                    &format!(
                        "TRUE {crit} AND zone = '{esc}' AND (version = {version} OR version = -1) "
                    ),
                )
                .await?;
            let ids: Vec<String> = spawns.iter().map(|s| s.id.to_string()).collect();
            let disabled = if ids.is_empty() {
                vec![]
            } else {
                db.repo::<Spawn2Disabled>()
                    .get_where(
                        &mut c,
                        &format!(
                            "spawn2_id IN ({}) and (instance_id = {inst} OR instance_id = 0) ORDER BY instance_id",
                            ids.join(",")
                        ),
                    )
                    .await?
            };
            Ok((times, spawns, disabled))
        }
        .await;
        let (times, spawns, disabled) = ok(r, "PopulateZoneSpawnList");
        let rows: Vec<(i32, i64, i32)> =
            times.iter().map(|e| (e.id, e.start, e.duration)).collect();
        let spawn_times = crate::spawn2::spawn_times(&rows, unix_now());
        log!(Info, "Loaded [{}] respawn timer(s)", times.len());
        // NPC::SpawnZoneController
        self.spawn_zone_controller();
        let restored = self.rules.b("Zone:StateSavingOnShutdown")
            && self.load_zone_state(&spawn_times, &disabled).await;
        // the list is this boot's only
        if let Some(z) = self.zone.as_mut() {
            z.spawns.boot_unique = None;
        }
        if restored {
            log!(
                Info,
                "Loaded zone state for zone [{short}] instance_id [{inst}]"
            );
            return;
        }
        let hooks = self.npc_hooks.clone();
        for mut s in spawns {
            let left = spawn_times.get(&(s.id as u32)).copied().unwrap_or(0);
            let mut enabled = true;
            for d in &disabled {
                if d.spawn2_id == s.id {
                    enabled = d.disabled == 0;
                }
            }
            hooks.spawn2_row(&self.rules, zone_version, &mut s, &mut enabled);
            let Some(z) = self.zone.as_mut() else {
                return;
            };
            let sp = Spawn2::new(
                s.id as u32,
                s.spawngroupID as u32,
                [s.x, s.y, s.z, s.heading],
                s.respawntime as u32,
                s.variance as u32,
                left,
                s.pathgrid as u32,
                s.path_when_zone_idle != 0,
                s._condition as u16,
                s.cond_value as i16,
                enabled,
                s.animation,
                z.spawns.random.as_mut(),
            );
            z.spawns.spawn2_list.insert(0, sp);
            self.spawn2_process(0).await;
        }
        // the C++ logs the respawn timer count here ("spawn2 entries")
        log!(Info, "Loaded [{}] spawn2 entries", times.len());
        hooks.after_populate(self).await;
    }

    /// Spawn2::Process for the point at `idx`. False = remove the point (no spawn group).
    pub async fn spawn2_process(&mut self, idx: usize) -> bool {
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let sp = &mut z.spawns;
        let Some(s) = sp.spawn2_list.get_mut(idx) else {
            return true;
        };
        s.is_despawned = false;
        if !s.enabled {
            return true;
        }
        let group_despawn = sp.spawn_group_list.get(&s.spawngroup_id).map(|g| g.despawn);
        if s.npc.is_some() && (group_despawn == Some(0) || s.condition_id != 0) {
            return true;
        }
        if !s.timer.check() {
            return true;
        }
        s.timer.disable();
        let (id, gid, cond, min) = (
            s.spawn2_id,
            s.spawngroup_id,
            s.condition_id,
            s.condition_min_value,
        );
        log!(Spawns, "[{id}]: Timer has triggered");
        if cond != crate::spawn2::SC_ALWAYS_ENABLED && !sp.conditions.check(cond, min) {
            sp.spawn2_list[idx].reset(sp.random.as_mut());
            return true;
        }
        // zone->GetInitgridsTimer() is a copy: Check() there never resets the zone's timer
        let mut init_copy = sp.initgrids_timer.clone();
        if group_despawn.is_none() && init_copy.check() {
            let mut list = std::mem::take(&mut sp.spawn_group_list);
            self.db.load_spawn_groups_by_id(gid as i32, &mut list).await;
            if let Some(z) = self.zone.as_mut() {
                z.spawns.spawn_group_list = list;
            }
        }
        let tod = self.tod();
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let sp = &mut z.spawns;
        let Some(group) = sp.spawn_group_list.get(&gid).cloned() else {
            log!(
                Spawns,
                "Spawn2 [{id}]: Unable to locate spawn group [{gid}]. Disabling"
            );
            return false;
        };
        let condition_value = if cond > 0 {
            sp.conditions.get_local(cond) as u16
        } else {
            1
        };
        // zone state restore: the NPC type the saved state names (m_resumed_npc_id)
        let resumed_id = std::mem::take(&mut sp.spawn2_list[idx].resumed_npc_id);
        let npcid = if resumed_id > 0 {
            resumed_id
        } else {
            group.get_npc_type(condition_value, &self.npcs.limits, &tod, sp.random.as_mut())
        };
        if npcid == 0 {
            log!(
                Spawns,
                "Spawn2 [{id}]: Spawn group [{gid}] did not yeild an NPC! not spawning"
            );
            sp.spawn2_list[idx].reset(sp.random.as_mut());
            return true;
        }
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let mut table = std::mem::take(&mut sp.npctable);
        let tmp = self
            .db
            .load_npc_types_data(&mut table, npcid, None, disable_last)
            .await;
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let sp = &mut z.spawns;
        sp.npctable = table;
        let Some(tmp) = tmp else {
            log!(
                Spawns,
                "Spawn2 [{id}]: Spawn group [{gid}] yeilded an invalid NPC type [{npcid}]"
            );
            sp.spawn2_list[idx].reset(sp.random.as_mut());
            return true;
        };
        if tmp.npc_id == 0 {
            log!(Error, "NPC type did not load for npc_id [{npcid}]");
            return true;
        }
        if tmp.unique_spawn_by_name
            && self
                .entity
                .npcs
                .values()
                .any(|n| n.npc_type.name.eq_ignore_ascii_case(&tmp.name))
        {
            sp.spawn2_list[idx].timer.start(5000);
            return true;
        }
        if tmp.spawn_limit > 0
            && !crate::spawngroup::limit_check_type(
                &self.npcs.limits,
                npcid,
                tmp.spawn_limit as i32,
            )
        {
            sp.spawn2_list[idx].timer.start(5000);
            return true;
        }
        let ignore_despawn = sp.spawn2_list[idx]
            .npc
            .and_then(|n| self.entity.npcs.get(&n))
            .is_some_and(|n| n.ignore_despawn);
        if ignore_despawn {
            return true;
        }
        if group.despawn != 0 && cond == 0 {
            self.zone_despawn(id).await;
        }
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let sp = &mut z.spawns;
        if sp.spawn2_list[idx].is_despawned {
            return true;
        }
        sp.spawn2_list[idx].current_npc_id = npcid;
        let s = &sp.spawn2_list[idx];
        let mut loc = [s.x, s.y, s.z, s.heading];
        let (grid, anim) = (s.grid, s.anim);
        let mut starting_wp = 0;
        if group.wp_spawns && grid > 0 {
            let zid = z.zone_id;
            if let Some((wp, number)) = self.random_waypoint_from_grid(zid, grid).await {
                if wp[0] != 0.0 || wp[1] != 0.0 || wp[2] != 0.0 {
                    loc = wp;
                }
                starting_wp = number;
            }
        }
        // zone state restore (m_stored_location)
        if let Some(l) = self
            .zone
            .as_mut()
            .and_then(|z| z.spawns.spawn2_list[idx].stored_location.take())
        {
            loc = l;
        }
        let tmp = match self.npc_hooks.npc_type(&self.rules, &tmp) {
            Some(t) => std::sync::Arc::new(t),
            None => tmp,
        };
        // NPC::LevelScale: the stats of the rolled level
        let (tmp, level_roll) = self.npc_roll_level(tmp);
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let sp = &mut z.spawns;
        let mut npc = Npc::new(tmp, id, loc, level_roll);
        let resumed = std::mem::take(&mut sp.spawn2_list[idx].resumed);
        npc.resumed_from_suspend = resumed;
        // NPC::AI_Start: SendTo(GetX(), GetY(), GetZ()), SaveGuardSpot(GetPosition())
        movement::send_to(
            sp.map.as_ref(),
            sp.water.as_ref(),
            &self.rules,
            &mut npc,
            Vec3::new(loc[0], loc[1], loc[2]),
        );
        npc.save_guard_spot(npc.position);
        // AddLootTable, then the global loot tables
        // a resumed NPC's loot comes from the saved state (AddLootTable returns early for it)
        if !resumed {
            self.npc_add_loot_table(&mut npc).await;
        }
        self.npc_add_spells(&mut npc).await;
        self.npc_add_extra_spells(&mut npc).await;
        npc.spawn_group_id = gid;
        npc.guard_anim = anim;
        npc.appearance = anim;
        let nid = self.add_npc(npc);
        let mut vars = BTreeMap::new();
        if let Some(z) = self.zone.as_mut() {
            z.spawns.spawn2_list[idx].npc = Some(nid);
            vars = std::mem::take(&mut z.spawns.spawn2_list[idx].entity_vars);
        }
        for (k, v) in vars {
            self.quest_prox.npc_vars.insert((nid, k), v);
        }
        // LimitAddNPC (after AddNPC: it needs the entity id)
        self.npcs.limits.insert(nid, (gid, npcid));
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        if group.roamdist > 0.0
            && let Some(n) = self.entity.npcs.get_mut(&nid)
        {
            movement::ai_set_roambox(
                n,
                group.roamdist,
                group.roambox[0],
                group.roambox[1],
                group.roambox[2],
                group.roambox[3],
                group.delay as u32,
                group.min_delay as u32,
            );
        }
        if !z.spawns.initgrids_timer.enabled() {
            log!(Spawns, "Spawn2 [{id}]: Group [{gid}] spawned ([{npcid}])");
            self.spawn2_load_grid(idx, starting_wp);
        } else {
            log!(
                Spawns,
                "Spawn2 [{id}]: Group [{gid}] spawned ([{npcid}]). Grid loading delayed"
            );
        }
        true
    }

    /// ZoneDatabase::GetRandomWaypointFromGrid: (x, y, z, heading) and the entry's number.
    async fn random_waypoint_from_grid(&self, zone_id: u32, grid: u32) -> Option<([f32; 4], i32)> {
        let db = &self.db;
        let l = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<GridEntries>()
                    .get_where(
                        &mut c,
                        &format!(
                            "`zoneid` = {zone_id} AND `gridid` = {grid} ORDER BY RAND() LIMIT 1"
                        ),
                    )
                    .await
            }
            .await,
            "GetRandomWaypointFromGrid",
        );
        l.first().map(|e| ([e.x, e.y, e.z, e.heading], e.number))
    }

    /// Spawn2::LoadGrid
    pub fn spawn2_load_grid(&mut self, idx: usize, start_wp: i32) {
        let Some(z) = self.zone.as_mut() else { return };
        let sp = &mut z.spawns;
        let Some(s) = sp.spawn2_list.get(idx) else {
            return;
        };
        let (Some(nid), grid) = (s.npc, s.grid) else {
            return;
        };
        if grid < 1 {
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        n.wp.grid = grid as i32;
        movement::assign_waypoints(
            n,
            grid as i32,
            start_wp,
            &sp.grids,
            &sp.grid_entries,
            sp.map.as_ref(),
            sp.random.as_mut(),
        );
    }

    /// Zone::Despawn: ForceDespawn on the points with this id.
    pub async fn zone_despawn(&mut self, spawn2_id: u32) {
        let n = self.zone.as_ref().map_or(0, |z| z.spawns.spawn2_list.len());
        for i in 0..n {
            if self
                .zone
                .as_ref()
                .is_some_and(|z| z.spawns.spawn2_list[i].spawn2_id == spawn2_id)
            {
                self.spawn2_force_despawn(i).await;
            }
        }
    }

    /// lua_remove_spawn_point: the first point with the id is force despawned and taken off the list
    pub async fn remove_spawn_point(&mut self, spawn2_id: u32) {
        let Some(i) = self.zone.as_ref().and_then(|z| {
            z.spawns
                .spawn2_list
                .iter()
                .position(|s| s.spawn2_id == spawn2_id)
        }) else {
            return;
        };
        self.spawn2_force_despawn(i).await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.spawn2_list.remove(i);
        }
    }

    /// Spawn2::ForceDespawn. Fixed vs C++: a point whose group is gone does nothing (the C++
    /// dereferences the null group).
    pub async fn spawn2_force_despawn(&mut self, idx: usize) {
        let Some(z) = self.zone.as_ref() else { return };
        let s = &z.spawns.spawn2_list[idx];
        let Some(g) = z.spawns.spawn_group_list.get(&s.spawngroup_id) else {
            return;
        };
        let (despawn, dtimer) = (g.despawn, g.despawn_timer);
        if let Some(nid) = s.npc {
            if self.entity.npcs.get(&nid).is_some_and(|n| n.ignore_despawn) {
                return;
            }
            // !IsEngaged(): no hate lists here, so always
            if despawn == 3 || despawn == 4 {
                self.npc_depop(nid, true).await;
                if let Some(z) = self.zone.as_mut() {
                    let s = &mut z.spawns.spawn2_list[idx];
                    s.is_despawned = true;
                    s.npc = None;
                    s.current_npc_id = 0;
                }
                return;
            }
            self.npc_depop(nid, false).await;
            if let Some(z) = self.zone.as_mut() {
                let s = &mut z.spawns.spawn2_list[idx];
                s.npc = None;
                s.current_npc_id = 0;
            }
        }
        let Some(z) = self.zone.as_mut() else { return };
        let sp = &mut z.spawns;
        let mut cur = 100000;
        if despawn == 1 || despawn == 3 {
            cur = sp.spawn2_list[idx].reset_timer(sp.random.as_mut());
        }
        if despawn == 2 || despawn == 4 {
            cur = sp.spawn2_list[idx].despawn_timer(dtimer, sp.random.as_mut());
        }
        sp.spawn2_list[idx].timer.start(cur);
    }

    /// NPC::Depop(start_spawn_timer): marked for removal at the next MobProcess; its spawn
    /// point is reset (DeathReset, which stores the respawn time) or stopped (Depop).
    pub async fn npc_depop(&mut self, nid: u16, start_spawn_timer: bool) {
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        n.p_depop = true;
        self.do_npc_emote(nid, crate::npc_emotes::EMOTE_ON_DESPAWN, None);
        // EVENT_DESPAWN (the NPC's script) and EVENT_DESPAWN_ZONE
        let npc_ref = eq_quest_lua::EntRef::npc(u32::from(nid));
        self.quest_event_npc(crate::quest::Event::Despawn, nid, None, "", 0, &[]);
        self.dispatch_zone_controller_event(
            crate::quest::Event::DespawnZone,
            Some(npc_ref),
            "",
            &[],
        );
        self.quest_event_zone(
            crate::quest::Event::DespawnZone,
            "",
            0,
            eq_quest_lua::ZoneArgs {
                other: Some(npc_ref),
                ..Default::default()
            },
        );
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        let s2 = n.spawn2_id;
        if s2 == 0 {
            return;
        }
        let Some(z) = self.zone.as_mut() else { return };
        let sp = &mut z.spawns;
        // respawn2 is the point that spawned this NPC (it may have moved on to a new NPC since)
        let Some(i) = sp
            .spawn2_list
            .iter()
            .position(|s| s.spawn2_id == s2 && s.npc == Some(nid))
            .or_else(|| sp.spawn2_list.iter().position(|s| s.spawn2_id == s2))
        else {
            return;
        };
        if start_spawn_timer {
            let left = sp.spawn2_list[i].death_reset(false, sp.random.as_mut());
            if let Some(secs) = left {
                self.update_respawn_time(s2, secs).await;
            }
        } else {
            sp.spawn2_list[i].depop();
        }
    }

    /// EntityList::AddNPC(npc, send_spawn_packet = true, dont_queue = false). Returns its id.
    /// The entity variables `NPC::ModifyNPCStat` leaves (`#show aggro` marks those stats with " *"), each with the
    /// EVENT_ENTITY_VARIABLE_SET or _UPDATE of `Mob::SetEntityVariable`, before it is set.
    pub(crate) fn store_modified_stats(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let stats = std::mem::take(&mut n.modified_stats);
        if stats.is_empty() {
            return;
        }
        let listens = self.quests.as_ref().is_some_and(|q| {
            q.event_mentioned("event_entity_variable_set")
                || q.event_mentioned("event_entity_variable_update")
        });
        for (k, v) in stats {
            // shortcut: a handler that changes stats on the events of its own changes recurses without end upstream; here
            // one NPC's events stop after 64 until the queued actions have all run
            let raised = self.quest_prox.stat_events.entry(id).or_default();
            if listens && *raised < 64 {
                *raised += 1;
                use crate::quest::Event;
                let (event, data) = match self.quest_prox.npc_vars.get(&(id, k.clone())) {
                    None => (Event::EntityVariableSet, format!("{k}\0{v}")),
                    Some(old) => (Event::EntityVariableUpdate, format!("{k}\0{old}\0{v}")),
                };
                self.quest_event_npc(event, id, None, &data, 0, &[]);
            }
            self.quest_prox.npc_vars.insert((id, k), v);
        }
    }

    pub fn add_npc(&mut self, npc: Npc) -> u16 {
        self.add_npc_as(npc, None)
    }

    /// Mob::AI_Init: `m_dont_buff_me_before = now + 400`, for every mob that is made (mob.cpp:143: bots and mercs too)
    pub(crate) fn ai_init_gates(&mut self, id: u16) {
        self.ai_gates.insert(
            id,
            crate::npc_spells::AiGates {
                buff: crate::timer::current_time64().wrapping_add(400),
                ..Default::default()
            },
        );
    }

    /// AddNPC under the entity id a script was promised (`EntityList::reserve_spawn`), or a new one.
    pub fn add_npc_as(&mut self, mut npc: Npc, reserved: Option<u16>) -> u16 {
        let id = match reserved {
            Some(id) => {
                self.entity.take_reserved(id);
                id
            }
            None => self.entity.get_free_id(),
        };
        npc.id = id;
        self.ai_init_gates(id);
        // Mob::Mob: the see invisible levels of the NPC type's `see_invis` columns
        {
            let t = npc.npc_type.clone();
            if let Some(z) = self.zone.as_mut() {
                let mut roll = || z.spawns.random.int(0, 99);
                npc.innate_see_invis =
                    crate::spell_invis::see_invis_level(i32::from(t.see_invis), &mut roll);
                npc.see_invis_undead =
                    crate::spell_invis::see_invis_level(i32::from(t.see_invis_undead), &mut roll);
                npc.see_invis = npc.innate_see_invis;
            }
        }
        // NPC::NPC: RemoveNumbers then MakeNameUnique over the mob list (clients and NPCs)
        let (clients, npcs) = (&self.entity.clients, &self.entity.npcs);
        let names = || {
            clients
                .values()
                .map(|c| c.name.as_slice())
                .chain(npcs.values().map(|n| n.name.as_slice()))
        };
        // all 300 suffixes taken: the C++ prefixes '!' and recurses
        let mut name = npc.name.clone();
        for _ in 0..64 {
            let u = make_name_unique(&name, names());
            let full = u.first() == Some(&b'!') && u.len() == name.len().min(61) + 1;
            name = u;
            if !full {
                break;
            }
        }
        npc.name = name;
        // NPC::NPC: npc_scale_manager->ScaleNPC(this), then RestoreMana(). ModifyNPCStat of the intelligence, the wisdom and the
        // mana runs CalcMaxMana, so the pool of the scaled stat is full
        self.scale_npc(&mut npc, false, false);
        // (Bot::CalcMaxMana and Merc::CalcMaxMana are their own)
        if npc.bot.is_none() && npc.merc.is_none() {
            npc.mob.max_mana = Self::npc_calc_max_mana(&npc);
            npc.mob.mana = npc.mob.max_mana;
        }
        npc.spawned = true;
        // an Aura is added without the spawn packet (AddNPC(npc, false)): aura.rs spawns it for its clients
        let silent = npc.aura.is_some();
        if !silent && !self.entity.clients.is_empty() {
            // AddToSpawnQueue
            let ns = npc.fill_spawn_struct(None, self.rules.b("Character:AllowCrossClassTrainers"));
            self.npcs.spawn_queue.push(ns);
            if self.npcs.ts_first_spawn.is_none() {
                self.npcs.ts_first_spawn = Some(current_time());
            }
            // EntityList::AddNPC: UpdateFindableNPCState(npc, false)
            self.update_findable_npc_state(&npc, false);
        }
        if let Some(z) = self.zone.as_ref()
            && z.spawns.map.is_some()
            && let Some(w) = z.spawns.water.as_ref()
        {
            // Mob::SetSpawnedInWater (the roam box reads it back: Mob::GetWasSpawnedInWater)
            npc.spawned_in_water = w.in_liquid(&Vec3::new(
                npc.position[0],
                npc.position[1],
                npc.position[2],
            ));
        }
        let upd = npc_position_update(&npc);
        let has_effects = !npc.spell_effects.is_empty();
        self.entity.npcs.insert(id, npc.into());
        if has_effects {
            self.recalculate_buffs(id);
        }
        self.store_modified_stats(id);
        // EVENT_SPAWN (after the NPC is in the list, so the script can Say and set timers)
        if silent {
            return id;
        }
        self.roll_ldon_trap(id);
        // NPC::AddLootDrop's EVENT_LOOT_ADDED for what the NPC was made with (the C++ raises it while
        // the loot is rolled, before the NPC is in the list: here once it has its entity id)
        let loot: Vec<_> = self
            .entity
            .npcs
            .get(&id)
            .map(|n| {
                n.loot_items
                    .iter()
                    .map(|l| (l.item_id, l.charges, l.augs))
                    .collect()
            })
            .unwrap_or_default();
        for (item_id, charges, augs) in loot {
            self.quest_event_loot_added(id, item_id, charges, augs);
        }
        self.quest_event_npc(crate::quest::Event::Spawn, id, None, "", 0, &[]);
        // the zone controller hears of every spawn but its own
        self.dispatch_zone_controller_event(
            crate::quest::Event::SpawnZone,
            Some(eq_quest_lua::EntRef::npc(u32::from(id))),
            "",
            &[],
        );
        // EVENT_SPAWN_ZONE (the zone script hears of every spawn)
        self.quest_event_zone(
            crate::quest::Event::SpawnZone,
            "",
            0,
            eq_quest_lua::ZoneArgs {
                other: Some(eq_quest_lua::EntRef::npc(u32::from(id))),
                ..Default::default()
            },
        );
        self.do_npc_emote(id, crate::npc_emotes::EMOTE_ON_SPAWN, None);
        // NPC::SendPositionToClients: every client, straight away
        let b = pod::to_vec(&upd);
        for c in self.entity.clients.values_mut() {
            c.queue(OP_ClientUpdate, b.clone());
        }
        id
    }

    /// EntityList::UpdateFindableNPCState: a findable NPC added to (or removed from) every client's find list.
    pub(crate) fn update_findable_npc_state(&mut self, n: &Npc, remove: bool) {
        if n.findable {
            self.send_findable(findable_packet(n, remove));
        }
    }

    fn send_findable(&mut self, p: Vec<u8>) {
        self.entity
            .queue_clients(None, false, OP_SendFindableNPCs, &p);
    }

    /// EntityList::SendFindableNPCList: the whole list to one client that just zoned in.
    pub(crate) fn send_findable_npc_list(&mut self, id: u16) {
        let list: Vec<Vec<u8>> = self
            .entity
            .npcs
            .values()
            .filter(|n| n.findable)
            .map(|n| findable_packet(n, false))
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for p in list {
                c.queue(OP_SendFindableNPCs, p);
            }
        }
    }

    /// EntityList::CheckSpawnQueue: the queued NPC spawns go out once the oldest is 50 ms old.
    pub fn check_spawn_queue(&mut self) {
        let Some(ts) = self.npcs.ts_first_spawn else {
            return;
        };
        if current_time().wrapping_sub(ts) <= 50 {
            return;
        }
        let q = std::mem::take(&mut self.npcs.spawn_queue);
        for mut ns in q {
            // Mob::CreateSpawnPacket(app, ns): the class last name
            crate::npc::class_last_name(&mut ns, &self.rules);
            self.entity
                .queue_clients(None, false, OP_NewSpawn, pod::bytes(&ns));
            let sid = ns.spawn.spawnId as u16;
            if !self.entity.npcs.contains_key(&sid) {
                log!(
                    Error,
                    "Error in EntityList::CheckSpawnQueue: Unable to find NPC for spawnId [{sid}]"
                );
                continue;
            }
            self.send_armor_appearance(sid, None);
            let Some(n) = self.entity.npcs.get_mut(&sid) else {
                continue;
            };
            let (guard_anim, targetable) = (n.guard_anim, n.targetable);
            if n.appearance != guard_anim {
                n.appearance = guard_anim;
                self.npc_appearance_packet(sid, guard_anim, false);
            }
            // Mob::SendTargetable(false): OP_Untargetable to every client
            if !targetable {
                let mut b = (sid as u32).to_le_bytes().to_vec();
                b.extend(0u32.to_le_bytes());
                self.entity.queue_clients(None, false, OP_Untargetable, &b);
            }
            if let Some(n) = self.entity.npcs.get(&sid) {
                let b = pod::to_vec(&npc_position_update(n));
                for c in self.entity.clients.values_mut() {
                    c.queue(OP_ClientUpdate, b.clone());
                }
            }
        }
        self.npcs.ts_first_spawn = None;
    }

    /// SetAppearance's SendAppearancePacket(Animation, value, whole_zone, ignore_self).
    pub(crate) fn npc_appearance_packet(&mut self, id: u16, appearance: u8, _ignore_self: bool) {
        let mut sa: SpawnAppearance_Struct = pod::zeroed();
        sa.spawn_id = id;
        sa.r#type = APPEARANCE_ANIMATION;
        sa.parameter = appearance_value(appearance);
        // an NPC is never one of the clients, so ignore_self skips no one
        self.entity
            .queue_clients(None, false, OP_SpawnAppearance, pod::bytes(&sa));
    }

    /// EntityList::RemoveNPC + RemoveMob + Mob::~Mob for an NPC: the despawn packet to every
    /// client, the id back to the pool, the limit record dropped.
    /// EntityList::RemoveNPC / Mob::~Mob for an NPC: the one removal path (`remove_entity`).
    pub fn remove_npc(&mut self, id: u16) {
        if self.entity.npcs.contains_key(&id) {
            self.remove_entity(id, Some(1));
        }
    }

    /// An NPC taken out of the zone with everyone's references to it scrubbed, but its id and the
    /// delete packet kept for the caller (a corpse takes the id over, or `release_entity_id` frees it).
    pub(crate) fn take_npc(&mut self, id: u16) -> Option<Npc> {
        self.entity.npcs.contains_key(&id).then_some(())?;
        self.detach_entity(id).npc
    }

    /// `NPC::CalcBonuses` for the NPCs whose equipment (or level, or pet state) changed since the last
    /// pass: what they wear gives item bonuses, and its worn effects (and focus effects with
    /// `Spells:NPC_UseFocusFromItems`) join them. Only a pet, or any NPC with
    /// `NPC:UseItemBonusesForNonPets`, takes its items' bonuses.
    pub(crate) fn refresh_npc_item_bonuses(&mut self) {
        let non_pets = self.rules.b("NPC:UseItemBonusesForNonPets");
        let mut bot_ids = vec![];
        let mut merc_ids = vec![];
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for id in ids {
            let Some(n) = self.entity.npcs.get(&id) else {
                continue;
            };
            let is_pet = n.pet.is_some();
            let mut key = (u64::from(n.level)
                ^ (u64::from(is_pet || non_pets || n.bot.is_some() || n.merc.is_some()) << 8))
                | (1 << 9);
            let equipment = n.item_source();
            for (i, it) in equipment.iter().enumerate() {
                if let Some(it) = it {
                    key = key.rotate_left(7) ^ (u64::from(it.ID) + (i as u64 + 1) * 0x9E37_79B9);
                }
            }
            if key == n.item_key {
                continue;
            }
            let wears = equipment.iter().any(Option::is_some);
            let level = n.level;
            let is_bot = n.bot.is_some();
            let is_merc = n.merc.is_some();
            let bonuses = if wears && (is_pet || non_pets || is_bot || is_merc) {
                let ib = if is_merc {
                    crate::bonuses::ItemBonuses::calc_merc(level, &equipment, &self.rules)
                } else {
                    crate::bonuses::ItemBonuses::calc_npc(level, &equipment, &self.rules)
                };
                let mut ib = ib;
                if is_bot {
                    // Bot::CalcBonuses: CalcHeroicBonuses(&itembonuses), scaled by the bot's data buckets
                    let b = self.entity.npcs.get(&id).and_then(|n| n.bot.as_deref());
                    let empty = Default::default();
                    ib.calc_heroic(
                        self.entity.npcs[&id].class_,
                        &self.rules,
                        b.map_or(&empty, |b| &b.heroic_buckets),
                    );
                }
                let mut stat = ib.to_stat_bonuses();
                let mut worn = ib.worn_effects.clone();
                worn.extend(ib.focus_effects.iter().map(|&(s, l)| (s, l, false)));
                if !worn.is_empty()
                    && let Some(mob) = self.spell_mob(id)
                {
                    let (fx, _) = self.worn_fx_list(&mob, &worn);
                    let bm = crate::spell_bonuses::BonusMob {
                        level: i32::from(level),
                        ..Default::default()
                    };
                    for f in &fx {
                        crate::spell_bonuses::apply_spell_bonus(&mut stat, &bm, f);
                    }
                }
                Some(Box::new(stat))
            } else {
                None
            };
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.item_key = key;
                n.item_bonuses = bonuses;
                n.combat.timers.timed_for = None;
                if n.bot.is_some() {
                    // Bot::CalcMaxHP / CalcMaxMana instead of the NPC's
                    bot_ids.push(id);
                } else if n.merc.is_some() {
                    // Merc::CalcMaxHP / CalcMaxMana / CalcMaxEndurance
                    merc_ids.push(id);
                } else {
                    crate::spell_effects::npc_calc_max_hp(n);
                }
            }
        }
        for id in bot_ids {
            self.bot_calc_vitals(id);
        }
        for id in merc_ids {
            self.merc_calc_vitals(id);
        }
    }

    /// `EntityList::MobProcess` (entity.cpp:457-524): which NPCs get their `Process()` this pass. In a zone with
    /// `idle_when_empty` and no client, none does but those whose spawn point has `path_when_zone_idle`, unless a
    /// script asked (`eq.process_mobs_while_zone_empty`) or the last client left less than `seconds_before_idle` ago.
    /// Every pass that stands for a part of `Process()` skips an NPC that is `asleep` without looking at its timers,
    /// so one that ran out meanwhile fires once when it wakes. A sleeping NPC is still removed when it depops, still
    /// walks the path it was on (`movement_process`), and its quest timers still fire.
    pub(crate) async fn update_sleepers(&mut self) {
        let numclients = self.numclients;
        let Some(z) = self.zone.as_mut() else { return };
        let (idle_when_empty, secs_idle) = (z.idle_when_empty, z.seconds_before_idle);
        let sp = &mut z.spawns;
        let mut settled = false;
        let mut idle = false;
        if idle_when_empty {
            if numclients == 0 && sp.old_client_count > 0 && secs_idle > 0 {
                log!(
                    Info,
                    "Zone will go into an idle state after [{secs_idle}] seconds."
                );
                sp.mob_settle_timer.start(secs_idle.wrapping_mul(1000));
            }
            if numclients == 0 && sp.mob_settle_timer.check() {
                log!(Info, "Zone has gone idle after [{secs_idle}] seconds.");
                sp.mob_settle_timer.disable();
                settled = true;
            }
            if (numclients > 0 || sp.mob_settle_timer.check()) && sp.mob_settle_timer.enabled() {
                log!(Info, "Zone is no longer scheduled to go idle.");
                sp.mob_settle_timer.disable();
            }
            sp.old_client_count = numclients;
            idle = numclients == 0 && !sp.quest_idle_override && !sp.mob_settle_timer.enabled();
        }
        // the spawn points whose NPCs go on in an idle zone: few or none of them
        let path_idle_spawns: Vec<u32> = sp
            .spawn2_list
            .iter()
            .filter(|s| idle && s.path_when_zone_idle)
            .map(|s| s.spawn2_id)
            .collect();
        for n in self.entity.npcs.values_mut() {
            n.asleep = idle && !(n.spawn2_id != 0 && path_idle_spawns.contains(&n.spawn2_id));
        }
        if settled {
            self.clear_trader_and_buyer_tables().await;
        }
    }

    /// `EntityList::CheckToClearTraderAndBuyerTables` (entity.cpp:5997): a Bazaar that goes idle drops the trader
    /// and buyer rows of its instance.
    async fn clear_trader_and_buyer_tables(&mut self) {
        use eq_db_repos::tables::{buyer::Buyer, trader::Trader};
        let Some((zone, instance)) = self
            .zone
            .as_ref()
            .filter(|z| z.zone_id == crate::trader::BAZAAR_ZONE_ID)
            .map(|z| (z.zone_id, z.instance_id))
        else {
            return;
        };
        let db = self.db.clone();
        let here = format!("`char_zone_id` = {zone} AND `char_zone_instance_id` = {instance}");
        let done = async {
            let mut c = db.conn().await?;
            db.repo::<Trader>().delete_where(&mut c, &here).await?;
            let (lines, items) = (db.t("buyer_buy_lines"), db.t("buyer_trade_items"));
            db.repo::<Buyer>()
                .delete_buyers(&mut c, zone, instance, &lines, &items)
                .await?;
            Ok::<_, mysql_async::Error>(())
        }
        .await;
        match done {
            Ok(()) => log!(
                Trading,
                "Removed trader and buyer entries for Zone ID [{zone}] and Instance ID [{instance}]"
            ),
            Err(e) => log!(Error, "Removing the trader and buyer entries: {e}"),
        }
    }

    /// The NPCs' part of `EntityList::MobProcess` (clients are processed in process_clients); those
    /// `update_sleepers` left `asleep` are passed over.
    pub async fn npc_process_all(&mut self) {
        self.pets_tick();
        self.swarm_pets_tick();
        self.auras_tick().await;
        self.refresh_pet_owner_bonuses();
        self.npc_regen_tick();
        self.refresh_npc_item_bonuses();
        let bots: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.bot.is_some() && !n.asleep)
            .map(|(&i, _)| i)
            .collect();
        for id in bots {
            self.bot_process(id).await;
        }
        // Merc::Process (merc_process.rs): a merc is never given NPC::Process
        Box::pin(self.merc_process_all()).await;
        self.scan_npc_aggro();
        self.npc_to_npc_aggro_scan();
        self.sync_aggro();
        self.send_pvp_announcements();
        self.pe_drain();
        self.ai_events();
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for &id in &ids {
            let Some(n) = self.entity.npcs.get(&id) else {
                continue;
            };
            // nothing below acts for an NPC with no one to fight, forget or calm down, which is most of them
            let idle = n.combat.hate.is_empty()
                && !n.combat.enraged
                && n.combat.feign_memory.is_empty()
                && n.combat.target.is_none()
                && n.combat.timers.timed_for.is_none();
            if n.aura.is_some() || n.asleep || idle {
                continue;
            }
            // Bot::Process does not run NPC::Process: no hate list ageing, enrage, tether or feign memory
            if n.bot.is_none() {
                self.npc_engaged_upkeep(id);
                self.npc_feign_memory_tick(id);
            }
            self.npc_melee_tick(id).await;
        }
        // what the pets (and whoever fights them) need: NPC targets' bodies, owners' positions
        let target_bodies = self.ai_target_bodies();
        let owner_positions = self.pet_owner_positions();
        // where the mobs that NPCs follow (eq.follow) stand
        let follow_positions: std::collections::HashMap<u16, [f32; 4]> = self
            .entity
            .npcs
            .values()
            .filter(|n| n.follow_id != 0)
            .filter_map(|n| {
                let t = n.follow_id;
                self.entity
                    .clients
                    .get(&t)
                    .map(|c| c.position)
                    .or_else(|| self.entity.npcs.get(&t).map(|f| f.position))
                    .map(|p| (t, p))
            })
            .collect();
        // the bots' AI plans (bot/ai.rs: group, follow mob)
        let mut bot_plans = self.bot_ai_plans();
        bot_plans.retain(|id, _| self.entity.npcs.get(id).is_some_and(|n| !n.asleep));
        let mut outcomes = vec![];
        let mut appearance = vec![];
        let mut updates = vec![];
        // combat range, positioning and turning come before the casting (bot.cpp:2380-2430)
        if let Some(z) = self.zone.as_mut() {
            let sp = &mut z.spawns;
            let mut ctx = Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: current_time64(),
                out: &mut updates,
            };
            for (id, plan) in bot_plans.iter_mut() {
                if plan.fight
                    && !plan.returning_move
                    && let Some(n) = self.entity.npcs.get_mut(id)
                {
                    crate::bot::ai::pre_cast(&mut ctx, n, plan, sp.random.as_mut());
                }
            }
        }
        let mut shots = Vec::new();
        let bot_casting = self.bot_ai_cast_pass_shots(&bot_plans, &mut shots);
        for (bot, target) in shots {
            Box::pin(self.bot_ranged_volley(bot, target)).await;
        }
        let area = self.fear_area();
        // the blind run at a moving target: which targets move
        let mut npcs = self.entity.npcs.values();
        let blind = npcs.any(|n| n.mob.buffs.stats.more.is_blind);
        let moving: std::collections::HashSet<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| c.animation != 0)
            .map(|(&id, _)| id)
            .chain(
                self.entity
                    .npcs
                    .iter()
                    .filter(|(_, n)| n.moving)
                    .map(|(&id, _)| id),
            )
            .filter(|_| blind)
            .collect();
        {
            let Some(z) = self.zone.as_mut() else { return };
            let sp = &mut z.spawns;
            let mut ctx = Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: current_time64(),
                out: &mut updates,
            };
            for id in ids {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    continue;
                };
                // an Aura has its own Process (aura.rs)
                if n.aura.is_some() {
                    continue;
                }
                // MobProcess of a sleeping mob only asks `GetDepop()`
                if n.asleep {
                    if n.p_depop {
                        outcomes.push((id, None));
                    }
                    continue;
                }
                // NPC::Process: a pushed NPC is moved before anything else
                if n.forced_movement != 0 {
                    crate::forced_movement::process_forced_movement(&mut ctx, n);
                }
                if !n.p_depop && (n.combat.stun.active() || n.buffs.mezzed) {
                    if n.moving {
                        movement::stop_navigation(n);
                    }
                    continue;
                }
                // a merc's Process (merc_process.rs) ran before the loop; a depopping one goes through the removal
                if n.merc.is_some() && !n.p_depop {
                    continue;
                }
                // Mob::AI_Process: `if (IsCasting()) return;` (mob_ai.cpp:973): an NPC in the middle of a cast neither pursues, nor
                // follows, nor walks its path (a bot's own AI has its casting gate)
                if !n.p_depop && n.bot.is_none() && n.mob.casting.is_casting() {
                    // the think timer is asked (and restarted) before the casting return (mob_ai.cpp:969-974)
                    n.ai_think_timer.check();
                    continue;
                }
                // Bot::AI_Process (bot/ai.rs): an engaged bot still falls through to the NPC code
                if let Some(plan) = bot_plans.get(&id).copied() {
                    if bot_casting.contains(&id) {
                        continue;
                    }
                    if !n.p_depop && crate::bot::ai::step(&mut ctx, n, plan, sp.random.as_mut()) {
                        continue;
                    }
                } else if n.bot.is_some() && !n.p_depop {
                    // a bot with no owner does nothing (Bot::Process returns before the AI); a depopping
                    // one goes through the NPC removal below
                    continue;
                }
                // Mob::AI_Process's engaged part: fear, leash, pursuit (movement only; the
                // swings are npc_melee_tick). An engaged or fleeing NPC runs on the think timer.
                // a stopped or regrouping pet is not engaged (mob_ai.cpp:979), whatever its target
                let held = n.pet.as_ref().is_some_and(|p| p.stop || p.regroup);
                let target = n
                    .combat
                    .target
                    .filter(|_| !held)
                    .and_then(|id| target_bodies.get(&id).copied())
                    .map(|to| {
                        let los = ctx.map.is_none()
                            || movement::check_los_fn(
                                ctx.map, n, to.pos[0], to.pos[1], to.pos[2], to.size,
                            );
                        (to, los)
                    });
                if (target.is_some() || n.ai.currently_fleeing) && !n.p_depop {
                    if !n.ai_think_timer.check() {
                        continue;
                    }
                    // `moving && CanOpenDoors()`: a mob in pursuit opens the doors in its way (mob_ai.cpp:983-987)
                    if n.moving && n.ai_scan_door_timer.check() {
                        n.wp.scan_doors = true;
                    }
                    let area = crate::ai::FearArea {
                        target_moving: n.combat.target.is_some_and(|t| moving.contains(&t)),
                        ..area
                    };
                    if crate::ai::engaged_step(&mut ctx, n, sp.random.as_mut(), target, area) {
                        continue;
                    }
                }
                if n.pet.is_some() {
                    // Mob::AI_Process's pet branch: do as we're told
                    if n.moving && n.ai_scan_door_timer.check() {
                        n.wp.scan_doors = true;
                    }
                    if n.p_depop {
                        outcomes.push((id, None));
                    } else {
                        let owner = n.pet.as_ref().and_then(|p| owner_positions.get(&p.owner));
                        Server::pet_idle(&mut ctx, n, owner.copied(), &mut appearance);
                    }
                    continue;
                }
                if n.follow_id != 0 && n.pet.is_none() && !n.p_depop {
                    // Mob::AI_Process: "Entity has been assigned another entity to follow"
                    if n.moving && n.ai_scan_door_timer.check() {
                        n.wp.scan_doors = true;
                    }
                    let Some(goal) = follow_positions.get(&n.follow_id).copied() else {
                        n.follow_id = 0;
                        n.follow_distance = 100;
                        n.follow_can_run = true;
                        continue;
                    };
                    if n.is_rooted() || !n.ai_movement_timer.check() {
                        continue;
                    }
                    let d = {
                        let [dx, dy, dz] = std::array::from_fn(|i| n.position[i] - goal[i]);
                        dx * dx + dy * dy + dz * dz
                    };
                    if d >= n.follow_distance as f32 {
                        let run = n.follow_can_run && d >= (n.follow_distance + 150) as f32;
                        movement::navigate_to(
                            &mut ctx,
                            n,
                            goal[0],
                            goal[1],
                            goal[2],
                            if run {
                                movement::Mode::Running
                            } else {
                                movement::Mode::Walking
                            },
                        );
                    } else {
                        n.moved = false;
                        movement::stop_navigation(n);
                    }
                    continue;
                }
                let dead = !npc_process(
                    &mut ctx,
                    n,
                    sp.random.as_mut(),
                    &mut appearance,
                    &mut outcomes,
                );
                if dead {
                    outcomes.push((id, None));
                }
            }
        }
        self.deliver_updates(updates);
        for (id, a) in appearance {
            self.npc_appearance_packet(id, a, false);
        }
        let openers: Vec<u16> = self
            .entity
            .npcs
            .iter_mut()
            .filter_map(|(id, n)| std::mem::take(&mut n.wp.open_doors_near).then_some(*id))
            .collect();
        for id in openers {
            self.open_doors_near(id);
        }
        let scanners: Vec<u16> = self
            .entity
            .npcs
            .iter_mut()
            .filter_map(|(id, n)| std::mem::take(&mut n.wp.scan_doors).then_some(*id))
            .collect();
        for id in scanners {
            self.handle_door_open(id);
        }
        // ClearFeignMemory: each remembered client still here lets go of the NPC (RemoveXTarget)
        let forgotten: Vec<(u16, Vec<u16>)> = self
            .entity
            .npcs
            .iter_mut()
            .filter(|(_, n)| !n.combat.feign_forgotten.is_empty())
            .map(|(id, n)| (*id, std::mem::take(&mut n.combat.feign_forgotten)))
            .collect();
        for (id, cids) in forgotten {
            for cid in cids {
                self.client_remove_xtarget(cid, id);
            }
        }
        // EVENT_WAYPOINT_ARRIVE (the waypoint number the NPC reached)
        let arrivals: Vec<(u16, i32)> = self
            .entity
            .npcs
            .iter_mut()
            .filter_map(|(id, n)| n.wp.arrived.take().map(|w| (*id, w)))
            .collect();
        for (id, wp) in arrivals {
            self.quest_event_npc(
                crate::quest::Event::WaypointArrive,
                id,
                None,
                &wp.to_string(),
                0,
                &[],
            );
        }
        // EVENT_WAYPOINT_DEPART (the waypoint number the NPC left)
        let departures: Vec<(u16, i32)> = self
            .entity
            .npcs
            .iter_mut()
            .filter_map(|(id, n)| n.wp.departed.take().map(|w| (*id, w)))
            .collect();
        for (id, wp) in departures {
            self.quest_event_npc(
                crate::quest::Event::WaypointDepart,
                id,
                None,
                &wp.to_string(),
                0,
                &[],
            );
        }
        for (id, o) in outcomes {
            match o {
                Some(Outcome::Depop(start)) => {
                    self.npc_depop(id, start).await;
                    // AI_SetupNextWaypoint: found_spawn->SetNPCPointerNull()
                    let s2 = self.entity.npcs.get(&id).map_or(0, |n| n.spawn2_id);
                    if let Some(z) = self.zone.as_mut()
                        && let Some(s) = z
                            .spawns
                            .spawn2_list
                            .iter_mut()
                            .find(|s| s.spawn2_id == s2 && s2 != 0)
                    {
                        s.npc = None;
                    }
                }
                None => self.remove_npc(id),
            }
        }
    }

    /// The clients' side of SendCommandToClients for the queued updates.
    pub fn deliver_updates(&mut self, updates: Vec<Update>) {
        if updates.is_empty() {
            return;
        }
        let short = self.rules.r("Pathing:ShortMovementUpdateRange");
        let long = self.rules.i("Range:MobCloseScanDistance") as f32;
        for u in updates {
            self.quest_npc_area_move(u.mob_id, [u.position[0], u.position[1], u.position[2]]);
            let b = pod::to_vec(&u.packet);
            for c in self.entity.clients.values_mut() {
                // c->IsIdle(): not tested here; `queue` drops the update of an idle client (afk.rs,
                // Character:AutoIdleFilterPackets)
                if !movement::range_matches(&u, &c.position, short, long) {
                    continue;
                }
                let st = &mut self.movement_stats;
                st.total += 1;
                if u.anim != 0 {
                    st.movement += 1;
                } else if u.packet.delta_heading() != 0 {
                    st.heading += 1;
                } else {
                    st.position += 1;
                }
                if c.last_seen_mob_position.get(&u.mob_id) == Some(&u.position) && u.anim == 0 {
                    continue;
                }
                c.queue(OP_ClientUpdate, b.clone());
                c.last_seen_mob_position.insert(u.mob_id, u.position);
            }
        }
    }

    /// MobMovementManager::Process (the last step of Zone::Process).
    pub fn movement_process(&mut self) {
        let mut updates = vec![];
        {
            let Some(z) = self.zone.as_mut() else { return };
            let sp = &mut z.spawns;
            let mut ctx = Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: current_time64(),
                out: &mut updates,
            };
            for n in self.entity.npcs.values_mut() {
                movement::process(&mut ctx, n);
            }
        }
        self.deliver_updates(updates);
        // EntityList::ProcessMove runs on every movement step, not only when clients are told
        if !self.quest_prox.areas.is_empty() {
            let walking: Vec<(u16, [f32; 3])> = self
                .entity
                .npcs
                .iter()
                .filter(|(_, n)| n.moving)
                .map(|(&id, n)| (id, [n.position[0], n.position[1], n.position[2]]))
                .collect();
            for (id, at) in walking {
                self.quest_npc_area_move(id, at);
            }
        }
        let evading: Vec<u16> = self
            .entity
            .npcs
            .iter_mut()
            .filter_map(|(&id, n)| std::mem::take(&mut n.mv.evade).then_some(id))
            .collect();
        for id in evading {
            self.npc_evade_combat(id);
        }
    }

    /// main.cpp's frame_time for this loop pass.
    pub fn update_frame_time(&mut self) {
        let Some(z) = self.zone.as_mut() else { return };
        let sp = &mut z.spawns;
        let now = std::time::Instant::now();
        sp.frame_time = match sp.fixed_frame_time {
            Some(f) => f,
            None => sp.frame_prev.map_or(0.0, |p| (now - p).as_secs_f64()),
        };
        sp.frame_prev = Some(now);
    }

    /// The spawn parts of Zone::Process: spawn conditions, the 1 s spawn2 pass, delayed grids.
    pub async fn zone_spawn_process(&mut self) {
        let (short, inst) = self.here();
        let tod = self.tod();
        let ev_min = self.rules.i("Zone:SpawnEventMin");
        let fx = match self.zone.as_mut() {
            Some(z) => z.spawns.conditions.process((&short, inst), &tod, ev_min),
            None => return,
        };
        self.apply_cond_effects(fx).await;
        if self
            .zone
            .as_mut()
            .is_some_and(|z| z.spawns.spawn2_timer.check())
        {
            let mut i = 0;
            while i < self.zone.as_ref().map_or(0, |z| z.spawns.spawn2_list.len()) {
                if self.spawn2_process(i).await {
                    i += 1;
                } else if let Some(z) = self.zone.as_mut() {
                    z.spawns.spawn2_list.remove(i);
                }
            }
        }
        if self
            .zone
            .as_mut()
            .is_some_and(|z| z.spawns.initgrids_timer.check())
        {
            if let Some(z) = self.zone.as_mut() {
                z.spawns.initgrids_timer.disable();
            }
            let n = self.zone.as_ref().map_or(0, |z| z.spawns.spawn2_list.len());
            for i in 0..n {
                self.spawn2_load_grid(i, 0);
            }
        }
    }

    /// Zone::Depop(StartSpawnTimer): every NPC depops, the type cache is cleared and the
    /// spawn groups are reloaded.
    pub async fn zone_depop(&mut self, start_spawn_timer: bool) {
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for id in ids {
            // EntityList::Depop: the pets of a player and the horses are kept
            // (and the bots, which are no NPC of npc_list; a bot's pet is a pet of the bots' owners' kind)
            if self
                .entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.is_horse || n.bot.is_some())
                || self.pet_owner_of(id).is_some_and(|o| {
                    self.entity.clients.contains_key(&o)
                        || self.entity.npcs.get(&o).is_some_and(|n| n.bot.is_some())
                })
            {
                continue;
            }
            self.npcs.limits.remove(&id);
            if let Some(n) = self.entity.npcs.get(&id) {
                let p = findable_packet(n, true);
                self.send_findable(p);
            }
            self.npc_depop(id, start_spawn_timer).await;
        }
        // Zone::Depop: the traps stop until the repop sets them again
        self.clear_trap_pointers();
        self.update_all_traps(false, false).await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable.clear();
            // The C++ clears the cache of `database` here, while the lists are in the one of `content_db`: a repop there keeps the old
            // spells. Not kept: a repop is what a GM uses to see an edit, and it shows it here since the lists were never cached.
            z.spawns.spell_lists = Default::default();
            z.spawns.spawn_group_list.clear();
        }
        // SpawnGroupList::ReloadSpawnGroups
        self.load_zone_spawn_groups().await;
    }

    /// Zone::Repop(is_forced)
    pub async fn zone_repop(&mut self, is_forced: bool) {
        self.zone_depop(false).await;
        if is_forced {
            // ClearSpawnTimers
            let ids: Vec<String> = self
                .zone
                .as_ref()
                .map(|z| {
                    z.spawns
                        .spawn2_list
                        .iter()
                        .map(|s| s.spawn2_id.to_string())
                        .collect()
                })
                .unwrap_or_default();
            if !ids.is_empty() {
                let inst = self.zone.as_ref().map_or(0, |z| z.instance_id);
                let _ = self
                    .db
                    .raw(&format!(
                        "DELETE FROM `{}` WHERE `instance_id` = {inst} AND `id` IN ({})",
                        self.db.t("respawn_times"),
                        ids.join(", ")
                    ))
                    .await;
            }
        }
        if let Some(z) = self.zone.as_mut() {
            z.spawns.spawn2_list.clear();
        }
        // npc scale data, quest timers, zone timers: not ported
        log!(Info, "Loading spawn groups");
        if !self.load_zone_spawn_groups().await {
            log!(Error, "Loading spawn groups failed");
        }
        self.load_spawn_conditions().await;
        if self.rules.b("Zone:StateSavingOnShutdown")
            && self.zone.as_ref().is_some_and(|z| !z.spawns.state_kept)
        {
            let (zid, inst) = self
                .zone
                .as_ref()
                .map_or((0, 0), |z| (z.zone_id, z.instance_id));
            self.clear_zone_state(zid, inst).await;
        }
        let hooks = self.npc_hooks.clone();
        hooks.before_populate(self).await;
        self.populate_zone_spawn_list().await;
        self.load_grids().await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.initgrids_timer.start(0);
        }
        self.update_all_traps(true, true).await;
    }

    /// Client::SendMobPositions: every mob in the zone (clients, the client itself too, and NPCs) gets an
    /// OP_ClientUpdate at zone-in. The client treats its own position here differently from the spawn
    /// struct: a spot slightly in a wall or without floor sends it to the safe point if this is missing.
    pub fn send_mob_positions(&mut self, id: u16) {
        let mut ups: Vec<(u16, Vec<u8>)> = self
            .entity
            .clients
            .values()
            .filter(|c| c.id != 0)
            .map(|c| (c.id, pod::to_vec(&c.make_spawn_update())))
            .chain(
                self.entity
                    .npcs
                    .values()
                    .filter(|n| n.id != 0)
                    .map(|n| (n.id, pod::to_vec(&npc_position_update(n)))),
            )
            .collect();
        ups.sort_unstable_by_key(|u| u.0);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for (_, b) in ups {
                c.queue(OP_ClientUpdate, b);
            }
        }
    }

    /// The zone-in half of CompleteConnect: m_last_seen_mob_position starts at every NPC's spot.
    pub fn init_last_seen(&mut self, id: u16) {
        let seen: Vec<(u16, [f32; 4])> = self
            .entity
            .npcs
            .values()
            .map(|n| (n.id, n.position))
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.last_seen_mob_position.extend(seen);
        }
    }

    /// Client::CheckSendBulkNpcPositions(force): the NPCs the client has not seen where they are.
    pub fn check_send_bulk_npc_positions(&mut self, id: u16, force: bool) {
        let range = self.rules.i("Range:MobCloseScanDistance") as f32;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let moved = eq_map::position::distance_no_z(
            &Vec3::new(
                c.last_bulk_position[0],
                c.last_bulk_position[1],
                c.last_bulk_position[2],
            ),
            &Vec3::new(c.position[0], c.position[1], c.position[2]),
        );
        let ready = c.bulk_npc_pos_update_timer.check() || moved >= range;
        if !(ready || force) {
            return;
        }
        let mut updates = vec![];
        for n in self.entity.npcs.values() {
            let anim = if n.moving {
                if n.is_running {
                    n.runspeed_int()
                } else {
                    n.walkspeed_int()
                }
            } else {
                0
            };
            if c.last_seen_mob_position.get(&n.id) == Some(&n.position) {
                continue;
            }
            updates.push(Update {
                packet: movement::fill_command_struct(n, 0.0, 0.0, 0.0, 0.0, anim),
                range: movement::RANGE_ANY,
                mob_id: n.id,
                position: n.position,
                anim,
            });
        }
        for u in updates {
            if movement::update_wanted(
                &u,
                &c.position,
                c.last_seen_mob_position.get(&u.mob_id),
                0.0,
                0.0,
            ) {
                c.queue(OP_ClientUpdate, pod::to_vec(&u.packet));
                c.last_seen_mob_position.insert(u.mob_id, u.position);
            }
        }
        c.last_bulk_position = c.position;
    }

    /// worldserver.cpp ServerOP_SpawnCondition: a condition another zone changed.
    pub async fn world_spawn_condition(&mut self, d: &[u8]) {
        if d.len() != 12 || self.zone.is_none() {
            return;
        }
        let cid = u16::from_le_bytes([d[8], d[9]]);
        let value = i16::from_le_bytes([d[10], d[11]]);
        let (short, inst) = self.here();
        let Some(z) = self.zone.as_mut() else { return };
        let fx = z
            .spawns
            .conditions
            .set_condition((&short, inst), &short, inst, cid, value, true);
        self.apply_cond_effects(fx).await;
    }

    /// SpawnConditionManager::ToggleEvent: an event of this zone changes in memory, one of another
    /// zone in the database (and that zone is told through world).
    pub async fn toggle_spawn_event(
        &mut self,
        event_id: u32,
        enabled: bool,
        strict: bool,
        reset_base: bool,
    ) {
        let now = unix_now();
        let Some(z) = self.zone.as_mut() else { return };
        let eq_now = z.zone_time.get_current_eq_time_of_day(now);
        let c = &mut z.spawns.conditions;
        if let Some(e) = c.spawn_events.iter_mut().find(|e| e.id == event_id) {
            if e.enabled != enabled || reset_base || e.strict != strict {
                e.enabled = enabled;
                e.strict = strict;
                if reset_base && let Some(mut t) = eq_now {
                    crate::eqtime::add_minutes(e.period, &mut t);
                    e.next = t;
                }
                let ev = *e;
                c.find_nearest_event();
                self.apply_cond_effects(vec![CondEffect::SaveEvent(ev)])
                    .await;
            }
            return;
        }
        // another zone's event: the row changes and that zone is told
        let db = self.db.clone();
        let mut row = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<SpawnEvents>().find_one(&mut c, event_id).await
            }
            .await,
            "LoadSpawnEvent",
        );
        if row.id == 0 || (row.enabled != 0) == enabled && !reset_base {
            return;
        }
        row.enabled = enabled as i8;
        if reset_base && let Some(mut t) = eq_now {
            crate::eqtime::add_minutes(row.period, &mut t);
            row.next_minute = t.minute;
            row.next_hour = t.hour;
            row.next_day = t.day;
            row.next_month = t.month;
            row.next_year = t.year;
        }
        let zone_short = row.zone.clone();
        ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<SpawnEvents>().update_one(&mut c, &row).await
            }
            .await,
            "UpdateSpawnEvent",
        );
        let mut b = self.store.zone_id(&zone_short).to_le_bytes().to_vec();
        b.extend(event_id.to_le_bytes());
        self.world.send(crate::servertalk::OP_SPAWN_EVENT, &b);
    }

    /// worldserver.cpp ServerOP_SpawnEvent: SpawnConditionManager::ReloadEvent.
    pub async fn world_spawn_event(&mut self, d: &[u8]) {
        if d.len() != 8 || self.zone.is_none() {
            return;
        }
        let event_id = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let db = self.db.clone();
        let e = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<SpawnEvents>().find_one(&mut c, event_id).await
            }
            .await,
            "LoadSpawnEvent",
        );
        if e.id == 0 {
            log!(
                Spawns,
                "Failed to reload event [{event_id}] from the database"
            );
            return;
        }
        let ev = crate::spawn2::SpawnEvent::from_row(&e);
        let Some(z) = self.zone.as_mut() else { return };
        let c = &mut z.spawns.conditions;
        match c.spawn_events.iter_mut().find(|x| x.id == event_id) {
            Some(x) => *x = ev,
            None => c.spawn_events.push(ev),
        }
        c.find_nearest_event();
    }
}

/// NPC::Process for an idle NPC: depop, else the AI. False = remove it.
fn npc_process(
    ctx: &mut Ctx,
    n: &mut Npc,
    rng: &mut dyn ZoneRandom,
    appearance: &mut Vec<(u16, u8)>,
    outcomes: &mut Vec<(u16, Option<Outcome>)>,
) -> bool {
    if n.p_depop {
        return false;
    }
    if n.buffs.rooted {
        if n.moving {
            movement::stop_navigation(n);
        }
        return true;
    }
    // the regen ticks (`npc_regen_tick`), swarm timers (`swarm_pets_tick`), enrage (`process_enrage`), signals
    // (`quest_process`) and emotes (npc_emotes.rs) are run by the server, not here
    if let Some(o) = movement::ai_process(ctx, n, rng, appearance) {
        outcomes.push((n.id, Some(o)));
    }
    true
}

/// Mob::MakeSpawnUpdate for an NPC (SendPositionToClients).
pub fn npc_position_update(n: &Npc) -> crate::structs::emu::PlayerPositionUpdateServer_Struct {
    use crate::client::{float_to_eq10, float_to_eq12, float_to_eq13, float_to_eq19};
    let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct = pod::zeroed();
    u.spawn_id = n.id;
    u.set_x_pos(float_to_eq19(n.position[0]));
    u.set_y_pos(float_to_eq19(n.position[1]));
    u.set_z_pos(float_to_eq19(n.position[2]));
    u.set_delta_x(float_to_eq13(n.delta[0]));
    u.set_delta_y(float_to_eq13(n.delta[1]));
    u.set_delta_z(float_to_eq13(n.delta[2]));
    u.set_heading(float_to_eq12(n.position[3]));
    // animation: NPCs have pRunAnimSpeed 0 when idle (the AI never sets it here)
    u.set_animation(0);
    u.set_delta_heading(float_to_eq10(n.delta[3]));
    u
}

/// Keep `Arc` in scope for the hook type.
pub type NpcHooksRef = Arc<dyn crate::npc_hooks::NpcHooks>;

/// `FindableNPC_Struct` (112 bytes): action (1 = remove), entity id, clean name, last name, race, class, 0x16 0x06 0x24.
pub(crate) fn findable_packet(n: &Npc, remove: bool) -> Vec<u8> {
    let mut b = vec![0u8; 112];
    b[0..4].copy_from_slice(&u32::from(remove).to_le_bytes());
    b[4..8].copy_from_slice(&u32::from(n.id).to_le_bytes());
    let clean = eq_db_repos::latin1_encode(&crate::quest::clean_mob_name(
        &eq_db_repos::latin1_decode(&n.name),
    ));
    let nm = clean.len().min(63);
    b[8..8 + nm].copy_from_slice(&clean[..nm]);
    let ln = n.lastname.len().min(31);
    b[72..72 + ln].copy_from_slice(&n.lastname[..ln]);
    b[104..108].copy_from_slice(&u32::from(n.race).to_le_bytes());
    b[108] = n.class_;
    b[109..112].copy_from_slice(&[0x16, 0x06, 0x24]);
    b
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    /// `IPathfinder::Load` looks at `<server>/maps/nav/<zone>.nav`, not under `MapDir`
    #[test]
    fn the_nav_file_is_under_the_server_maps_folder() {
        assert_eq!(
            nav_file(Path::new("/srv/eq"), "qeynos2"),
            Path::new("/srv/eq/maps/nav/qeynos2.nav")
        );
    }

    /// A map file of a known version that does not parse is told by its version (`Failed to load V2 Map File`)
    #[test]
    fn a_map_file_says_its_version_from_its_first_word() {
        let d = std::env::temp_dir().join(format!("zz_mapver_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (name, bytes, want) in [
            ("v1.map", &[0u8, 0, 0, 1, 9][..], Some(1)),
            ("v2.map", &[0, 0, 0, 2][..], Some(2)),
            ("short.map", &[0, 0][..], None),
            // the whole word: a V1 with something else in its low bytes is no known version
            ("odd.map", &[5, 0, 0, 1][..], None),
        ] {
            std::fs::write(d.join(name), bytes).unwrap();
            assert_eq!(map_file_version(&d.join(name)), want, "{name}");
        }
        assert_eq!(map_file_version(&d.join("none.map")), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod idle_zone_tests {
    use super::*;
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;

    /// A zone without clients, and a hurt NPC in it with a buff, a regen tic, a cast timer and a script tic: all
    /// due at the next pass after six seconds. Rooted and "moving", so the AI pass that runs it stops it.
    fn hurt_npc(spawn2_id: u32) -> (crate::Server, u16) {
        crate::timer::set_for_test(1000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        // or the empty zone shuts itself down under the test
        z.static_zone = true;
        s.zone = Some(z);
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(960, 1, 10, 100, true));
        let mut t = crate::npc_types::NpcType {
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        t.combat.hp_regen = 5;
        let id = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        let row = CharacterBuffs {
            spell_id: 960,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.spawn2_id = spawn2_id;
        n.current_hp = 500;
        n.buffs.slots = vec![Some(Buff { row, caster: id })];
        n.buffs.rooted = true;
        n.moving = true;
        (s, id)
    }

    /// What one pass after six more seconds did to it: (hp healed, buff tics, AI ran, cast pass looked)
    async fn pass(s: &mut crate::Server, id: u16) -> (i64, i32, bool, bool) {
        s.entity.npcs.get_mut(&id).unwrap().ai.bare_autocast = Some(Timer::new(1000));
        crate::timer::set_for_test(crate::timer::current_time() + 6001);
        let tics = |s: &crate::Server| {
            let b = s.entity.npcs[&id].buffs.slots[0].as_ref();
            b.map_or(0, |b| b.row.ticsremaining)
        };
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.moving = true;
        let before = (n.current_hp, tics(s));
        s.process().await;
        let n = s.entity.npcs.get_mut(&id).unwrap();
        // the cast pass read the autocast timer that ran out
        let looked = !n.ai.bare_autocast.as_mut().unwrap().check();
        let healed = n.current_hp - before.0;
        let ran = !n.moving;
        let after = tics(s);
        (healed, before.1 - after, ran, looked)
    }

    const ASLEEP: (i64, i32, bool, bool) = (0, 0, false, false);

    fn awake(r: (i64, i32, bool, bool)) -> bool {
        r.0 > 0 && r.1 == 1 && r.2 && r.3
    }

    /// `EntityList::MobProcess`: in an idle zone an NPC neither regenerates, tics its buffs, runs its AI nor casts.
    #[tokio::test]
    async fn an_npc_of_an_idle_zone_does_nothing() {
        let (mut s, id) = hurt_npc(0);
        for _ in 0..3 {
            assert_eq!(pass(&mut s, id).await, ASLEEP);
        }
        assert!(s.entity.npcs[&id].asleep);
    }

    /// The first pass with a client runs each timer that ran out while the NPC slept once, not once for every time
    /// it would have fired (`Timer::Check`).
    #[tokio::test]
    async fn an_npc_that_wakes_has_one_tic_not_all_it_slept_through() {
        let (mut s, id) = hurt_npc(0);
        let (mut reference, other) = hurt_npc(0);
        reference.numclients = 1;
        let one = pass(&mut reference, other).await;
        assert!(awake(one), "{one:?}");

        for _ in 0..10 {
            pass(&mut s, id).await;
        }
        assert_eq!(s.entity.npcs[&id].current_hp, 500, "hurt as it was left");
        s.numclients = 1;
        assert_eq!(pass(&mut s, id).await, one);
        // and nothing is left over for the pass after, with no time gone by
        let hp = s.entity.npcs[&id].current_hp;
        s.process().await;
        assert_eq!(s.entity.npcs[&id].current_hp, hp);
    }

    /// What keeps an NPC of an empty zone going: a spawn point that paths while idle, a script's
    /// `eq.process_mobs_while_zone_empty`, and `seconds_before_idle` after the last client left.
    #[tokio::test]
    async fn a_path_idle_spawn_a_script_and_the_settle_time_keep_an_npc_going() {
        for (spawn2_id, path_idle) in [(1, false), (2, true)] {
            let (mut s, id) = hurt_npc(spawn2_id);
            let z = s.zone.as_mut().unwrap();
            let p = crate::spawn2::Spawn2::new(
                spawn2_id,
                0,
                [0.0; 4],
                0,
                0,
                0,
                0,
                path_idle,
                0,
                0,
                true,
                0,
                z.spawns.random.as_mut(),
            );
            z.spawns.spawn2_list.push(p);
            let r = pass(&mut s, id).await;
            assert_eq!(
                awake(r),
                path_idle,
                "path_when_zone_idle {path_idle}: {r:?}"
            );
        }

        let (mut s, id) = hurt_npc(0);
        s.zone.as_mut().unwrap().spawns.quest_idle_override = true;
        let r = pass(&mut s, id).await;
        assert!(awake(r), "script: {r:?}");
        s.zone.as_mut().unwrap().spawns.quest_idle_override = false;
        assert_eq!(pass(&mut s, id).await, ASLEEP);

        let (mut s, id) = hurt_npc(0);
        s.zone.as_mut().unwrap().seconds_before_idle = 20;
        s.numclients = 1;
        assert!(awake(pass(&mut s, id).await));
        s.numclients = 0;
        // six seconds a pass: three are inside the twenty seconds
        for i in 0..3 {
            let r = pass(&mut s, id).await;
            assert!(awake(r), "pass {i} after the client left: {r:?}");
        }
        pass(&mut s, id).await;
        assert_eq!(pass(&mut s, id).await, ASLEEP, "settled");
    }

    /// The passes outside `npc_process_all`'s loop that stand for a part of `Process()` leave a sleeping NPC's
    /// timers unread: EVENT_TICK's, the NPC to NPC aggro scan's and a swarm pet's.
    #[tokio::test]
    async fn a_sleeping_npc_keeps_its_script_scan_and_swarm_timers() {
        let (mut s, id) = hurt_npc(0);
        s.zone.as_mut().unwrap().can_combat = true;
        let owner = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.npc_aggro = true;
        n.ai.scan_area = Some(Timer::new(1000));
        n.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner_bonus: Default::default(),
            owner,
            duration: Timer::new(1000),
            target: 0,
        });
        s.update_sleepers().await;
        assert!(s.entity.npcs[&id].asleep);
        crate::timer::set_for_test(8000);
        s.process_npc_tick_events().await;
        s.npc_to_npc_aggro_scan();
        s.swarm_pets_tick();
        let n = s.entity.npcs.get_mut(&id).unwrap();
        assert!(n.quest_tic.check(), "EVENT_TICK");
        assert!(n.ai.scan_area.as_mut().unwrap().check(), "aggro scan");
        assert!(!n.p_depop, "swarm pet");
        s.entity.npcs.get_mut(&owner).unwrap().p_depop = true;
        s.swarm_pets_tick();
        assert!(s.entity.npcs[&id].p_depop, "it goes with its owner");
    }

    /// MobProcess still asks a sleeping mob `GetDepop()`.
    #[tokio::test]
    async fn a_sleeping_npc_that_depops_is_removed() {
        let (mut s, id) = hurt_npc(0);
        s.process().await;
        s.entity.npcs.get_mut(&id).unwrap().p_depop = true;
        s.process().await;
        assert!(!s.entity.npcs.contains_key(&id));
    }
    /// An empty zone runs no NPC but those whose spawn point paths while idle (MobProcess, `path_when_zone_idle`).
    #[tokio::test]
    async fn an_empty_zone_runs_only_the_npcs_that_path_while_idle() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        for (spawn2_id, path_idle) in [(1, false), (2, true)] {
            let p = crate::spawn2::Spawn2::new(
                spawn2_id,
                0,
                [0.0; 4],
                0,
                0,
                0,
                0,
                path_idle,
                0,
                0,
                true,
                0,
                z.spawns.random.as_mut(),
            );
            z.spawns.spawn2_list.push(p);
        }
        s.zone = Some(z);
        // a rooted NPC that is moving is told to stop by the pass that runs it
        let ids = [0, 1, 2].map(|spawn2_id| {
            let id = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.spawn2_id = spawn2_id;
            n.buffs.rooted = true;
            n.moving = true;
            id
        });
        s.update_sleepers().await;
        s.npc_process_all().await;
        let run = ids.map(|id| !s.entity.npcs[&id].mv.commands.is_empty());
        assert_eq!(
            run,
            [false, false, true],
            "no spawn point, idle, paths while idle"
        );
    }
}
