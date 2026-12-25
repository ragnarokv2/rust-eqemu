//! The all-zones boot sweep (retirement readiness check): boots rust-zone for every zone of the
//! zone table, one after another, against scratch copies of the tables a boot reads or writes, and
//! compares what it loaded with SQL counts from the real tables.
//!
//! Run (release, `EQEMU_SERVER_DIR` = the server directory with its config, maps and quests):
//!
//! ```text
//! cargo test --release -p rust-zone --lib sweep_all_zones -- --ignored --nocapture
//! ```
//!
//! `SWEEP_OUT` is the report path (default `zone_sweep_<date>.md` in the temp folder),
//! `SWEEP_ONLY` a comma separated list of zone short names, `SWEEP_LIMIT` a zone count.
//! The real tables are only read; everything a boot writes goes to `zz_rustsweep_*` copies.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use mysql_async::prelude::Queryable;

use crate::config::Config;
use crate::db::Db;
use crate::itest::{BOOT_TABLES, Scratch, db_pool, server, with_scratch_at};

/// Tables the boot of a zone reads or writes, copied whole.
const SWEEP_TABLES: &[&str] = &[
    "rule_sets",
    "rule_values",
    "variables",
    "zone",
    "zone_points",
    "content_flags",
    "instance_list",
    "spawn2",
    "spawngroup",
    "spawnentry",
    "npc_types",
    "npc_types_tint",
    "spawn2_disabled",
    "spawn_conditions",
    "spawn_condition_values",
    "spawn_events",
    "respawn_times",
    "grid",
    "grid_entries",
    "doors",
    "object",
    "ground_spawns",
    "merchantlist",
    "merchantlist_temp",
    "player_corpses",
    "tasks",
    "activities",
    "tasksets",
    "aa_ability",
    "aa_ranks",
    "aa_rank_effects",
    "aa_rank_prereqs",
    "dynamic_zones",
    "dynamic_zone_members",
    "dynamic_zone_lockouts",
    "character_corpses",
    "items",
    "spells_new",
    "faction_list",
    "npc_faction",
    "npc_faction_entries",
    "faction_base_data",
    "faction_association",
    "character_data",
    "loottable",
    "loottable_entries",
    "lootdrop",
    "lootdrop_entries",
    "npc_scale_global_base",
    "npc_emotes",
    "npc_spells",
    "npc_spells_entries",
    "npc_spells_effects",
    "npc_spells_effects_entries",
    "merc_templates",
    "blocked_spells",
    "traps",
    "zone_flags",
    "forage",
    "fishing",
    "start_zones",
    "veteran_reward_templates",
    "level_exp_mods",
    "skill_caps",
    "base_data",
    "damageshieldtypes",
];

#[derive(Default, Debug, Clone)]
struct ZoneResult {
    zone_id: u32,
    short: String,
    long: String,
    /// "ok", "boot failed", "panic", "timeout"
    status: String,
    detail: String,
    boot_ms: u128,
    npcs: usize,
    spawn2: usize,
    doors: usize,
    objects: usize,
    /// SQL counts of the same tables (the rows the C++ would load)
    sql_spawn2: i64,
    sql_doors: i64,
    sql_objects: i64,
    sql_ground: i64,
    /// spawn2 rows whose spawngroup has at least one spawnentry
    sql_spawnable: i64,
    map_name: String,
    map: bool,
    water: bool,
    nav_file: bool,
    lua_errors: Vec<String>,
    log_errors: Vec<String>,
    npc_types: usize,
    /// the content filter the booted zone applied to its queries
    criteria: String,
}

impl ZoneResult {
    /// Higher is worse; 0 means nothing to report.
    fn score(&self) -> u32 {
        let mut s = 0;
        match self.status.as_str() {
            "panic" => s += 1000,
            "timeout" => s += 900,
            "boot failed" => s += 800,
            _ => {}
        }
        s += (self.lua_errors.len().min(50) as u32) * 5;
        s += (self.log_errors.len().min(50) as u32) * 3;
        if self.count_mismatch() {
            s += 100;
        }
        if self.status == "ok" && !self.map {
            s += 20;
        }
        s
    }

    fn count_mismatch(&self) -> bool {
        self.status == "ok"
            && (self.spawn2 as i64 != self.sql_spawn2
                || self.doors as i64 != self.sql_doors
                || self.objects as i64 != self.sql_objects + self.sql_ground)
    }
}

fn civil_date(unix: i64) -> String {
    // days since 1970-01-01 to y-m-d (Howard Hinnant's algorithm)
    let z = unix.div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}")
}

