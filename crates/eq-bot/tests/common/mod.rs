//! (shared by the bot coverage scenarios) Full stack on loopback: rust-login (the real binary), rust-world and rust-zone in this process,
//! one scratch database prefix, and a bot that logs in, creates a character, zones in, sees NPCs,
//! says something, moves and camps. Skips without EQEMU_SERVER_DIR or a reachable database.
//!
//! Safety: every listener is on 127.0.0.1 with an ephemeral or pid-derived port (never 5998 5999 6000
//! 7778 9000 9001 9500 15900 or 7000-7100); every table is `zz_rustzone_eqbot<pid>_*`, dropped at the end.

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use eq_bot::{Bot, CharSpec, Config, Event};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;
use rust_world::config::Config as WorldConfig;
use rust_world::db::Db as WorldDb;
use rust_world::rules::Rules;
use rust_world::world::Ev as WorldEv;
use rust_world::{World, world};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

const KEY: &str = "eqbottestkey";

/// copied with their rows (content the flows read), `*` = all rows
const FULL: &[&str] = &[
    "zone",
    "zone_points",
    "doors",
    "object",
    "ground_spawns",
    "object_contents",
    "blocked_spells",
    "start_zones",
    "starting_items",
    "char_create_combinations",
    "char_create_point_allocations",
    "skill_caps",
    "content_flags",
    "name_filter",
    "forage",
    "fishing",
    "rule_sets",
    "rule_values",
    "variables",
    "command_settings",
    "command_subsettings",
    "base_data",
    "damageshieldtypes",
    // Lua Zones:GetGraveyardX... read the graveyard row the zone row names
    "graveyard",
    // Pet::Pet / NPC::MakePet: what a pet spell summons (a bot's pet too), its equipment set and the beastlord faces
    "pets",
    "pets_equipmentset",
    "pets_equipmentset_entries",
    "pets_beastlord_data",
    // Zone::LoadLevelEXPMods: read at zone boot with Zone:LevelBasedEXPMods (on in the PEQ rule set); an
    // empty copy would zero every experience gain
    "level_exp_mods",
];
/// empty copies: what the flows write or look up
const EMPTY: &[&str] = &[
    // `GetBotSpells` (a bot's spell list is the `npc_spells` row of its class, 3001 + class - 1, with its `bot_spells_entries`)
    "npc_spells",
    // the effects list of an NPC (npc_spells_effects_id), read when it spawns
    "npc_spells_effects",
    "npc_spells_effects_entries",
    "account",
    // Client:SetAccountFlag / GetAccountFlag
    "account_flags",
    "character_data",
    "character_bind",
    // `#show peqzone_flags` and `#show quest_globals` read these
    "character_peqzone_flags",
    "quest_globals",
    // `#set title` creates a title row when the character has none
    "titles",
    // `OP_AdventureStatsRequest`, `OP_Report`
    "adventure_stats",
    "reports",
    "player_titlesets",
    "character_skills",
    "character_languages",
    "character_material",
    "character_leadership_abilities",
    "character_currency",
    "character_spells",
    "character_disciplines",
    "character_memmed_spells",
    "character_bandolier",
    "character_potionbelt",
    "zone_flags",
    "trader",
    "inventory",
    "sharedbank",
    "character_item_recast",
    "character_evolving_items",
    "inventory_snapshots",
    "data_buckets",
    "guild_members",
    "guilds",
    "guild_tributes",
    "tribute_levels",
    "character_pet_name",
    "account_ip",
    // Client:GetIPExemption / SetIPExemption
    "ip_exemptions",
    "group_id",
    "group_leaders",
    "raid_members",
    "raid_leaders",
    "tasks",
    // TaskManager::LoadTaskSets (eq.first_task_in_set and the like)
    "tasksets",
    // Saylink::GetOrSaveSaylink (eq.say_link)
    "saylink",
    "task_activities",
    "character_tasks",
    "character_activities",
    // eq.enable_task / disable_task
    "character_enabledtasks",
    "completed_tasks",
    "character_task_timers",
    "shared_tasks",
    "shared_task_members",
    "shared_task_activity_state",
    "shared_task_dynamic_zones",
    "completed_shared_tasks",
    "completed_shared_task_members",
    "completed_shared_task_activity_state",
    "instance_list",
    "instance_list_player",
    "loottable",
    "loottable_entries",
    "lootdrop",
    "lootdrop_entries",
    "merchantlist",
    "merchantlist_temp",
    "character_corpses",
    "character_corpse_items",
    "dynamic_zones",
    "dynamic_zone_members",
    "dynamic_zone_lockouts",
    "character_expedition_lockouts",
    "character_instance_safereturns",
    "player_event_log_settings",
    "npc_types_tint",
    // read at zone boot and for a world container; empty here
    "npc_emotes",
    "object_contents",
    // the combine scenario of a world container adds its own recipe
    "tradeskill_recipe",
    "tradeskill_recipe_entries",
    "char_recipe_list",
    // a tradeskill skill-up looks for a title that starts at the new value (TitleManager)
    "titles",
    "discovered_items",
    "spawn2_disabled",
    "spawn_conditions",
    "spawn_condition_values",
    "spawn_events",
    "respawn_times",
    "login_accounts",
    "login_world_servers",
    "login_server_admins",
    "login_api_tokens",
    "character_parcels",
    "character_parcels_containers",
    "petitions",
    "guild_bank",
    "buyer",
    "buyer_buy_lines",
    "buyer_trade_items",
    // what the zone and world also read or save for a character: without these every character
    // save of a scenario failed ("queued save ... failed 5 times and is lost")
    "character_buffs",
    "character_alternate_abilities",
    "character_tribute",
    "character_pet_info",
    "character_stats_record",
    "character_pet_buffs",
    "character_pet_inventory",
    "character_auras",
    "timers",
    "faction_values",
    "adventure_members",
    // Database::GetAdventureStats at zone-in
    "adventure_stats",
    // Horse::GetHorseType, read when a mount spell is cast
    "horses",
    "raid_details",
    "guild_ranks",
    "guild_permissions",
    "server_scheduled_events",
    "tributes",
    "traps",
    "npc_faction",
    "npc_faction_entries",
    "faction_list",
    "faction_list_mod",
    "faction_base_data",
    "faction_association",
    "global_loot",
    "alternate_currency",
    // Client::GetAlternateCurrencyValue (the alt currency merchant scenario)
    "character_alt_currency",
    "aa_ability",
    "ldon_trap_templates",
    "ldon_trap_entries",
    "items_evolving_details",
    "adventure_template_entry_flavor",
    "aa_ranks",
    "aa_rank_effects",
    "aa_rank_prereqs",
    "trader_audit",
    "dynamic_zone_templates",
    // a door click that opens a locked door writes the key ring
    "keyring",
    // Client::ReadBook
    "books",
    // zone state saving (the zone saves it when it goes to sleep)
    "zone_state_spawns",
    // Client::RecordStats at zone-in and on disconnect
    "character_stats_record",
    // the experience modifiers of a character: read at zone-in, written when it leaves
    "character_exp_modifiers",
];