async fn count(pool: &mysql_async::Pool, sql: String) -> i64 {
    let Ok(mut c) = pool.get_conn().await else {
        return -1;
    };
    c.query_first::<i64, _>(sql)
        .await
        .ok()
        .flatten()
        .unwrap_or(-1)
}

/// SWEEP_EXERCISE=1: a client says hail to every NPC, hands it a coin and attacks it, and the NPC
/// gets a signal, so the scripts that run for those events run for real against the zone's
/// snapshots. A Lua error in them shows in the zone log (and so in the report).
fn exercise(s: &mut crate::Server) {
    use crate::client::{Client, ClientState, ConnState};
    use crate::quest::Event;
    use eq_quest_lua::{EntRef, TradeData};
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Tester".to_vec();
    c.race = 1;
    c.pp.race = 1;
    c.class_ = 1;
    c.level = 50;
    c.character_id = 1_999_001;
    let cid = s.entity.add_client(c);
    let who = Some(EntRef::client(u32::from(cid)));
    let ids: Vec<u16> = s.entity.npcs.keys().copied().collect();
    for id in ids {
        for (ev, data) in [
            (Event::Say, "hail"),
            (Event::Say, "Hail, Tester"),
            (Event::Attack, ""),
            (Event::Combat, "1"),
            (Event::Aggro, ""),
            (Event::Signal, "1"),
            (Event::Combat, "0"),
        ] {
            s.quest_event_npc(ev, id, who, data, 0, &[]);
        }
        let trade = TradeData {
            items: vec![None; 4],
            platinum: 1,
            ..Default::default()
        };
        s.quest_event_trade(id, cid, trade);
    }
}

/// Boots one zone on a fresh server over the scratch database.
async fn boot_one(
    db: Db,
    cfg: Config,
    zone_id: u32,
    sink: Arc<Mutex<Vec<String>>>,
) -> (ZoneResult, Option<String>) {
    let mut r = ZoneResult {
        zone_id,
        ..Default::default()
    };
    let handle = tokio::spawn(async move {
        let (mut s, _rx) = server(0, db, vec![]);
        s.cfg.dir = cfg.dir.clone();
        s.cfg.map_dir = cfg.map_dir.clone();
        s.cfg.quest_dir = cfg.quest_dir.clone();
        s.cfg.lua_module_dir = cfg.lua_module_dir.clone();
        let mut r = ZoneResult {
            zone_id,
            ..Default::default()
        };
        if !s.startup().await {
            r.status = "boot failed".into();
            r.detail = "startup failed".into();
            return (s, r);
        }
        if let Some(z) = s
            .store
            .zones
            .iter()
            .find(|z| z.zoneidnumber as u32 == zone_id)
        {
            r.short = z.short_name.clone();
            r.long = z.long_name.clone();
        }
        sink.lock().unwrap().clear();
        let t0 = eq_clock::real::now();
        let ok = s.zone_bootup(zone_id, 0, false).await;
        r.boot_ms = t0.elapsed().as_millis();
        r.status = if ok { "ok" } else { "boot failed" }.into();
        if let Some(z) = s.zone.as_ref() {
            r.spawn2 = z.spawns.spawn2_list.len();
            r.map_name = z.map_name.clone().unwrap_or_default();
            r.map = z.spawns.map.is_some();
            r.water = z.spawns.water.is_some();
        }
        r.criteria = s.content.filter_criteria();
        r.npcs = s.entity.npcs.len();
        r.doors = s.entity.doors.len();
        r.objects = s.entity.objects.len();
        let mut types: Vec<u32> = s.entity.npcs.values().map(|n| n.npc_type.npc_id).collect();
        types.sort_unstable();
        types.dedup();
        r.npc_types = types.len();
        if ok && let Some(q) = s.quests.as_ref() {
            r.lua_errors = q.check_scripts(types);
        }
        r.log_errors = sink
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.contains("Error") || l.contains("ERROR"))
            .cloned()
            .collect();
        if ok && std::env::var("SWEEP_EXERCISE").is_ok() {
            exercise(&mut s);
            // the errors of the events come back with the load errors
            if let Some(q) = s.quests.as_ref() {
                r.lua_errors = q.check_scripts(vec![]);
            }
            r.log_errors = sink
                .lock()
                .unwrap()
                .iter()
                .filter(|l| l.contains("Error") || l.contains("ERROR"))
                .cloned()
                .collect();
        }
        s.zone_destroy();
        (s, r)
    });
    match eq_clock::real::timeout(Duration::from_secs(180), handle).await {
        Ok(Ok((_s, res))) => (res, None),
        Ok(Err(e)) => {
            r.status = "panic".into();
            let msg = if e.is_panic() {
                let p = e.into_panic();
                p.downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic".into())
            } else {
                "task cancelled".into()
            };
            r.detail = msg.clone();
            (r, Some(msg))
        }
        Err(_) => {
            r.status = "timeout".into();
            r.detail = "boot took over 180 s".into();
            (r, None)
        }
    }
}

fn first_lines(v: &[String], n: usize) -> String {
    v.iter()
        .take(n)
        .map(|l| {
            let one: String = l.lines().next().unwrap_or("").chars().take(200).collect();
            format!("`{}`", one.replace('`', "'"))
        })
        .collect::<Vec<_>>()
        .join("<br>")
}

fn report(results: &[ZoneResult], secs: u64, date: &str) -> String {
    let mut ranked: Vec<&ZoneResult> = results.iter().filter(|r| r.score() > 0).collect();
    ranked.sort_by(|a, b| b.score().cmp(&a.score()).then(a.short.cmp(&b.short)));
    let ok = results.iter().filter(|r| r.status == "ok").count();
    let mut o = String::new();
    o += &format!("# Zone boot sweep {date}\n\n");
    o += &format!(
        "{} zones booted one after another (instance 0), {ok} ok, {} boot failed, {} panics, {} timeouts, {secs} s total. \
         The real tables were only read; a boot wrote to scratch copies.\n\n",
        results.len(),
        results.iter().filter(|r| r.status == "boot failed").count(),
        results.iter().filter(|r| r.status == "panic").count(),
        results.iter().filter(|r| r.status == "timeout").count(),
    );
    o += &format!(
        "Totals over the zones that booted: {} spawn2, {} NPCs, {} doors, {} objects; {} with Lua load errors, {} with count mismatches, {} without a map file.\n\n",
        results.iter().map(|r| r.spawn2).sum::<usize>(),
        results.iter().map(|r| r.npcs).sum::<usize>(),
        results.iter().map(|r| r.doors).sum::<usize>(),
        results.iter().map(|r| r.objects).sum::<usize>(),
        results.iter().filter(|r| !r.lua_errors.is_empty()).count(),
        results.iter().filter(|r| r.count_mismatch()).count(),
        results
            .iter()
            .filter(|r| r.status == "ok" && !r.map)
            .count(),
    );
    o += "Counts compare what the Rust zone loaded with SQL over the same tables and the same content filter as the C++ queries (spawn2, doors, object + ground_spawns). NPCs at boot are only those a spawn2 produced at populate time; `spawnable` is the number of spawn2 rows whose spawngroup has an entry.\n\n";
    o += "## Failing zones, worst first\n\n";
    if ranked.is_empty() {
        o += "None.\n\n";
    } else {
        o += "| # | zone | id | status | boot ms | Lua errors | log errors | mismatch | map | first lines |\n|---|---|---|---|---|---|---|---|---|---|\n";
        for (i, r) in ranked.iter().enumerate() {
            let mut first = if r.detail.is_empty() {
                String::new()
            } else {
                format!(
                    "`{}`<br>",
                    r.detail
                        .replace('`', "'")
                        .chars()
                        .take(200)
                        .collect::<String>()
                )
            };
            first += &first_lines(&r.lua_errors, 100);
            if !r.log_errors.is_empty() {
                first += "<br>";
                first += &first_lines(&r.log_errors, 2);
            }
            o += &format!(
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                i + 1,
                r.short,
                r.zone_id,
                r.status,
                r.boot_ms,
                r.lua_errors.len(),
                r.log_errors.len(),
                if r.count_mismatch() { "yes" } else { "" },
                if r.map { "ok" } else { "none" },
                first.replace('|', "\\|")
            );
        }
        o += "\n";
    }
    // distinct log errors over all zones: the text with the zone parts cut off, how many zones, one zone
    let mut distinct: std::collections::BTreeMap<String, (usize, String)> = Default::default();
    for r in results {
        let mut seen = std::collections::BTreeSet::new();
        for l in &r.log_errors {
            let key: String = l
                .split(" -- [")
                .next()
                .unwrap_or("")
                .replace("  ", " ")
                .trim()
                .chars()
                .take(220)
                .collect();
            if seen.insert(key.clone()) {
                let e = distinct.entry(key).or_insert((0, r.short.clone()));
                e.0 += 1;
            }
        }
    }
    let mut d: Vec<_> = distinct.into_iter().collect();
    d.sort_by_key(|a| std::cmp::Reverse(a.1.0));
    o += "## Distinct log errors (zones that logged each, first zone)\n\n";
    if d.is_empty() {
        o += "None.\n\n";
    }
    for (k, (n, z)) in d.iter().take(60) {
        o += &format!("- {n} zones ({z}): `{}`\n", k.replace('`', "'"));
    }
    o += "\n";
    o += "## Count mismatches (Rust vs SQL)\n\n| zone | spawn2 | SQL spawn2 | spawnable | NPCs | doors | SQL doors | objects | SQL object+ground |\n|---|---|---|---|---|---|---|---|---|\n";
    for r in results.iter().filter(|r| r.count_mismatch()) {
        o += &format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            r.short,
            r.spawn2,
            r.sql_spawn2,
            r.sql_spawnable,
            r.npcs,
            r.doors,
            r.sql_doors,
            r.objects,
            r.sql_objects + r.sql_ground
        );
    }
    o += "\n## Every zone\n\n| zone | id | status | boot ms | spawn2 | spawnable | NPCs | NPC types | doors | objects | map | water | nav | Lua errors | log errors |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n";
    let mut all: Vec<&ZoneResult> = results.iter().collect();
    all.sort_by(|a, b| a.short.cmp(&b.short));
    for r in all {
        o += &format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            r.short,
            r.zone_id,
            r.status,
            r.boot_ms,
            r.spawn2,
            r.sql_spawnable,
            r.npcs,
            r.npc_types,
            r.doors,
            r.objects,
            if r.map { "ok" } else { "none" },
            if r.water { "ok" } else { "-" },
            if r.nav_file { "ok" } else { "-" },
            r.lua_errors.len(),
            r.log_errors.len()
        );
    }
    o
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "boots every zone against the real database; run by hand in release"]
async fn sweep_all_zones() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set");
        return;
    };
    let Ok(cfg) = Config::load(std::path::Path::new(&dir)) else {
        eprintln!("no config in {dir}");
        return;
    };
    let Some(real) = db_pool().await else { return };
    let only: Vec<String> = std::env::var("SWEEP_ONLY")
        .map(|v| v.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    let limit: usize = std::env::var("SWEEP_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX);
    let mut tables: Vec<(&str, &str)> = BOOT_TABLES.to_vec();
    for t in SWEEP_TABLES {
        if !tables.iter().any(|(n, _)| n == t) {
            tables.push((t, "*"));
        }
    }
    // the boot tables above are copied with filters (instance_list) or empty; the sweep wants
    // every row of them
    for (n, f) in tables.iter_mut() {
        if SWEEP_TABLES.contains(n) {
            *f = "*";
        }
    }
    // only the tables that exist (a schema without LDoN or faction tables must not stop the sweep)
    let mut present = vec![];
    {
        let mut c = real.get_conn().await.unwrap();
        for (t, f) in &tables {
            let e: Option<String> = c
                .query_first(format!("SHOW TABLES LIKE '{t}'"))
                .await
                .unwrap_or(None);
            if e.is_some() {
                present.push((*t, *f));
            } else {
                eprintln!("sweep: table {t} does not exist, not copied");
            }
        }
    }
    // copies a crashed earlier sweep left behind
    {
        let mut c = real.get_conn().await.unwrap();
        for pat in [r"zz\_rustsweep\_%", r"zz\_rustzone\_sweep\_%"] {
            let stale: Vec<String> = c
                .query(format!("SHOW TABLES LIKE '{pat}'"))
                .await
                .unwrap_or_default();
            for t in stale {
                if t.starts_with("zz_rustsweep_") || t.starts_with("zz_rustzone_sweep_") {
                    let _ = c.query_drop(format!("DROP TABLE IF EXISTS `{t}`")).await;
                }
            }
        }
    }
    let started = eq_clock::real::now();
    let results = Arc::new(Mutex::new(Vec::<ZoneResult>::new()));
    let res2 = results.clone();
    let real2 = real.clone();
    let cfg2 = cfg.clone();
    with_scratch_at(Scratch("zz_rustzone_sweep_"), &present, move |db| async move {
        let sink = Arc::new(Mutex::new(Vec::<String>::new()));
        eq_log::instance().capture_console(Some(sink.clone()));
        // SWEEP_TRACE=1 prints the captured log as it arrives (to find where a zone hangs)
        if std::env::var("SWEEP_TRACE").is_ok() {
            let s2 = sink.clone();
            std::thread::spawn(move || {
                let mut n = 0;
                loop {
                    eq_clock::real::thread_sleep(Duration::from_millis(500));
                    if let Ok(v) = s2.try_lock() {
                        if v.len() < n {
                            n = 0;
                        }
                        for l in v.iter().skip(n) {
                            eprintln!("T {}", l.lines().next().unwrap_or(""));
                        }
                        n = v.len();
                    }
                }
            });
        }
        // the zone list comes from the scratch copy, as the zone itself reads it
        let (mut probe, _rx) = server(0, db.clone(), vec![]);
        assert!(probe.startup().await, "startup");
        let mut zones: Vec<(u32, String)> = probe
            .store
            .zones
            .iter()
            .filter(|z| !z.short_name.is_empty())
            .map(|z| (z.zoneidnumber as u32, z.short_name.clone()))
            .collect();
        zones.sort();
        zones.dedup_by_key(|z| z.0);
        drop(probe);
        let zones: Vec<_> = zones
            .into_iter()
            .filter(|(_, n)| only.is_empty() || only.contains(n))
            .take(limit)
            .collect();
        eprintln!("sweep: {} zones", zones.len());
        for (i, (id, short)) in zones.iter().enumerate() {
            let t0 = eq_clock::real::now();
            let (mut r, _) = boot_one(db.clone(), cfg2.clone(), *id, sink.clone()).await;
            if r.short.is_empty() {
                r.short = short.clone();
            }
            let criteria = r.criteria.clone();
            let q = |sql: String| count(&real2, sql);
            r.sql_spawn2 = q(format!(
                "SELECT COUNT(*) FROM spawn2 WHERE zone = '{short}' AND (version = 0 OR version = -1) {criteria}"
            ))
            .await;
            r.sql_spawnable = q(format!(
                "SELECT COUNT(*) FROM spawn2 s WHERE s.zone = '{short}' AND (s.version = 0 OR s.version = -1) {criteria} \
                 AND EXISTS (SELECT 1 FROM spawnentry e WHERE e.spawngroupID = s.spawngroupID)"
            ))
            .await;
            // Zone::LoadZoneObjects also makes a door of every static locked object (type 0)
            r.sql_doors = q(format!(
                "SELECT COUNT(*) FROM doors WHERE zone = '{short}' AND (version = 0 OR version = -1) {criteria}"
            ))
            .await
                + q(format!(
                    "SELECT COUNT(*) FROM object WHERE zoneid = {id} AND type = 0 AND (version = 0 OR version = -1) {criteria}"
                ))
                .await;
            r.sql_objects = q(format!(
                "SELECT COUNT(*) FROM object WHERE zoneid = {id} AND (version = 0 OR version = -1) {criteria}"
            ))
            .await;
            // Zone::LoadGroundSpawns: max_allowed objects for each of the first 50 rows with a real item
            r.sql_ground = q(format!(
                "SELECT COALESCE(SUM(t.max_allowed), 0) FROM (SELECT max_allowed, item FROM ground_spawns                  WHERE zoneid = {id} AND (version = 0 OR version = -1) {criteria} LIMIT 50) t                  WHERE t.item >= 1 AND t.item < 1048575 AND EXISTS (SELECT 1 FROM items i WHERE i.id = t.item)"
            ))
            .await;
            if !r.map_name.is_empty() {
                let nav = cfg2
                    .dir
                    .join(&cfg2.map_dir)
                    .join("nav")
                    .join(format!("{}.nav", r.map_name));
                r.nav_file = nav.exists();
            }
            eprintln!(
                "sweep {}/{} {} [{}] {} ms, spawn2 {}/{}, npcs {}, doors {}/{}, lua errors {}",
                i + 1,
                zones.len(),
                r.short,
                r.status,
                t0.elapsed().as_millis(),
                r.spawn2,
                r.sql_spawn2,
                r.npcs,
                r.doors,
                r.sql_doors,
                r.lua_errors.len()
            );
            res2.lock().unwrap().push(r);
        }
        eq_log::instance().capture_console(None);
    })
    .await;
    real.disconnect().await.ok();
    let results = results.lock().unwrap().clone();
    let date = civil_date(crate::unix_now());
    let out = std::env::var("SWEEP_OUT").unwrap_or_else(|_| {
        std::env::temp_dir()
            .join(format!("zone_sweep_{date}.md"))
            .to_string_lossy()
            .into_owned()
    });
    let md = report(&results, started.elapsed().as_secs(), &date);
    std::fs::write(&out, md).expect("write the report");
    eprintln!("sweep report: {out}");
}