/// Queries of world and the zones that failed because their table does not exist (MySQL's error 1146), as the
/// log shows them: a table the servers read or write that the lists above do not name. Each such write is a
/// save that is lost, so a scenario with one fails (`with_stack_tweaked`).
static MISSING_TABLES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn watch_for_missing_tables() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        eq_log::instance().set_console_handler(Arc::new(|_, m: &str| {
            if m.contains("ERROR 1146 ") {
                MISSING_TABLES
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(m.chars().take(300).collect());
            }
        }));
    });
}

/// Wait for the threads to end, but not for ever: a zone thread that does not come back is left behind (the
/// scenario's result is not held up by it).
pub fn join_within(threads: impl Iterator<Item = std::thread::JoinHandle<()>>, limit: Duration) {
    let until = eq_clock::real::now() + limit;
    for t in threads {
        while !t.is_finished() && eq_clock::real::now() < until {
            eq_clock::real::thread_sleep(Duration::from_millis(5));
        }
        if t.is_finished() {
            let _ = t.join();
        }
    }
}

fn missing_tables() -> Vec<String> {
    MISSING_TABLES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub struct Child_(Child);
impl Drop for Child_ {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

pub fn free_udp() -> u16 {
    // a std socket: tokio refuses a blocking one on Unix, and only the port is wanted
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
/// the first port of `n` consecutive free UDP ports. Each test process looks first at a block of its own (a few ports
/// of a range cut up by process id), so two processes that run at once do not take the same one between this
/// looking and the zone's bind; the ports of a free_udp neighbour come only when that block is not free.
fn free_udp_block(n: u16) -> u16 {
    let own = 20000 + (std::process::id() % 2000) as u16 * 16;
    let mut next = Some(own);
    loop {
        let base = next
            .take()
            .unwrap_or_else(|| free_udp().saturating_add(300));
        if base > 60000 {
            continue;
        }
        let held: Vec<_> = (0..n)
            .map(|i| std::net::UdpSocket::bind(("127.0.0.1", base + i)))
            .collect();
        if held.iter().all(Result::is_ok) {
            return base;
        }
    }
}
fn free_tcp() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// `wait_for` that says false instead of panicking, and at once when rust-login says a port is taken.
async fn wait_for_start(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    needle: &str,
    secs: u64,
) -> bool {
    let end = eq_clock::real::now() + Duration::from_secs(secs);
    while let Ok(Some(l)) = eq_clock::real::timeout_at(end, rx.recv()).await {
        if l.contains(needle) {
            return true;
        }
        if l.contains("Address already in use") {
            return false;
        }
    }
    false
}

pub async fn wait_for(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    needle: &str,
    secs: u64,
) {
    let end = eq_clock::real::now() + Duration::from_secs(secs);
    while let Ok(Some(l)) = eq_clock::real::timeout_at(end, rx.recv()).await {
        if l.contains(needle) {
            return;
        }
    }
    panic!("rust-login never logged {needle:?}");
}

/// The rust-login executable: `cargo build -p rust-login` (a no-op when current) and its reported path.
fn login_binary() -> std::path::PathBuf {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "-p", "rust-login", "--message-format=json"])
        .args(eq_bot::time::cargo_args())
        .output()
        .expect("run cargo");
    assert!(out.status.success(), "cargo build -p rust-login");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|j| j["target"]["name"] == "rust-login")
        .find_map(|j| j["executable"].as_str().map(Into::into))
        .expect("rust-login executable path")
}

/// Two zone processes, each linked to world over TCP (world boots zones in them and they go back to sleep).
async fn zone_processes(
    zcfg: rust_zone::config::Config,
    db_opts: mysql_async::Opts,
    pool: &mysql_async::Pool,
    prefix: &str,
    opts: ZoneOpts,
    stopped: tokio::sync::watch::Receiver<()>,
) -> Vec<std::thread::JoinHandle<()>> {
    // the second idle zone process: world boots the expedition's instance on it
    let mut threads = vec![];
    // a third with `@launcher`: a real one has spares while a process that ended starts again
    let names: &[&str] = &["dynamic_eqbot", "dynamic_eqbot2", "dynamic_eqbot3"];
    for &name in &names[..if opts.launcher { 3 } else { 2 }] {
        let (zcfg, db_opts, pool, prefix) = (
            zcfg.clone(),
            db_opts.clone(),
            pool.clone(),
            prefix.to_string(),
        );
        let start = move || {
            let (zcfg, db_opts, pool, prefix) =
                (zcfg.clone(), db_opts.clone(), pool.clone(), prefix.clone());
            async move {
                let (ztx, zrx) = tokio::sync::mpsc::unbounded_channel();
                let mut s = rust_zone::Server::new(
                    zcfg,
                    rust_zone::db::Db::with_prefix(pool, &prefix).with_opts(db_opts),
                    ztx,
                );
                s.launcher_name = "NONE".into();
                s.launched_name = name.into();
                s.rules.set("Logging:PlayerEventsQSProcess", "false");
                opts.apply(&mut s);
                assert!(s.startup().await, "zone startup");
                (s, zrx)
            }
        };
        let mut zone = Some(start().await);
        // the zone's timers use a per-thread clock (the server runs on one thread): give it its own
        // current-thread runtime instead of the shared multi-thread one
        let mut stopped = stopped.clone();
        let thread = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(async {
                        tokio::select! {
                            _ = async {
                                while let Some((s, zrx)) = zone.take() {
                                    rust_zone::serve(s, zrx, ".".into(), 0).await;
                                    // the launcher starts a process that ended again
                                    if opts.launcher {
                                        zone = Some(start().await);
                                    }
                                }
                            } => {}
                            _ = stopped.changed() => {}
                        }
                    })
            })
            .unwrap();
        threads.push(thread);
    }
    threads
}

/// What the scenario tweaks `@slow_shutdown=ms` and `@launcher` ask of the zones.
#[derive(Clone, Copy, Default)]
struct ZoneOpts {
    slow_shutdown: Option<u64>,
    launcher: bool,
}

impl ZoneOpts {
    fn apply(self, s: &mut rust_zone::Server) {
        let kill = if self.launcher { "true" } else { "false" };
        s.rules.set("Zone:KillProcessOnDynamicShutdown", kill);
        if let Some(ms) = self.slow_shutdown {
            s.hooks = std::sync::Arc::new(SlowShutdown(ms));
        }
    }
}

/// A zone whose shutdown takes a while, so a scenario can act while it saves.
struct SlowShutdown(u64);

impl rust_zone::hooks::ZoneHooks for SlowShutdown {
    fn shutdown<'a>(&'a self, _: &'a mut rust_zone::Server) -> rust_zone::hooks::Fut<'a, ()> {
        Box::pin(eq_bot::time::sleep(Duration::from_millis(self.0)))
    }
}

/// The zones of the single-process server: `rust_server::Supervisor`'s zone threads (one is asleep for world
/// to boot, a zone that shuts down ends its thread), linked to world in memory, with one save queue.
fn hosted_zones(
    zcfg: rust_zone::config::Config,
    db_opts: mysql_async::Opts,
    prefix: String,
    world: tokio::sync::mpsc::UnboundedSender<rust_world::Ev>,
    zone_opts: ZoneOpts,
    mut stopped: tokio::sync::watch::Receiver<()>,
) -> std::thread::JoinHandle<()> {
    let (opts, tables) = (db_opts.clone(), prefix.clone());
    // every zone thread has a pool of its own: its connections belong to its runtime
    let db = move || {
        rust_zone::db::Db::with_prefix(mysql_async::Pool::new(opts.clone()), &tables)
            .with_opts(opts.clone())
    };
    let zone_db = db.clone();
    let main: rust_server::ZoneMain = std::sync::Arc::new(move |start: rust_server::ZoneStart| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                eq_log::instance().enter_thread_scope(eq_log::Platform::Zone);
                let (zone, instance, launcher, launched, _) = rust_zone::parse_args(&start.args);
                let (ztx, zrx) = tokio::sync::mpsc::unbounded_channel();
                let mut s = rust_zone::Server::new(zcfg.clone(), zone_db(), ztx);
                s.launcher_name = launcher;
                s.launched_name = launched;
                s.rules.set("Logging:PlayerEventsQSProcess", "false");
                zone_opts.apply(&mut s);
                s.hosted = Some(start.hosted);
                assert!(s.startup().await, "hosted zone startup");
                rust_zone::serve(s, zrx, zone, instance).await
            })
    });
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let links = rust_server::LocalLinks::new(world);
                let cfg = rust_server::HostConfig {
                    max_zones: 8,
                    ..Default::default()
                };
                let mut zones = rust_server::Supervisor::new(cfg, main, Some(links.zone_link()));
                zones.share_saves(rust_zone::writer::DbWriter::shared(
                    db(),
                    rt.handle().clone(),
                ));
                zones
                    .run(async {
                        let _ = stopped.changed().await;
                    })
                    .await;
                zones.stop_all(Duration::from_secs(8)).await;
            })
        })
        .unwrap()
}

pub async fn boot(
    pool: mysql_async::Pool,
    dir: String,
    prefix: String,
    tweaks: Vec<String>,
) -> Stack {
    let mut c = pool.get_conn().await.unwrap();
    for t in FULL.iter().chain(EMPTY) {
        let z = format!("{prefix}{t}");
        c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .unwrap();
        c.query_drop(format!("CREATE TABLE {z} LIKE {t}"))
            .await
            .unwrap();
    }
    for t in FULL {
        c.query_drop(format!("INSERT INTO {prefix}{t} SELECT * FROM {t}"))
            .await
            .unwrap();
    }
    // a shared task for two (one explore activity over the whole zone): the shared task scenario below
    c.query_drop(format!(
        "INSERT INTO {prefix}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, min_players, max_players, repeatable, enabled) \
         VALUES (9001, 1, 0, 0, 'Shared Wander', 'Walk around together', 'A walk', '', 0, 0, 0, 0, 0, 1, 6, 1, 1)"
    ))
    .await
    .unwrap();
    c.query_drop(format!(
        "INSERT INTO {prefix}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional, min_x, min_y, min_z, max_x, max_y, max_z) \
         VALUES (9001, 0, -1, 0, 5, 'anywhere', 0, 1, '', '', 0, -50000, -50000, -50000, 50000, 50000, 50000)"
    ))
    .await
    .unwrap();
    // the raid kill below is checked on the upstream raid experience rules (the real server may tune them)
    // and the zone processes of the harness are not restarted by a launcher: an emptied zone goes back
    // to sleep instead of ending its process (the zone reads this from the table when it boots, which
    // replaces what `boot` sets on the server; upstream's default and the PEQ dump both say true)
    for (rule, v) in [
        ("Character:FinalRaidExpMultiplier", "1.0"),
        ("Character:RaidExpMultiplier", "0.2"),
        ("Zone:KillProcessOnDynamicShutdown", "false"),
    ] {
        c.query_drop(format!(
            "REPLACE INTO {prefix}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, '{rule}', '{v}')"
        ))
        .await
        .unwrap();
    }
    // the zone boots with combat on (the cast below is a detrimental spell)
    c.query_drop(format!("UPDATE {prefix}zone SET cancombat = 1"))
        .await
        .unwrap();

    // ---- world, loaded from the scratch tables, to pick a start zone that has NPCs
    let zone_ports = free_udp_block(9);
    let wdb = WorldDb::with_scratch_prefix(pool.clone(), &prefix);
    let json = format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Bot Test World","key":"{KEY}",
        "address":"127.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{{"host":"127.0.0.1","port":"1","account":"a","password":"p"}}}},
        "ucs":{{"host":"127.0.0.1","port":"7778"}},
        "zones":{{"ports":{{"low":"{zone_ports}","high":"{}"}}}}}}}}"#,
        zone_ports + 8
    );
    let (mut w, tx, rx) = new_world(&json, wdb).await;
    // the live feed of player events and the bazaar pages, as `server.api.port` gives a real world
    let events = eq_events::Hub::new(rust_world::player_events::FEED_HELD);
    w.events = Some(events.clone());
    let pages = rust_world::bazaar_api::router(rust_world::bazaar_api::Api::new(w.db.clone()));
    let (api, _) = eq_events::serve_router(0, eq_events::router(events.clone()).merge(pages))
        .await
        .unwrap();
    // a start zone with NPC spawns in the real database
    let mut pick = None;
    for combo in w.char_create.combos.iter() {
        let zid = { combo.Zone };
        let short: Option<String> = c
            .query_first(format!(
                "SELECT short_name FROM zone WHERE zoneidnumber = {zid} AND version = 0"
            ))
            .await
            .unwrap();
        let Some(short) = short else { continue };
        let n: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM spawn2 WHERE zone = '{short}' AND version = 0"
            ))
            .await
            .unwrap();
        if n.unwrap_or(0) > 5 {
            pick = Some((*combo, short));
            break;
        }
    }
    let (combo, short) = pick.expect("a start zone with spawns");
    let alloc = *w
        .char_create
        .allocations
        .iter()
        .find(|a| a.Index == combo.AllocationIndex)
        .expect("allocation");
    // the zone's content: this zone's spawn tables
    let groups = format!("SELECT spawngroupID FROM spawn2 WHERE zone = '{short}'");
    let zid = { combo.Zone };
    let npcs = format!("SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups})");
    let lts = format!("SELECT loottable_id FROM npc_types WHERE id IN ({npcs})");
    let lds = format!("SELECT lootdrop_id FROM loottable_entries WHERE loottable_id IN ({lts})");
    let content: Vec<(&str, String)> = vec![
        ("spawn2", format!("zone = '{short}'")),
        ("spawngroup", format!("id IN ({groups})")),
        ("spawnentry", format!("spawngroupID IN ({groups})")),
        (
            "npc_types",
            format!("id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups}))"),
        ),
        ("grid", format!("zoneid = {zid}")),
        ("grid_entries", format!("zoneid = {zid}")),
        // the loot of this zone's NPCs (a kill drops what the real tables give)
        ("loottable", format!("id IN ({lts})")),
        ("loottable_entries", format!("loottable_id IN ({lts})")),
        ("lootdrop", format!("id IN ({lds})")),
        ("lootdrop_entries", format!("lootdrop_id IN ({lds})")),
        (
            "items",
            format!("id IN (SELECT item_id FROM starting_items) OR id IN (SELECT item FROM ground_spawns) OR id IN (SELECT itemid FROM object) OR id IN (SELECT item_id FROM lootdrop_entries WHERE lootdrop_id IN ({lds}))"),
        ),
        (
            "spells_new",
            // the caster spell below, and one real bard song per target type (the bard scenario)
            "id = (SELECT m FROM (SELECT MAX(id) AS m FROM spells_new) t) OR id = 2601 OR id IN (SELECT i FROM              (SELECT MIN(id) AS i FROM spells_new WHERE classes8 BETWEEN 1 AND 70 AND mana = 0               AND skill IN (41, 42, 49, 54, 70) AND targettype NOT IN (0, 5) AND id < 20000               GROUP BY targettype ORDER BY targettype LIMIT 12) t)"
                .to_string(),
        ),
    ];
    for (t, filter) in &content {
        let z = format!("{prefix}{t}");
        c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .unwrap();
        c.query_drop(format!("CREATE TABLE {z} LIKE {t}"))
            .await
            .unwrap();
        c.query_drop(format!("INSERT INTO {z} SELECT * FROM {t} WHERE {filter}"))
            .await
            .unwrap();
    }

    // no NPC of the zone ignores aggro (the cast below makes its target hate the caster)
    c.query_drop(format!(
        "UPDATE {prefix}npc_types SET special_abilities = '', hp = 3, level = 18, \n         merchant_id = 0, class = IF(class IN (40, 41, 61, 62), 1, class)"
    ))
    .await
    .unwrap();
    // scenario content: `{p}` is the table prefix, `{short}` the start zone, `{gm}` the class's guildmaster class
    let mut adventures = false;
    let mut hosted = false;
    let mut zone_opts = ZoneOpts::default();
    for t in &tweaks {
        // `@hosted`: the zones of the single-process server (`rust-server`) instead of two zone processes
        if t == "@hosted" {
            hosted = true;
            continue;
        }
        // `@slow_shutdown=ms`: every zone shutdown takes this much longer
        if let Some(ms) = t.strip_prefix("@slow_shutdown=") {
            zone_opts.slow_shutdown = Some(ms.parse().unwrap());
            continue;
        }
        // `@launcher`: `Zone:KillProcessOnDynamicShutdown` as upstream defaults it, a zone process that ends is
        // started again
        if t == "@launcher" {
            zone_opts.launcher = true;
            c.query_drop(format!(
                "UPDATE {prefix}rule_values SET rule_value = 'true' WHERE rule_name = 'Zone:KillProcessOnDynamicShutdown'"
            ))
            .await
            .unwrap();
            continue;
        }
        // `@world_adventures`: world loads the adventure templates from the scratch tables
        if t == "@world_adventures" {
            adventures = true;
            continue;
        }
        // `@world_stale_ms=N`: the period of world's client list stale check (10 s upstream)
        if let Some(ms) = t.strip_prefix("@world_stale_ms=") {
            w.stale_timer = rust_world::timer::Timer::new(ms.parse().unwrap());
            continue;
        }
        let sql = t
            .replace("{p}", &prefix)
            .replace("{short}", &short)
            .replace("{gm}", &(combo.Class + 19).to_string())
            .replace("{zid}", &zid.to_string());
        c.query_drop(&sql)
            .await
            .unwrap_or_else(|e| panic!("scenario SQL {sql:?}: {e}"));
    }
    // the last spell row of the scratch table becomes a wizard nuke: 1 damage, 0.5 s, range 300
    let sid: u32 = c
        .query_first(format!("SELECT MAX(id) FROM {prefix}spells_new"))
        .await
        .unwrap()
        .expect("a spell row");
    c.query_drop(format!(
        "UPDATE {prefix}spells_new SET classes12 = 1, effectid1 = 0, effect_base_value1 = -1, formula1 = 100, \
         effect_limit_value1 = 0, effectid2 = 254, effectid3 = 254, effectid4 = 254, effectid5 = 254, \
         effectid6 = 254, effectid7 = 254, effectid8 = 254, effectid9 = 254, effectid10 = 254, \
         effectid11 = 254, effectid12 = 254, \
         targettype = 5, mana = 5, cast_time = 500, recovery_time = 0, recast_time = 0, goodEffect = 0, \
         buffduration = 0, buffdurationformula = 0, resisttype = 0, uninterruptable = 1, `range` = 300, \
         skill = 24, basediff = 0, components1 = -1, components2 = -1, components3 = -1, components4 = -1 \
         WHERE id = {sid}"
    ))
    .await
    .unwrap();
    // ---- rust-login (the real binary) on loopback ports, scratch login tables
    let tmp = std::env::temp_dir().join(format!("eq-bot-login-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let ec: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/eqemu_config.json")).unwrap())
            .unwrap();
    let d = &ec["server"]["database"];
    std::fs::write(
        tmp.join("login_opcodes.conf"),
        "OP_SessionReady=0x0001\nOP_Login=0x0002\nOP_ServerListRequest=0x0004\nOP_PlayEverquestRequest=0x000d\nOP_PlayEverquestResponse=0x0021\nOP_ChatMessage=0x0016\nOP_LoginAccepted=0x0017\nOP_ServerListResponse=0x0018\n",
    )
    .unwrap();
    let sodconf = include_str!("../../../loginserver/tests/sod_opcodes.conf");
    std::fs::write(tmp.join("login_opcodes_sod.conf"), sodconf).unwrap();
    std::fs::write(tmp.join("login_opcodes_larion.conf"), sodconf).unwrap();
    // free_udp finds a port by binding it and letting it go, so a parallel test may take it before rust-login binds it:
    // rust-login then logs "Address already in use" (or never says it started), and is started again on new ports
    let (ltx, mut lrx) = tokio::sync::mpsc::unbounded_channel();
    let mut login_child = None;
    let mut sod = 0;
    let mut ls_port = 0;
    for attempt in 1..=3 {
        sod = free_udp();
        // (the world config names a login port only for show: world::ls_client is given the real one)
        ls_port = free_tcp();
        let login_cfg = serde_json::json!({
            "database": {"host": d["host"], "port": d["port"].as_str().and_then(|p| p.parse::<u16>().ok()).unwrap_or(3306),
                         "db": d["db"], "user": d["username"], "password": d["password"]},
            "account": {"auto_create_accounts": true},
            "worldservers": {"unregistered_allowed": true, "show_player_count": true},
            "web_api": {"enabled": false},
            "security": {"mode": 14},
            "general": {"listen_port": ls_port, "bind_address": "127.0.0.1"},
            "client_configuration": {"titanium_port": free_udp(), "sod_port": sod, "larion_port": free_udp(),
                                     "display_expansions": true, "max_expansions_mask": 524287}
        });
        std::fs::write(tmp.join("login.json"), login_cfg.to_string()).unwrap();
        let mut child = Command::new(login_binary())
            .arg(&tmp)
            .env("RUST_LOGIN_TABLE_PREFIX", &prefix)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let guard = Child_(child);
        let (atx, mut arx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let ltx = ltx.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                eprintln!("login: {l}");
                let _ = ltx.send(l.clone());
                let _ = atx.send(l);
            }
        });
        if wait_for_start(&mut arx, "[main] server started", 20).await {
            login_child = Some(guard);
            break;
        }
        assert!(
            attempt < 3,
            "rust-login never logged \"[main] server started\" in 3 tries"
        );
        eprintln!("login: start {attempt} failed (port taken?), starting again on new ports");
        drop(guard);
    }
    let _login = login_child.expect("rust-login started");
    let _ = std::fs::remove_dir_all(&tmp);

    // ---- world
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let world_udp: SocketAddr = udp.local_addr().unwrap();
    w.attach_client_socket(udp.clone());
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_tcp = l.local_addr().unwrap().port();
    let links = world_links(l, ls_port, &tx);
    if adventures {
        w.adventure_load().await;
    }
    let (world_task, world_gone) = world_spawn(w, rx);
    wait_for(&mut lrx, "world registered", 20).await;

    // ---- zone (a free dynamic process that connects to world)
    // the quest script of the expedition scenario and of the unhandled packet scenario: a player script that
    // answers what the bots say and send
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    std::fs::create_dir_all(qdir.join("quests").join(&short)).unwrap();
    // the NPC of the hand-in scenario says what it was given
    std::fs::write(
        qdir.join("quests").join(&short).join("Handin_Cov.lua"),
        "function event_trade(e)\n  e.other:Message(15, \"handin \" .. e.trade.item1:GetID())\nend\n",
    )
    .unwrap();
    std::fs::write(
        qdir.join("quests").join(&short).join("player.lua"),
        format!(
            r#"function event_say(e)
  if e.message == "create" then
    local exp = eq.create_expedition("{short}", 0, 3600, "Test Expedition", 2, 6)
    if exp then
      exp:AddLockout("Boss", 600)
    end
  elseif e.message == "sharedtask" then
    e.self:AssignTask(9001)
  elseif e.message == "enter" then
    e.self:MovePCDynamicZone("{short}")
  elseif e.message == "ac" then
    -- what the zone's formulas say of this client's armor class (the shield scenario)
    e.self:Message(15, "AC " .. e.self:GetDisplayAC() .. " raw " .. e.self:GetAC() .. " agi " .. e.self:GetAGI() .. " str " .. e.self:GetSTR() .. " class " .. e.self:GetClass() .. " race " .. e.self:GetRace())
  elseif e.message == "stats" then
    -- the maxima the zone computes (the worn effect scenario)
    e.self:Message(15, "STATS hp " .. e.self:GetMaxHP() .. " mana " .. e.self:GetMaxMana())
  elseif e.message == "makeguild" then
    -- the Lua guild scenario: a guild made by the quest, then joined by another character
    eq.create_guild("Lua Guild", e.self:GetCleanName())
  elseif e.message:find("^joinguild ") then
    eq.set_guild(tonumber(e.message:sub(11)), 0)
  elseif e.message == "expire" then
    local exp = eq.get_expedition_by_char_id(e.self:CharacterID())
    if exp then
      eq.update_instance_timer(exp:GetInstanceID(), 4)
    end
  end
end
-- the scenario of a packet the zone has no handler for: the script reads it and answers with a text
-- message it builds byte by byte (the layout of OP_SpecialMesg: three bytes, the type, a target, the
-- sender's name, a location, the text)
function event_unhandled_opcode(e)
  local p = e.packet
  if p:GetOpcode() ~= Opcode.Marquee or p:ReadInt32(0) ~= 0xC0FFEE then
    return
  end
  local text = "the script read " .. p:ReadString(4) .. " in " .. p:GetSize() .. " bytes, connecting "
    .. tostring(e.connecting)
  local q = Packet(Opcode.SpecialMesg, 3 + 4 + 4 + 1 + 12 + #text + 1)
  q:WriteInt8(0)
  q:WriteInt8(0)
  q:WriteInt8(0)
  q:WriteInt32(15)
  q:WriteInt32(0)
  q:WriteString("")
  q:WriteInt32(0)
  q:WriteInt32(0)
  q:WriteInt32(0)
  q:WriteString(text)
  e.self:QueuePacket(q)
end
"#
        ),
    )
    .unwrap();
    // a Lua mod next to the quests (the mods scenario): it takes a bug report over and tells the reporter
    std::fs::create_dir_all(qdir.join("mods")).unwrap();
    std::fs::write(qdir.join("mods").join("load_order.txt"), "botmod.lua\n").unwrap();
    std::fs::write(
        qdir.join("mods").join("botmod.lua"),
        "function RegisterBug(e)\n  e.self:Message(15, \"mod took the bug: \" .. e.bug_report)\n  return { ignore_default = true }\nend\n",
    )
    .unwrap();
    let zcfg = rust_zone::config::Config {
        dir: qdir.clone(),
        quest_dir: "quests/".into(),
        shared_key: KEY.into(),
        world_ip: "127.0.0.1".into(),
        world_tcp_port: world_tcp,
        qs_host: "127.0.0.1".into(),
        qs_port: 0,
        bind_address: "127.0.0.1".into(),
        ..Default::default()
    };
    let db_opts = eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        .expect("database options");
    // the zone threads end with the scenario (`Stack::_stop` dropped): a zone left running would go on
    // with a closed pool, failing every save of the characters it still holds, under the next scenarios
    let (stop, stopped) = tokio::sync::watch::channel(());
    let zones = if hosted {
        vec![hosted_zones(
            zcfg,
            db_opts.into(),
            prefix.clone(),
            tx.clone(),
            zone_opts,
            stopped,
        )]
    } else {
        zone_processes(zcfg, db_opts.into(), &pool, &prefix, zone_opts, stopped).await
    };
    eq_bot::time::sleep(Duration::from_millis(500)).await;

    Stack {
        pool,
        dir,
        prefix,
        short,
        zid,
        combo,
        alloc,
        world_udp,
        sod,
        events,
        api,
        world_tx: tx.clone(),
        _login,
        stop,
        world: world_task,
        world_gone,
        again: WorldAgain {
            json,
            udp,
            world_tcp,
            ls_port,
            adventures,
        },
        links,
        zones,
    }
}

/// A world as `boot` and `Stack::restart_world` make it: from the config, with what it reads before it listens.
async fn new_world(
    json: &str,
    db: WorldDb,
) -> (World, UnboundedSender<WorldEv>, UnboundedReceiver<WorldEv>) {
    let cfg = WorldConfig::parse(json).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(cfg, Rules::default(), db, tx.clone());
    w.zone_rows = w.db.zones().await;
    w.load_char_create().await;
    w.guilds_load().await;
    w.shared_tasks_load().await;
    (w, tx, rx)
}

/// World's zone server listener and its loginserver link.
fn world_links(l: TcpListener, ls_port: u16, tx: &UnboundedSender<WorldEv>) -> [JoinHandle<()>; 2] {
    [
        tokio::spawn(world::servertalk_server(
            l,
            KEY.as_bytes().to_vec(),
            tx.clone(),
        )),
        tokio::spawn(world::ls_client(0, "127.0.0.1".into(), ls_port, tx.clone())),
    ]
}

/// (the receiver closes when world is gone: its task ended or was aborted and dropped)
fn world_spawn(
    w: World,
    rx: UnboundedReceiver<WorldEv>,
) -> (JoinHandle<()>, tokio::sync::watch::Receiver<()>) {
    let (gone, world_gone) = tokio::sync::watch::channel(());
    let task = tokio::spawn(async move {
        let _gone = gone;
        world::run(w, rx).await;
    });
    (task, world_gone)
}

/// What `Stack::restart_world` needs to make the same world again.
struct WorldAgain {
    json: String,
    udp: Arc<UdpSocket>,
    world_tcp: u16,
    ls_port: u16,
    adventures: bool,
}

/// What a scenario needs from the booted stack.
pub struct Stack {
    pub pool: mysql_async::Pool,
    pub dir: String,
    pub prefix: String,
    pub short: String,
    pub zid: u32,
    pub combo: rust_world::structs::emu::RaceClassCombos,
    pub alloc: rust_world::structs::emu::RaceClassAllocation,
    pub world_udp: SocketAddr,
    pub sod: u16,
    /// what world published to the event feed
    pub events: std::sync::Arc<eq_events::Hub>,
    /// where world's API (the event feed and the bazaar pages) listens
    pub api: SocketAddr,
    /// the event channel of the in-process world (the console hook below speaks through it)
    pub world_tx: tokio::sync::mpsc::UnboundedSender<rust_world::Ev>,
    _login: Child_,
    /// sent when the stack is dropped: the zone threads end
    stop: tokio::sync::watch::Sender<()>,
    world: tokio::task::JoinHandle<()>,
    world_gone: tokio::sync::watch::Receiver<()>,
    zones: Vec<std::thread::JoinHandle<()>>,
    again: WorldAgain,
    links: [JoinHandle<()>; 2],
}

/// The servers end with the scenario, before its tables are dropped: a zone or world that is still running
/// then would fail every query it makes (a save of a character it holds, world's dynamic zone poll).
impl Drop for Stack {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        self.world.abort();
        join_within(self.zones.drain(..), Duration::from_secs(10));
    }
}

impl Stack {
    /// The world process ends and a new one starts on the same ports and tables. The zones and the
    /// loginserver stay up and connect to it again; what world held in memory only is gone.
    pub async fn restart_world(&mut self) {
        for t in self.links.iter().chain([&self.world]) {
            t.abort();
        }
        while self.world_gone.changed().await.is_ok() {}
        let a = &self.again;
        let db = WorldDb::with_scratch_prefix(self.pool.clone(), &self.prefix);
        let (mut w, tx, rx) = new_world(&a.json, db).await;
        w.attach_client_socket(a.udp.clone());
        let l = TcpListener::bind(("127.0.0.1", a.world_tcp)).await.unwrap();
        self.links = world_links(l, a.ls_port, &tx);
        if a.adventures {
            w.adventure_load().await;
        }
        (self.world, self.world_gone) = world_spawn(w, rx);
        self.world_tx = tx;
    }

    /// Test hook: one line typed on the world's telnet console as a localhost connection (an admin without a
    /// login, as upstream), the way an operator would, without a socket. The console's answer comes back.
    pub async fn world_console(&self, line: &str) -> String {
        use rust_world::console::ConsoleEv;
        let (otx, mut orx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let id = 9_000_000 + u64::from(std::process::id() % 1000);
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        self.world_tx
            .send(rust_world::Ev::Console(ConsoleEv::Open(id, addr, otx)))
            .unwrap();
        self.world_tx
            .send(rust_world::Ev::Console(ConsoleEv::Lines(
                id,
                format!("{line}\r\n").into_bytes(),
            )))
            .unwrap();
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        let mut out = Vec::new();
        while let Ok(b) = orx.try_recv() {
            out.extend(b);
        }
        let _ = self
            .world_tx
            .send(rust_world::Ev::Console(ConsoleEv::Closed(id)));
        String::from_utf8_lossy(&out).into_owned()
    }

    /// The folder of this stack's quest scripts for the start zone (a scenario may rewrite them and reload).
    pub fn quest_script_dir(&self) -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("eq-bot-quests-{}", std::process::id()))
            .join("quests")
            .join(&self.short)
    }

    pub fn config(&self) -> Config {
        let mut cfg = Config::new(self.world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], self.sod)));
        cfg.timeout = Duration::from_secs(20);
        cfg
    }

    /// One GET on world's API: the JSON it answers with.
    pub async fn api_get(&self, path: &str) -> serde_json::Value {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(self.api).await.unwrap();
        s.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut buf = vec![];
        s.read_to_end(&mut buf).await.unwrap();
        let text = String::from_utf8_lossy(&buf).into_owned();
        assert!(text.starts_with("HTTP/1.1 200"), "{path}: {text}");
        serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1)
            .unwrap_or_else(|e| panic!("{path}: {e}: {text}"))
    }

    /// The sale the bazaar pages show for `filter` (a query string) once world has written its log
    /// (world batches the player events; the log keeps the rows of earlier runs, so only sales from
    /// `since` on count).
    pub async fn logged_sale(&self, filter: &str, since: i64) -> serde_json::Value {
        let mut last = serde_json::Value::Null;
        for _ in 0..40 {
            last = self
                .api_get(&format!("/bazaar/sales?days=1&{filter}"))
                .await;
            let new = last["sales"]
                .as_array()
                .and_then(|s| s.iter().find(|s| s["time"].as_i64() >= Some(since)));
            if let Some(sale) = new {
                return sale.clone();
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("no sale for {filter} since {since}: {last}");
    }

    /// A fresh account's new character, in the booted start zone.
    pub async fn new_character(&self, user: &str, name: &str) -> Bot {
        self.new_character_with(self.config(), user, name).await
    }

    /// `new_character` for a bot with a config of its own (`config()` changed).
    pub async fn new_character_with(&self, cfg: eq_bot::Config, user: &str, name: &str) -> Bot {
        let mut bot = Bot::connect(cfg).await.expect("connect to loginserver");
        bot.login(user, &format!("{user}pw")).await.expect("login");
        let b = self.alloc.BaseStats;
        bot.create_character(&CharSpec {
            name: name.into(),
            race: { self.combo.Race },
            class: { self.combo.Class },
            deity: { self.combo.Deity },
            start_zone: self.zid,
            gender: 0,
            stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
        })
        .await
        .expect("create character");
        bot
    }

    /// A new character on a GM account (status 250, the character a GM): the account is made by a first
    /// login, given the status, and logged in again (world reads the status when the account logs in).
    pub async fn new_gm(&self, user: &str, name: &str) -> Bot {
        let first = self.new_character(user, name).await;
        let mut c = self.conn().await;
        let p = &self.prefix;
        c.query_drop(format!(
            "UPDATE {p}account SET status = 250 WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "UPDATE {p}character_data SET gm = 1 WHERE name = '{name}'"
        ))
        .await
        .unwrap();
        drop(first);
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        let mut bot = Bot::connect(self.config())
            .await
            .expect("connect to loginserver");
        bot.login(user, &format!("{user}pw"))
            .await
            .expect("login again");
        bot
    }

    /// Enter the world with a character made by `new_character` and wait for NPC spawns.
    pub async fn enter(&self, bot: &mut Bot, name: &str) {
        bot.enter_world(name).await.expect("enter world");
        // not `me.id != 0` alone: the zone's own word on where we stand comes after OP_ClientReady, and a
        // bot that has walked before it arrives is put back to where it zoned in
        bot.wait_until(|m| m.zoned_in(), Duration::from_secs(15))
            .await
            .expect("zone-in");
    }

    pub async fn conn(&self) -> mysql_async::Conn {
        self.pool.get_conn().await.unwrap()
    }
}

/// Boot the stack and run `f` on it (a big stack thread, scratch tables dropped at the end), or skip
/// without EQEMU_SERVER_DIR or a reachable database.
pub fn run<F, Fut>(f: F)
where
    F: FnOnce(Stack) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    run_with(vec![], f)
}

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `run` with scenario SQL executed on the scratch tables before the zone boots (see `boot`).
pub fn run_with<F, Fut>(tweaks: Vec<String>, f: F)
where
    F: FnOnce(Stack) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    run_with_quests(tweaks, &[], f)
}

/// `run_with`, with quest files (`quests/<path>`: `global/global_npc.lua`, `global/encounters/x.lua`) in place before
/// the zone boots and taken away when the scenario is over. They are written once this scenario holds the stack
/// (another scenario's end would take away a file written before).
#[allow(dead_code)]
pub fn run_with_quests<F, Fut>(tweaks: Vec<String>, files: &[(&str, String)], f: F)
where
    F: FnOnce(Stack) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let test = std::thread::current().name().unwrap_or_default().to_owned();
    if eq_clock::speed() > 1
        && let Some(why) = eq_bot::time::real_time_only(&test)
    {
        eprintln!("{test}: not run at {}x: {why}", eq_clock::speed());
        return;
    }
    // one stack at a time: the scenarios share the machine's ports, memory and the database
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let quests = std::env::temp_dir()
        .join(format!("eq-bot-quests-{}", std::process::id()))
        .join("quests");
    let paths: Vec<std::path::PathBuf> = files
        .iter()
        .map(|(rel, text)| {
            let path = quests.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        })
        .collect();
    struct Remove(Vec<std::path::PathBuf>);
    impl Drop for Remove {
        fn drop(&mut self) {
            for p in &self.0 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let _remove = Remove(paths);
    rust_world::run_big_stack(async move {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eq_bot::skip("EQEMU_SERVER_DIR not set (the eq-bot coverage scenarios)");
            return;
        };
        let Ok(opts) =
            eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        else {
            eq_bot::skip("no eqemu_config.json");
            return;
        };
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the eq-bot scenario");
        };
        let prefix = format!("zz_rustzone_eqbot{}_", std::process::id());
        let p2 = pool.clone();
        let res = tokio::spawn(async move {
            watch_for_missing_tables();
            let st = boot(p2, dir, prefix_of(), tweaks).await;
            let mut world_gone = st.world_gone.clone();
            let before = missing_tables().len();
            f(st).await;
            // the zones are gone with the stack (`Stack::drop`); world is when its task has been dropped
            let _ = eq_clock::real::timeout(Duration::from_secs(10), async {
                while world_gone.changed().await.is_ok() {}
            })
            .await;
            let missing = missing_tables().split_off(before);
            assert!(
                missing.is_empty(),
                "{} queries on a table the scenario does not copy (the lists at the top of common/mod.rs):\n{}",
                missing.len(),
                missing
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        })
        .await;
        let tables: Vec<String> = c
            .query(format!("SHOW TABLES LIKE '{prefix}%'"))
            .await
            .unwrap_or_default();
        for t in tables {
            assert!(t.starts_with("zz_"));
            let _ = c.query_drop(format!("DROP TABLE IF EXISTS {t}")).await;
        }
        drop(c);
        pool.disconnect().await.ok();
        // first: a scenario that failed on a slow machine says so
        eq_bot::time::assert_kept_up();
        if let Err(e) = res {
            std::panic::resume_unwind(e.into_panic());
        }
    });
}

fn prefix_of() -> String {
    format!("zz_rustzone_eqbot{}_", std::process::id())
}

/// The scenarios sell, list and mail the food they hand out (a Tundrabear Sandwich, 1425, and a Flask of
/// Sweetwater, 3646). A vanilla PEQ marks the sandwich NO DROP, which the server refuses in all of those as
/// upstream does, so the scratch copies are made tradeable (`nodrop` 1 is droppable) and given a price.
pub const TRADEABLE: &str = "nodrop = IF(id IN (1425, 3646), 1, nodrop), price = IF(id IN (1425, 3646) AND price = 0, 5, price)";

/// Put `item` (copied from the real items table into the scratch one) in a character's inventory slot.
pub async fn give(st: &Stack, character: &str, slot: u32, item: u32, charges: u32) {
    let mut c = st.conn().await;
    let p = &st.prefix;
    c.query_drop(format!(
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = {item}"
    ))
    .await
    .unwrap();
    c.query_drop(format!("UPDATE {p}items SET {TRADEABLE} WHERE id = {item}"))
        .await
        .unwrap();
    c.query_drop(format!(
        "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
         SELECT id, {slot}, {item}, {charges} FROM {p}character_data WHERE name = '{character}'"
    ))
    .await
    .unwrap();
}

/// The RoF2 InventorySlot_Struct of a main inventory slot.
pub fn main_slot(slot: i16) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [0i16, 0, slot, -1, -1, 0] {
        b.extend(v.to_le_bytes());
    }
    b
}
