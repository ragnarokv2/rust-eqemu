//! Full stack on loopback: rust-login (the real binary), rust-world and rust-zone in this process,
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
use rust_world::{World, world};
use tokio::net::{TcpListener, UdpSocket};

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
    "rule_sets",
    "rule_values",
    "variables",
    "command_settings",
    "command_subsettings",
    "base_data",
    "damageshieldtypes",
    // Zone::LoadLevelEXPMods: read at zone boot with Zone:LevelBasedEXPMods (on in the PEQ rule set); an
    // empty copy would zero every experience gain
    "level_exp_mods",
];
/// empty copies: what the flows write or look up
const EMPTY: &[&str] = &[
    "account",
    "character_data",
    "character_bind",
    "character_skills",
    "character_languages",
    "character_material",
    "character_leadership_abilities",
    "character_currency",
    "character_spells",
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
    "character_auras",
    "auras",
    "account_ip",
    "group_id",
    "group_leaders",
    "raid_members",
    "raid_leaders",
    "tasks",
    "task_activities",
    "character_tasks",
    "character_activities",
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
    "spawn2_disabled",
    "spawn_conditions",
    "spawn_condition_values",
    "spawn_events",
    "respawn_times",
    "login_accounts",
    "login_world_servers",
    "login_server_admins",
    "login_api_tokens",
    // what the zone and world also read or save for a character: without these every character
    // save of a scenario failed ("queued save ... failed 5 times and is lost")
    "character_buffs",
    "character_alternate_abilities",
    "character_tribute",
    "character_pet_info",
    "character_stats_record",
    "character_pet_buffs",
    "character_pet_inventory",
    "timers",
    "faction_values",
    "adventure_members",
    // Database::GetAdventureStats at zone-in
    "adventure_stats",
    // Horse::GetHorseType, read when a mount spell is cast
    "horses",
    // Client::ReadBook
    "books",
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
    "character_parcels",
    "character_parcels_containers",
    "petitions",
    "guild_bank",
    "buyer",
    "buyer_buy_lines",
    "buyer_trade_items",
    "aa_ranks",
    "aa_rank_effects",
    "aa_rank_prereqs",
    "trader_audit",
    "dynamic_zone_templates",
    "character_stats_record",
    // the experience modifiers of a character: read at zone-in, written when it leaves
    "character_exp_modifiers",
];

struct Child_(Child);
impl Drop for Child_ {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn free_udp() -> u16 {
    // a std socket: tokio refuses a blocking one on Unix, and only the port is wanted
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
/// the first port of `n` consecutive free UDP ports, well above what free_udp hands out next
fn free_udp_block(n: u16) -> u16 {
    loop {
        let base = free_udp().saturating_add(300);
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
/// GET /metrics from 127.0.0.1:`port`; None when nothing listens.
async fn scrape(port: u16) -> Option<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .ok()?;
    let req = b"GET /metrics HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
    s.write_all(req).await.ok()?;
    let mut body = String::new();
    s.read_to_string(&mut body).await.ok()?;
    Some(body)
}

fn free_tcp() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn wait_for(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>, needle: &str, secs: u64) {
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
        .args(eq_bot::time::cargo_features())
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

#[test]
fn bot_logs_in_zones_in_and_acts() {
    rust_world::run_big_stack(async {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eq_bot::skip("EQEMU_SERVER_DIR not set (the eq-bot full flow test)");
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
            eq_db_repos::conn::database_unreachable("the full flow");
        };
        let prefix = format!("zz_rustzone_eqbot{}_", std::process::id());
        let res = tokio::spawn(scenario(pool.clone(), dir, prefix.clone())).await;
        // drop every scratch table, even when the scenario failed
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
        if let Err(e) = res {
            std::panic::resume_unwind(e.into_panic());
        }
    });
}

async fn scenario(pool: mysql_async::Pool, dir: String, prefix: String) {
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
    // and the zone processes of this test are not restarted by a launcher: an emptied zone goes back
    // to sleep instead of ending its process (the zone reads this from the table when it boots, which
    // replaces what is set on the server below; upstream's default and the PEQ dump both say true)
    for (rule, v) in [
        ("Character:FinalRaidExpMultiplier", "1.0"),
        ("Character:RaidExpMultiplier", "0.2"),
        ("Zone:KillProcessOnDynamicShutdown", "false"),
        // a removed expedition member inside the instance is sent out after this long (default 60 s)
        ("DynamicZone:ClientRemovalDelayMS", "3000"),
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
    let wcfg_ls_port = free_tcp();
    let zone_ports = free_udp_block(9);
    let wdb = WorldDb::with_scratch_prefix(pool.clone(), &prefix);
    let json = format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Bot Test World","key":"{KEY}",
        "address":"127.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{{"host":"127.0.0.1","port":"{wcfg_ls_port}","account":"a","password":"p"}}}},
        "ucs":{{"host":"127.0.0.1","port":"7778"}},
        "zones":{{"ports":{{"low":"{zone_ports}","high":"{}"}}}}}}}}"#,
        zone_ports + 8
    );
    let cfg = WorldConfig::parse(&json).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(cfg, Rules::default(), wdb, tx.clone());
    w.zone_rows = w.db.zones().await;
    w.load_char_create().await;
    w.guilds_load().await;
    w.shared_tasks_load().await;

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
    // the explore area of the shared task begins 8 units east of where a new character of this
    // combination stands (its start_zones row, or the zone's safe point as in world's GetStartZone).
    // The zone checks explore areas on the client's task timer (TaskSystem:PeriodicCheckTimer, 5 s),
    // not on movement: over the whole zone the task was complete, and so locked against invitations,
    // within 5 s of the assignment, before or after the invitation of the scenario
    let start: Option<(f32, f32, f32)> = c
        .query_first(format!(
            "SELECT x, y, z FROM {prefix}start_zones WHERE zone_id = {zid} AND player_class = {} AND player_deity = {} AND player_race = {} LIMIT 1",
            { combo.Class },
            { combo.Deity },
            { combo.Race }
        ))
        .await
        .unwrap();
    let start_x = match start {
        Some((x, y, z)) if x != 0.0 || y != 0.0 || z != 0.0 => x,
        _ => c
            .query_first::<f32, _>(format!(
                "SELECT safe_x FROM {prefix}zone WHERE zoneidnumber = {zid} AND version = 0"
            ))
            .await
            .unwrap()
            .unwrap_or(0.0),
    };
    // the east edge keeps the instance's safe point out: a member waiting there must not complete the walk
    c.query_drop(format!(
        "UPDATE {prefix}task_activities SET min_x = {}, max_x = {} WHERE taskid = 9001",
        start_x + 8.0,
        start_x + 100.0
    ))
    .await
    .unwrap();
    w.shared_tasks_load().await;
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
        (
            "items",
            "id IN (SELECT item_id FROM starting_items) OR id IN (SELECT item FROM ground_spawns) OR id IN (SELECT itemid FROM object)".to_string(),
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

    // no NPC of the zone ignores aggro (the cast below makes its target hate the caster), and none
    // hits for more than 1: the rows of this zone go up to maxdmg 449, and the caster (518 hit
    // points, three casts to the kill) died first when such an NPC was the nearest
    c.query_drop(format!(
        "UPDATE {prefix}npc_types SET special_abilities = '', hp = 3, hp_regen_rate = 0, hp_regen_per_second = 0, level = 18, mindmg = 1, maxdmg = 1, \n         merchant_id = 0, class = IF(class IN (40, 41, 61, 62), 1, class)"
    ))
    .await
    .unwrap();
    // the last spell row of the scratch table becomes a wizard nuke: 1 damage, 0.5 s, range 300. The
    // row's other effects and its limit go: the limit of SE_CurrentHP is a target restriction
    // (PassCastRestriction), and the last row of the PEQ dump carries 160 there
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
    let sod = free_udp();
    let login_cfg = serde_json::json!({
        "database": {"host": d["host"], "port": d["port"].as_str().and_then(|p| p.parse::<u16>().ok()).unwrap_or(3306),
                     "db": d["db"], "user": d["username"], "password": d["password"]},
        "account": {"auto_create_accounts": true},
        "worldservers": {"unregistered_allowed": true, "show_player_count": true},
        "web_api": {"enabled": false},
        "security": {"mode": 14},
        "general": {"listen_port": wcfg_ls_port, "bind_address": "127.0.0.1"},
        "client_configuration": {"titanium_port": free_udp(), "sod_port": sod, "larion_port": free_udp(),
                                 "display_expansions": true, "max_expansions_mask": 524287}
    });
    std::fs::write(tmp.join("login.json"), login_cfg.to_string()).unwrap();
    std::fs::write(
        tmp.join("login_opcodes.conf"),
        "OP_SessionReady=0x0001\nOP_Login=0x0002\nOP_ServerListRequest=0x0004\nOP_PlayEverquestRequest=0x000d\nOP_PlayEverquestResponse=0x0021\nOP_ChatMessage=0x0016\nOP_LoginAccepted=0x0017\nOP_ServerListResponse=0x0018\n",
    )
    .unwrap();
    let sodconf = include_str!("../../loginserver/tests/sod_opcodes.conf");
    std::fs::write(tmp.join("login_opcodes_sod.conf"), sodconf).unwrap();
    std::fs::write(tmp.join("login_opcodes_larion.conf"), sodconf).unwrap();
    let mut child = Command::new(login_binary())
        .arg(&tmp)
        .env("RUST_LOGIN_TABLE_PREFIX", &prefix)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let _login = Child_(child);
    let (ltx, mut lrx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            eprintln!("login: {l}");
            let _ = ltx.send(l);
        }
    });
    wait_for(&mut lrx, "[main] server started", 20).await;
    let _ = std::fs::remove_dir_all(&tmp);

    // ---- world
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let world_udp: SocketAddr = udp.local_addr().unwrap();
    w.attach_client_socket(udp);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_tcp = l.local_addr().unwrap().port();
    tokio::spawn(world::servertalk_server(
        l,
        KEY.as_bytes().to_vec(),
        tx.clone(),
    ));
    tokio::spawn(world::ls_client(
        0,
        "127.0.0.1".into(),
        wcfg_ls_port,
        tx.clone(),
    ));
    let world_task = tokio::spawn(world::run(w, rx));
    wait_for(&mut lrx, "world registered", 20).await;

    // ---- zone (a free dynamic process that connects to world)
    // the quest script of the expedition scenario: a player script that answers what the bots say
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    std::fs::create_dir_all(qdir.join("quests").join(&short)).unwrap();
    std::fs::write(
        qdir.join("quests").join(&short).join("player.lua"),
        format!(
            r#"function event_say(e)
  if e.message == "create" then
    local exp = eq.create_expedition("{short}", 0, 3600, "Test Expedition", 2, 6)
    if exp then
      exp:AddLockout("Boss", 600)
    end
  elseif e.message == "version" then
    e.self:Message(15, "script v1")
  elseif e.message == "sharedtask" then
    e.self:AssignTask(9001)
  elseif e.message == "enter" then
    e.self:MovePCDynamicZone("{short}")
  elseif e.message == "expinfo" then
    -- inside the instance: the expedition of the zone, and the same one found by its dynamic zone id and by
    -- the zone and instance; the task of the dynamic zone (none: an expedition's is not a shared task's)
    local exp = eq.get_expedition()
    local by_dz = eq.get_expedition_by_dz_id(exp:GetDynamicZoneID())
    local by_zone = eq.get_expedition_by_zone_instance(eq.get_zone_id(), eq.get_zone_instance_id())
    e.self:Message(15, "expinfo " .. exp:GetID() .. " " .. by_dz:GetID() .. " " .. by_zone:GetID() .. " " .. eq.get_dz_task_id())
  elseif e.message == "taskdz" then
    e.self:CreateTaskDynamicZone(9001, {{instance = {{zone = "{short}", version = 0}}}})
  elseif e.message == "taskinfo" then
    e.self:Message(15, "taskinfo " .. eq.get_dz_task_id())
  elseif e.message == "enddz" then
    eq.end_dz_task()
  elseif e.message == "expire" then
    local exp = eq.get_expedition_by_char_id(e.self:CharacterID())
    if exp then
      eq.update_instance_timer(exp:GetInstanceID(), 4)
    end
  end
end
"#
        ),
    )
    .unwrap();
    // zone metrics on: world's first zone gets the first port of the range, so its page is on
    // metrics_port + 1, the second zone's on + 2
    let metrics_base = free_tcp().saturating_sub(1);
    let zcfg = rust_zone::config::Config {
        metrics_port: metrics_base,
        quest_watch: true,
        zone_port_low: zone_ports,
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
    let (ztx, zrx) = tokio::sync::mpsc::unbounded_channel();
    let db_opts = eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        .expect("database options");
    let mut s = rust_zone::Server::new(
        zcfg.clone(),
        rust_zone::db::Db::with_prefix(pool.clone(), &prefix).with_opts(db_opts.clone().into()),
        ztx,
    );
    s.launcher_name = "NONE".into();
    s.launched_name = "dynamic_eqbot".into();
    s.enable_metrics_if_configured();
    s.rules.set("Logging:PlayerEventsQSProcess", "false");
    s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
    assert!(s.startup().await, "zone startup");
    // the zone's timers use a per-thread clock (the server runs on one thread): give it its own
    // current-thread runtime instead of the shared multi-thread one
    // the zone threads end with the scenario (`stop` sent): a zone left running would save the characters it
    // still holds into tables that are dropped by then
    let (stop, stopped) = tokio::sync::watch::channel(());
    let mut stopped1 = stopped.clone();
    let zone_thread = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    tokio::select! {
                        _ = rust_zone::serve(s, zrx, ".".into(), 0) => {}
                        _ = stopped1.changed() => {}
                    }
                })
        })
        .unwrap();
    // a second idle zone process: world boots the expedition's instance on it
    let (ztx2, zrx2) = tokio::sync::mpsc::unbounded_channel();
    let mut s2 = rust_zone::Server::new(
        zcfg.clone(),
        rust_zone::db::Db::with_prefix(pool.clone(), &prefix).with_opts(db_opts.clone().into()),
        ztx2,
    );
    s2.launcher_name = "NONE".into();
    s2.launched_name = "dynamic_eqbot2".into();
    s2.enable_metrics_if_configured();
    s2.rules.set("Logging:PlayerEventsQSProcess", "false");
    s2.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
    assert!(s2.startup().await, "second zone startup");
    let mut stopped2 = stopped.clone();
    let zone_thread2 = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    tokio::select! {
                        _ = rust_zone::serve(s2, zrx2, ".".into(), 0) => {}
                        _ = stopped2.changed() => {}
                    }
                })
        })
        .unwrap();
    // a third: the shared task's dynamic zone is another instance, booted while the expedition's process is
    // still up
    let (ztx3, zrx3) = tokio::sync::mpsc::unbounded_channel();
    let mut s3 = rust_zone::Server::new(
        zcfg,
        rust_zone::db::Db::with_prefix(pool.clone(), &prefix).with_opts(db_opts.into()),
        ztx3,
    );
    s3.launcher_name = "NONE".into();
    s3.launched_name = "dynamic_eqbot3".into();
    s3.enable_metrics_if_configured();
    s3.rules.set("Logging:PlayerEventsQSProcess", "false");
    s3.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
    assert!(s3.startup().await, "third zone startup");
    let mut stopped3 = stopped;
    let zone_thread3 = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    tokio::select! {
                        _ = rust_zone::serve(s3, zrx3, ".".into(), 0) => {}
                        _ = stopped3.changed() => {}
                    }
                })
        })
        .unwrap();
    eq_bot::time::sleep(Duration::from_millis(500)).await;

    // ---- the bot
    let mut cfg = Config::new(world_udp);
    cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
    cfg.timeout = Duration::from_secs(20);
    let mut bot = Bot::connect(cfg).await.expect("connect to loginserver");
    let chars = bot.login("botuser", "botpass").await.expect("login");
    assert!(chars.is_empty(), "new account has no characters");
    let name = "Eqbottest";
    let b = alloc.BaseStats;
    let chars = bot
        .create_character(&CharSpec {
            name: name.into(),
            race: { combo.Race },
            class: { combo.Class },
            deity: { combo.Deity },
            start_zone: zid,
            gender: 0,
            stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
        })
        .await
        .expect("create character");
    assert_eq!(chars.len(), 1);
    assert_eq!(chars[0].name, name);

    let mut ev = bot.events();
    bot.enter_world(name).await.expect("enter world");
    let m = bot.model();
    assert_eq!(m.me.name, name);
    assert_eq!(m.me.zone_id as u32, zid, "profile zone");
    assert_eq!(m.zone_short, short, "NewZone names the zone");
    assert!(m.me.id != 0, "we know our spawn id");
    assert!(
        !m.zone_points.is_empty() || short == "bazaar",
        "zone points decoded"
    );

    // NPC spawns arrive (zone spawns are sent around zone-in)
    bot.wait_until(
        |m| m.spawns.values().any(|s| s.info.is_npc),
        Duration::from_secs(15),
    )
    .await
    .expect("NPC spawns");
    let npcs = bot.with_model(|m| m.spawns.values().filter(|s| s.info.is_npc).count());
    eprintln!("zone {short}: {npcs} NPC spawns");

    // doors and objects: the zone tells us about them at zone-in
    bot.wait_until(|m| !m.doors.is_empty(), Duration::from_secs(10))
        .await
        .expect("doors");
    assert!(bot.with_model(|m| !m.objects.is_empty()), "world objects");

    // say: the zone echoes it back to us
    bot.say("hello from eq-bot");
    ev.wait_for(
        |e| matches!(e, Event::Chat(c) if c.text == "hello from eq-bot"),
        Duration::from_secs(10),
    )
    .await
    .expect("say echo");

    // move 12 units: our model follows, and the zone saves it on camp
    let (x0, y0, z0) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
    bot.move_to_and_wait(x0 + 12.0, y0, z0, Duration::from_secs(10))
        .await
        .expect("move");
    eq_bot::time::sleep(Duration::from_millis(300)).await;

    // target an NPC
    let npc = bot
        .with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && !s.info.name.starts_with("zone_controller"))
                .map(|s| s.info.name.clone())
        })
        .unwrap();
    assert!(bot.target_name(&npc));
    bot.wait_until(|m| m.target.is_some(), Duration::from_secs(5))
        .await
        .expect("target");

    // the zone's metrics page: one client, ticks timed, packets counted
    let mut pages = String::new();
    for p in [metrics_base + 1, metrics_base + 2] {
        pages += &scrape(p).await.unwrap_or_default();
    }
    assert!(pages.contains("zone_clients 1\n"), "{pages}");
    assert!(
        pages.contains("zone_tick_seconds_count{kind=\"wall\"} "),
        "{pages}"
    );
    assert!(pages.contains("zone_opcodes_in_total{op=\""), "{pages}");
    assert!(pages.contains("zone_world_link_up 1\n"), "{pages}");

    // camp: OP_Camp then OP_Logout; the zone answers and we are disconnected
    bot.camp(Duration::from_millis(300)).await.expect("camp");
    eq_bot::time::sleep(Duration::from_millis(500)).await;
    let row: Option<(f32, u8)> = c
        .query_first(format!(
            "SELECT x, ingame FROM {prefix}character_data WHERE name = '{name}'"
        ))
        .await
        .unwrap();
    let (sx, ingame) = row.expect("character row");
    assert_eq!(ingame, 0, "logged out");
    assert!(
        (sx - (x0 + 12.0)).abs() < 1.5,
        "the zone saved the moved position (x {sx}, wanted {})",
        x0 + 12.0
    );

    drop(bot);

    // the scenario runner (what eq-bot-run runs) on the same account: it plays the character made above
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let mut cfg = Config::new(world_udp);
    cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
    cfg.timeout = Duration::from_secs(20);
    let mut ctx = eq_bot::scenario::Ctx {
        cfg,
        auth: eq_bot::scenario::Auth::Login {
            user: "botuser".into(),
            pass: "botpass".into(),
        },
        character: Some(name.into()),
        bot: None,
        chosen: String::new(),
    };
    let out = eq_bot::scenario::run(eq_bot::scenario::ALL, &mut ctx).await;
    let report = eq_bot::scenario::report("test", &out);
    assert_eq!(report["ok"], true, "{report:#}");
    assert_eq!(out.len(), eq_bot::scenario::ALL.len());

    // ---- GM commands: the player account is refused, a GM account (status 255) gets its answers
    // the sub command settings are the upstream statics (the first load inserts them)
    c.query_drop(format!("DELETE FROM {prefix}command_subsettings"))
        .await
        .unwrap();
    // command_settings rows of the parents (command_init adds aliases only for commands that have a row)
    // (and the upstream default levels of the commands the scenarios use, whatever the real table says)
    for (cmd, access) in [
        ("set", 50),
        ("show", 50),
        ("find", 50),
        ("help", 0),
        ("kill", 100),
        ("repop", 100),
        ("summonitem", 200),
        ("npctypespawn", 10),
        ("reload", 200),
        ("zone", 50),
    ] {
        c.query_drop(format!(
            "REPLACE INTO {prefix}command_settings (command, access, aliases) VALUES ('{cmd}', {access}, '')"
        ))
        .await
        .unwrap();
    }
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    for (set, user, pass, character) in [
        (eq_bot::scenario::GM_REFUSED, "botuser", "botpass", name),
        (eq_bot::scenario::GM, "gmuser", "gmpass", "Gmbot"),
    ] {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        if character == "Gmbot" {
            let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
            maker.login(user, pass).await.expect("login");
            maker
                .create_character(&CharSpec {
                    name: character.into(),
                    race: { combo.Race },
                    class: { combo.Class },
                    deity: { combo.Deity },
                    start_zone: zid,
                    gender: 0,
                    stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
                })
                .await
                .expect("create the GM character");
            drop(maker);
            c.query_drop(format!(
                "UPDATE {prefix}account SET status = 255 WHERE id =                  (SELECT account_id FROM {prefix}character_data WHERE name = '{character}')"
            ))
            .await
            .unwrap();
            eq_bot::time::sleep(Duration::from_secs(1)).await;
        }
        let mut ctx = eq_bot::scenario::Ctx {
            cfg,
            auth: eq_bot::scenario::Auth::Login {
                user: user.into(),
                pass: pass.into(),
            },
            character: Some(character.into()),
            bot: None,
            chosen: String::new(),
        };
        let out = eq_bot::scenario::run(set, &mut ctx).await;
        let report = eq_bot::scenario::report("test", &out);
        assert_eq!(report["ok"], true, "{character}: {report:#}");
        drop(ctx);
        eq_bot::time::sleep(Duration::from_secs(1)).await;
    }

    // ---- a spell: a level 20 wizard casts a direct damage spell at an NPC and the NPC takes it
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
        maker.login("castuser", "castpass").await.expect("login");
        maker
            .create_character(&CharSpec {
                name: "Castbot".into(),
                race: { combo.Race },
                class: { combo.Class },
                deity: { combo.Deity },
                start_zone: zid,
                gender: 0,
                stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
            })
            .await
            .expect("create the caster");
        drop(maker);
        c.query_drop(format!(
            "UPDATE {prefix}character_data SET class = 12, level = 20, mana = 200 WHERE name = 'Castbot'"
        ))
        .await
        .unwrap();
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {prefix}character_data WHERE name = 'Castbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        for t in ["character_spells", "character_memmed_spells"] {
            c.query_drop(format!(
                "INSERT INTO {prefix}{t} (id, slot_id, spell_id) VALUES ({cid}, 0, {sid})"
            ))
            .await
            .unwrap();
        }
        let mut bot = Bot::connect(cfg).await.expect("connect");
        bot.login("castuser", "castpass").await.expect("login");
        let mut ev = bot.events();
        bot.enter_world("Castbot").await.expect("enter world");
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.is_npc),
            Duration::from_secs(15),
        )
        .await
        .expect("NPC spawns");
        // the nearest NPC (the spell reaches 300 units)
        let npc = bot
            .with_model(|m| {
                let (x, y, z) = (m.me.x, m.me.y, m.me.z);
                let d = |s: &&eq_bot::model::Spawn| {
                    (s.info.x - x).powi(2) + (s.info.y - y).powi(2) + (s.info.z - z).powi(2)
                };
                m.spawns
                    .values()
                    .filter(|s| s.info.is_npc)
                    .min_by(|a, b| d(a).total_cmp(&d(b)))
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        // the zone tells the targeters of an NPC when its health changes
        bot.target_id(npc);
        bot.wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target");
        // the spell is cast from gem 0 at the NPC; a fizzle is possible, so try a few times
        let mut begun = false;
        for _ in 0..6 {
            bot.cast_spell(sid, u32::from(npc), 0);
            if ev
                .wait_for(
                    |e| matches!(e, Event::Other(o) if *o == eq_rof2::ops::OP_BeginCast.0),
                    Duration::from_secs(3),
                )
                .await
                .is_ok()
            {
                begun = true;
                break;
            }
        }
        assert!(begun, "OP_BeginCast: the zone started the cast");
        let mut ev = bot.events();
        ev.wait_for(
            |e| matches!(e, Event::Hp { id } if *id == npc),
            Duration::from_secs(5),
        )
        .await
        .expect("the NPC's health changed: the spell landed");
        // the NPC now hates the caster: it shows in an extended target slot (one second pass)
        bot.wait_until(
            |m| m.xtargets.iter().any(|(id, _)| *id == u32::from(npc)),
            Duration::from_secs(5),
        )
        .await
        .expect("the hater is in an extended target slot");
    }

    // ---- a level 70 bard sings one real song of each target type from its gems: none is interrupted
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
        maker.login("bardsong", "bardpass").await.expect("login");
        maker
            .create_character(&CharSpec {
                name: "Songbot".into(),
                race: { combo.Race },
                class: { combo.Class },
                deity: { combo.Deity },
                start_zone: zid,
                gender: 0,
                stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
            })
            .await
            .expect("create the bard");
        drop(maker);
        // full health (the zone caps it at the level 70 maximum): the row was made at level 1, and the AE
        // song below angers whatever stands near the start point
        c.query_drop(format!(
            "UPDATE {prefix}character_data SET class = 8, level = 70, mana = 0, gm = 1, cur_hp = 100000 WHERE name = 'Songbot'"
        ))
        .await
        .unwrap();
        // The account is invulnerable (the flag `#set invulnerable on` stores): two of the songs hurt
        // every NPC in range, the start zone of the PEQ dump has NPCs up to level 65, and when one of
        // those was near, the bard died before its last song (the zone then drops the client on its
        // death timer and the song is "not begun").
        // the GM flag counts only with GM status on the account (zone-in clears it otherwise): without it the
        // unskilled bard misses notes at random, and a GM never fizzles
        c.query_drop(format!(
            "UPDATE {prefix}account SET status = 255, invulnerable = 1 WHERE id = (SELECT account_id FROM {prefix}character_data WHERE name = 'Songbot')"
        ))
        .await
        .unwrap();
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {prefix}character_data WHERE name = 'Songbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        let songs: Vec<(u32, i32)> = c
            .query(format!(
                "SELECT id, targettype FROM {prefix}spells_new WHERE id <> {sid} AND classes8 BETWEEN 1 AND 70 AND targettype <> 5                  ORDER BY (id = 2601) DESC, targettype"
            ))
            .await
            .unwrap();
        assert!(songs.len() >= 3, "bard songs in the scratch spell table");
        for (gem, (song, _)) in songs.iter().enumerate() {
            for t in ["character_spells", "character_memmed_spells"] {
                c.query_drop(format!(
                    "INSERT INTO {prefix}{t} (id, slot_id, spell_id) VALUES ({cid}, {gem}, {song})"
                ))
                .await
                .unwrap();
            }
        }
        let mut bot = Bot::connect(cfg).await.expect("connect");
        bot.login("bardsong", "bardpass").await.expect("login");
        let mut ev = bot.events();
        bot.enter_world("Songbot").await.expect("enter world");
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.is_npc),
            Duration::from_secs(15),
        )
        .await
        .expect("NPC spawns");
        let npc = bot
            .with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.is_npc && !s.info.name.starts_with("zone_controller"))
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        let me = bot.with_model(|m| m.me.id);
        bot.target_id(npc);
        bot.wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target");
        let mut bad = vec![];
        for (gem, (song, tt)) in songs.iter().enumerate() {
            let mut ev2 = bot.events();
            bot.cast_spell(*song, u32::from(npc), gem as u32);
            // the real client keeps sending position updates while it sings (a bard is never interrupted by it)
            let (mx, my, mz) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
            for i in 0..3 {
                bot.move_to(mx + 0.3 * (i + 1) as f32, my, mz);
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            // everything the zone says for the next four seconds
            let (mut began, mut interrupted) = (false, false);
            let end = eq_clock::Instant::now() + Duration::from_secs(4);
            while let Ok(Some(e)) = eq_clock::timeout_at(end, ev2.next()).await {
                match e {
                    Event::Other(o) if o == eq_rof2::ops::OP_BeginCast.0 => began = true,
                    Event::Other(o) if o == eq_rof2::ops::OP_InterruptCast.0 => interrupted = true,
                    _ => {}
                }
            }
            eprintln!(
                "SONG {song} targettype {tt} gem {gem}: began {began} interrupted {interrupted}"
            );
            if interrupted || !began {
                bad.push((*song, *tt));
            }
            eq_bot::time::sleep(Duration::from_millis(1500)).await;
        }
        let _ = (me, &mut ev);
        assert!(bad.is_empty(), "songs interrupted or not begun: {bad:?}");
    }

    // ---- a raid: four level 20 wizards, two groups of two, join into one raid
    {
        let names = ["Raidbota", "Raidbotb", "Raidbotc", "Raidbotd"];
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        for (i, n) in names.iter().enumerate() {
            let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
            let user = format!("raiduser{i}");
            maker.login(&user, "raidpass").await.expect("login");
            maker
                .create_character(&CharSpec {
                    name: (*n).into(),
                    race: { combo.Race },
                    class: { combo.Class },
                    deity: { combo.Deity },
                    start_zone: zid,
                    gender: 0,
                    stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
                })
                .await
                .expect("create a raider");
            drop(maker);
            c.query_drop(format!(
                "UPDATE {prefix}character_data SET class = 12, level = 20, mana = 200, exp = 0, group_leadership_points = 8 WHERE name = '{n}'"
            ))
            .await
            .unwrap();
            let cid: u32 = c
                .query_first(format!(
                    "SELECT id FROM {prefix}character_data WHERE name = '{n}'"
                ))
                .await
                .unwrap()
                .unwrap();
            for t in ["character_spells", "character_memmed_spells"] {
                c.query_drop(format!(
                    "INSERT INTO {prefix}{t} (id, slot_id, spell_id) VALUES ({cid}, 0, {sid})"
                ))
                .await
                .unwrap();
            }
        }
        let mut bots = vec![];
        for (i, n) in names.iter().enumerate() {
            let mut bot = Bot::connect(cfg.clone()).await.expect("connect");
            bot.login(&format!("raiduser{i}"), "raidpass")
                .await
                .expect("login");
            bot.enter_world(n).await.expect("enter world");
            bot.wait_until(
                |m| m.spawns.values().any(|s| s.info.is_npc),
                Duration::from_secs(15),
            )
            .await
            .expect("NPC spawns");
            bots.push(bot);
        }
        let mut evs: Vec<_> = bots.iter().map(|b| b.events()).collect();

        // two groups: a+b, c+d
        for (lead, member) in [(0usize, 1usize), (2, 3)] {
            bots[lead].group_invite(names[member]);
            evs[member]
                .wait_for(
                    |e| matches!(e, Event::GroupInvite { .. }),
                    Duration::from_secs(5),
                )
                .await
                .expect("group invite");
            bots[member].group_accept(names[lead]);
            evs[lead]
                .wait_for(|e| matches!(e, Event::GroupFollow), Duration::from_secs(5))
                .await
                .expect("group joined");
        }
        // the group leader buys the offense enhancement (leadership ability 9, 4 points): the leader is told,
        // the member sees the leader's ranks
        bots[0].purchase_leadership_aa(9);
        bots[0]
            .wait_until(
                |m| m.leadership_bought == vec![(9, 1, 4)],
                Duration::from_secs(5),
            )
            .await
            .expect("the leader bought the ability and has 4 points left");
        bots[1]
            .wait_until(|m| m.leader_aas[9] == 1, Duration::from_secs(5))
            .await
            .expect("the group member sees the leader's ability");
        // the first leader invites the other group's leader to the raid
        bots[0].raid_invite(names[2]);
        evs[2]
            .wait_for(
                |e| matches!(e, Event::RaidInvite { inviter } if inviter == names[0]),
                Duration::from_secs(5),
            )
            .await
            .expect("raid invite");
        bots[2].raid_accept(names[0]);
        for bot in &bots {
            bot.wait_until(|m| m.raid.len() == 4, Duration::from_secs(10))
                .await
                .expect("every bot sees all four raid members");
        }
        let groups_of = |bot: &Bot| bot.with_model(|m| m.raid.clone());
        let g = groups_of(&bots[3]);
        assert_eq!(g[names[0]], g[names[1]], "a and b share a raid group");
        assert_eq!(g[names[2]], g[names[3]], "c and d share a raid group");
        assert_ne!(g[names[0]], g[names[2]], "two raid groups");

        // /rs reaches the others
        let mut evs: Vec<_> = bots.iter().map(|b| b.events()).collect();
        bots[1].raid_say("raid hello");
        for i in [0usize, 2, 3] {
            evs[i]
                .wait_for(
                    |e| matches!(e, Event::Chat(c) if c.text == "raid hello" && c.channel == 15),
                    Duration::from_secs(5),
                )
                .await
                .unwrap_or_else(|_| panic!("{} heard the raid say", names[i]));
        }

        // the leader makes d the raid's main assist: everybody is told, and d's target will fill
        // a RaidAssist1Target slot (type 17) of a's
        bots[0].xtarget_request(4, 17, "");
        bots[0].raid_delegate_assist(names[3]);
        for (i, bot) in bots.iter().enumerate() {
            bot.wait_until(
                |m| {
                    m.delegates
                        .iter()
                        .any(|(a, act, n)| *a == 3 && *act == 0 && n == names[3])
                },
                Duration::from_secs(5),
            )
            .await
            .unwrap_or_else(|_| panic!("{} was told d is the main assist", names[i]));
        }

        // d hits an NPC: the hater shows in everybody's extended targets and the kill pays the raid
        let npc = bots[3]
            .with_model(|m| {
                let (x, y, z) = (m.me.x, m.me.y, m.me.z);
                let d = |s: &&eq_bot::model::Spawn| {
                    (s.info.x - x).powi(2) + (s.info.y - y).powi(2) + (s.info.z - z).powi(2)
                };
                m.spawns
                    .values()
                    .filter(|s| s.info.is_npc)
                    .min_by(|a, b| d(a).total_cmp(&d(b)))
                    .map(|s| s.info.id)
            })
            .unwrap() as u16;
        bots[3].target_id(npc);
        bots[3]
            .wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("target");
        // the assist's target shows in a's RaidAssist1Target slot
        bots[0]
            .wait_until(
                |m| m.xtargets.get(4).map(|s| s.0) == Some(u32::from(npc)),
                Duration::from_secs(5),
            )
            .await
            .expect("the main assist's target is in a's assist target slot");
        // a raid group leader buys the same ability: its group in the raid sees it, the other group does not
        bots[2].purchase_leadership_aa(9);
        bots[2]
            .wait_until(
                |m| m.leadership_bought == vec![(9, 1, 4)],
                Duration::from_secs(5),
            )
            .await
            .expect("the raid group leader bought the ability");
        bots[3]
            .wait_until(|m| m.leader_aas[9] == 1, Duration::from_secs(5))
            .await
            .expect("the raid group member sees its leader's ability");
        assert_eq!(
            bots[1].with_model(|m| m.leader_aas[9]),
            1,
            "the other raid group keeps its own leader's ranks"
        );
        // the raid leader marks that NPC 2: every bot sees the mark, and a mark slot would too
        bots[0].target_id(npc);
        bots[0]
            .wait_until(|m| m.target == Some(npc), Duration::from_secs(5))
            .await
            .expect("a targets the npc");
        bots[0].raid_mark_npc(2);
        for (i, bot) in bots.iter().enumerate() {
            bot.wait_until(
                |m| m.marks.contains(&(u32::from(npc), 2)),
                Duration::from_secs(5),
            )
            .await
            .unwrap_or_else(|_| panic!("{} saw the raid mark", names[i]));
        }
        let exp = |n: &'static str| {
            let q = format!("SELECT exp FROM {prefix}character_data WHERE name = '{n}'");
            let pool = pool.clone();
            async move {
                let mut c = pool.get_conn().await.unwrap();
                c.query_first::<u64, _>(q).await.unwrap().unwrap_or(0)
            }
        };
        let mut seen_hater = false;
        let mut paid = false;
        // (1 point a cast on an NPC that regenerates: a slow runner fizzles many casts, so 60 s of tries)
        for _ in 0..40 {
            bots[3].cast_spell(sid, u32::from(npc), 0);
            eq_bot::time::sleep(Duration::from_millis(1500)).await;
            if !seen_hater {
                seen_hater =
                    bots[0].with_model(|m| m.xtargets.iter().any(|(id, _)| *id == u32::from(npc)));
            }
            // the zone saves a client's experience when the kill pays it
            let mut all = true;
            for n in names {
                all &= exp(n).await > 0;
            }
            if all {
                paid = true;
                break;
            }
        }
        assert!(
            seen_hater,
            "the hater of a raid member shows in another member's extended targets"
        );
        if !paid {
            let mut exps = vec![];
            for n in names {
                exps.push((n, exp(n).await));
            }
            let npc_dead = bots[3].with_model(|m| m.dead.contains_key(&npc));
            let hp = bots[3].with_model(|m| m.spawns.get(&npc).map(|s| s.info.hp_pct));
            let (caster_hp, caster_dead) =
                bots[3].with_model(|m| (m.me.hp_pct, m.dead.contains_key(&m.me.id)));
            panic!(
                "the kill's experience was split over the whole raid: exp per member {exps:?}, the NPC {npc} dead: {npc_dead}, hp {hp:?}, the caster {caster_hp}% hit points, dead {caster_dead}, caster texts {:?} messages {:?}",
                bots[3].with_model(|m| m.texts.clone()),
                bots[3].with_model(|m| m.messages.clone())
            );
        }
        // a raid group leader /invites a raider of the other group (OP_GroupInvite): a player in a raid cannot be
        // invited to a group (Client::Handle_OP_GroupInvite2: ALREADY_IN_GRP_RAID or TARGET_ALREADY_IN_GROUP), so the
        // raider is never offered the invite and stays where it is
        let mut ev3 = bots[3].events();
        bots[0].group_invite(names[3]);
        assert!(
            ev3.wait_for(
                |e| matches!(e, Event::GroupInvite { .. }),
                Duration::from_secs(3),
            )
            .await
            .is_err(),
            "a raider is not offered a group invite"
        );
    }

    // ---- a duel: two bots in melee reach; the first hits the second for nothing until the duel is asked
    // for and accepted (OP_RequestDuel, OP_DuelAccept), then its blows land (PvP: the flag or a duel)
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let names = ["Duelbota", "Duelbotb"];
        let mut bots = vec![];
        for (i, n) in names.iter().enumerate() {
            let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
            maker
                .login(&format!("dueluser{i}"), "duelpass")
                .await
                .expect("login");
            maker
                .create_character(&CharSpec {
                    name: (*n).into(),
                    race: { combo.Race },
                    class: { combo.Class },
                    deity: { combo.Deity },
                    start_zone: zid,
                    gender: 0,
                    stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
                })
                .await
                .expect("create a duelist");
            drop(maker);
            let mut bot = Bot::connect(cfg.clone()).await.expect("connect");
            bot.login(&format!("dueluser{i}"), "duelpass")
                .await
                .expect("login");
            bot.enter_world(n).await.expect("enter world");
            bots.push(bot);
        }
        let ids: Vec<u32> = bots
            .iter()
            .map(|b| u32::from(b.with_model(|m| m.me.id)))
            .collect();
        for (i, bot) in bots.iter().enumerate() {
            let other = ids[1 - i] as u16;
            bot.wait_until(|m| m.spawns.contains_key(&other), Duration::from_secs(10))
                .await
                .expect("the other duelist is in sight");
        }
        let le = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        // stand a step west of the second, facing east (a melee swing needs the attacker to face its target)
        let at = bots[0]
            .with_model(|m| {
                m.spawns
                    .get(&(ids[1] as u16))
                    .map(|s| (s.info.x, s.info.y, s.info.z))
            })
            .expect("the second duelist's position");
        for dx in [3.0, 1.0] {
            let _ = bots[0]
                .move_to_and_wait(at.0 - dx, at.1, at.2, Duration::from_secs(6))
                .await;
        }
        // no duel, no flag: the first swings at the second and nothing lands
        bots[0].target_id(ids[1] as u16);
        bots[0].auto_attack(true);
        eq_bot::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(
            bots[1].op_count(ops::OP_Damage),
            0,
            "a player cannot hurt a player outside a duel"
        );
        bots[0].auto_attack(false);
        // the first asks, the second accepts
        let r0 = bots[1].op_count(ops::OP_RequestDuel);
        bots[0].send_raw(ops::OP_RequestDuel, le(&[ids[1], ids[0]]));
        assert!(
            bots[1]
                .wait_op(ops::OP_RequestDuel, r0, Duration::from_secs(5))
                .await,
            "the second is challenged"
        );
        let (a0, a1) = (
            bots[0].op_count(ops::OP_DuelAccept),
            bots[1].op_count(ops::OP_DuelAccept),
        );
        bots[1].send_raw(ops::OP_DuelAccept, le(&[ids[0], ids[1]]));
        assert!(
            bots[0]
                .wait_op(ops::OP_DuelAccept, a0, Duration::from_secs(5))
                .await
                && bots[1]
                    .wait_op(ops::OP_DuelAccept, a1, Duration::from_secs(5))
                    .await,
            "both are told the duel began"
        );
        // now the blows land
        let d0 = bots[1].op_count(ops::OP_Damage);
        bots[0].auto_attack(true);
        assert!(
            bots[1]
                .wait_op(ops::OP_Damage, d0, Duration::from_secs(20))
                .await,
            "a duelist hurts the other"
        );
        bots[0].auto_attack(false);
        for bot in &bots {
            bot.camp(Duration::from_millis(500)).await.expect("camp");
        }
    }

    // ---- an expedition: two grouped bots, a script creates it, both zone into its instance, a lockout is
    // set, the instance expires and everybody is sent out
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let names = ["Expbota", "Expbotb"];
        for (i, n) in names.iter().enumerate() {
            let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
            maker
                .login(&format!("expuser{i}"), "exppass")
                .await
                .expect("login");
            maker
                .create_character(&CharSpec {
                    name: (*n).into(),
                    race: { combo.Race },
                    class: { combo.Class },
                    deity: { combo.Deity },
                    start_zone: zid,
                    gender: 0,
                    stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
                })
                .await
                .expect("create an expedition member");
            drop(maker);
        }
        let mut bots = vec![];
        for (i, n) in names.iter().enumerate() {
            let mut bot = Bot::connect(cfg.clone()).await.expect("connect");
            bot.login(&format!("expuser{i}"), "exppass")
                .await
                .expect("login");
            bot.enter_world(n).await.expect("enter world");
            bots.push(bot);
        }
        let mut evs: Vec<_> = bots.iter().map(|b| b.events()).collect();
        bots[0].group_invite(names[1]);
        evs[1]
            .wait_for(
                |e| matches!(e, Event::GroupInvite { .. }),
                Duration::from_secs(5),
            )
            .await
            .expect("group invite");
        bots[1].group_accept(names[0]);
        evs[0]
            .wait_for(|e| matches!(e, Event::GroupFollow), Duration::from_secs(5))
            .await
            .expect("group joined");

        // the script (player.lua) creates the expedition for the group
        bots[0].say("create");
        for (i, bot) in bots.iter().enumerate() {
            bot.wait_until(
                |m| {
                    m.expedition
                        .as_ref()
                        .is_some_and(|e| e.0 == "Test Expedition")
                },
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| panic!("{} got the expedition window", names[i]));
            bot.wait_until(|m| m.expedition_members.len() == 2, Duration::from_secs(5))
                .await
                .expect("both are in the member list");
            bot.wait_until(
                |m| m.lockout_timers.iter().any(|t| t.1 == "Boss"),
                Duration::from_secs(5),
            )
            .await
            .unwrap_or_else(|_| panic!("{} has the Boss lockout timer", names[i]));
        }
        let leader = bots[0].with_model(|m| m.expedition.clone()).unwrap().1;
        assert_eq!(leader, names[0], "the group leader leads the expedition");

        // member statuses (OP_DzMemberListStatus): the second member logs out, the leader sees it offline
        // (2); it comes back, the leader sees it online (1)
        let status = |bot: &Bot| bot.with_model(|m| m.expedition_status.get(names[1]).copied());
        bots[0]
            .wait_until(
                |m| m.expedition_status.get(names[1]) == Some(&1),
                Duration::from_secs(5),
            )
            .await
            .unwrap_or_else(|_| panic!("the member starts online: {:?}", status(&bots[0])));
        bots[1]
            .camp(Duration::from_millis(500))
            .await
            .expect("the member camps");
        bots[0]
            .wait_until(
                |m| m.expedition_status.get(names[1]) == Some(&2),
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| {
                panic!("the leader sees the member offline: {:?}", status(&bots[0]))
            });
        let mut back = Bot::connect(cfg.clone()).await.expect("connect");
        back.login("expuser1", "exppass").await.expect("login");
        back.enter_world(names[1]).await.expect("enter world again");
        bots[1] = back;
        bots[0]
            .wait_until(
                |m| m.expedition_status.get(names[1]) == Some(&1),
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "the leader sees the member online again: {:?}",
                    status(&bots[0])
                )
            });
        bots[1]
            .wait_until(|m| m.expedition_members.len() == 2, Duration::from_secs(5))
            .await
            .expect("the returning member has the expedition window again");

        // both enter the instance
        let home = bots[0].with_model(|m| m.me.zone_id);
        for bot in &bots {
            bot.say("enter");
        }
        for (i, bot) in bots.iter().enumerate() {
            bot.wait_until(
                |m| m.me.instance != 0 && m.me.zone_id == home && m.zoned_in(),
                Duration::from_secs(120),
            )
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "{} zoned into the instance: {:?}",
                    names[i],
                    bot.with_model(|m| m.me.clone())
                )
            });
        }
        let (i0, i1) = (
            bots[0].with_model(|m| m.me.instance),
            bots[1].with_model(|m| m.me.instance),
        );
        assert_eq!(i0, i1, "one instance for the expedition");

        // zoned in for good (the zone drops chat sent while the client is still connecting)
        eq_bot::time::sleep(Duration::from_secs(4)).await;
        // inside the instance the script finds the expedition three ways, all the same one
        let dz_id: u32 = c
            .query_first(format!("SELECT id FROM {prefix}dynamic_zones"))
            .await
            .unwrap()
            .expect("the dynamic zone row");
        bots[0].say("expinfo");
        let want = format!("expinfo {dz_id} {dz_id} {dz_id} 0");
        bots[0]
            .wait_until(|m| m.texts.contains(&want), Duration::from_secs(10))
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "no \"{want}\" ({:?})",
                    bots[0].with_model(|m| m.texts.clone())
                )
            });
        // the lockout is in the database for both members
        let n: Option<u32> = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {prefix}character_expedition_lockouts WHERE event_name = 'Boss'"
            ))
            .await
            .unwrap();
        assert_eq!(n, Some(2), "a Boss lockout per member");

        // the leader removes the second member (OP_DzRemovePlayer: the member list loses them at once, and
        // after DynamicZone:ClientRemovalDelayMS the removed one inside the instance is sent out while the
        // leader stays)
        let mut rm = vec![0u8; 72];
        rm[8..8 + names[1].len()].copy_from_slice(names[1].as_bytes());
        bots[0].send_raw(ops::OP_DzRemovePlayer, rm);
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        let members_now: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {prefix}dynamic_zone_members"))
            .await
            .unwrap();
        assert_eq!(
            members_now,
            Some(1),
            "the removed member is out of the expedition"
        );
        assert_ne!(
            bots[1].with_model(|m| m.me.instance),
            0,
            "still inside before the delay is over"
        );
        bots[1]
            .wait_until(|m| m.me.instance == 0, Duration::from_secs(60))
            .await
            .expect("the removed member is sent out of the instance after the delay");
        assert_ne!(
            bots[0].with_model(|m| m.me.instance),
            0,
            "the leader stays in the instance"
        );

        // the instance expires: the leader is sent to the bind point, the expedition is gone
        bots[0].say("expire");
        bots[0]
            .wait_until(|m| m.me.instance == 0, Duration::from_secs(60))
            .await
            .expect("the leader left the instance");
        let left: Option<u32> = c
            .query_first(format!("SELECT COUNT(*) FROM {prefix}dynamic_zone_members"))
            .await
            .unwrap();
        assert_eq!(left, Some(0), "the expedition has no members");
    }

    // ---- a shared task: the script gives the first bot the task (world creates it), the first invites the
    // second (world asks, the second accepts), a walk completes the activity for both
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let names = ["Shrbota", "Shrbotb"];
        for (i, n) in names.iter().enumerate() {
            let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
            maker
                .login(&format!("shruser{i}"), "shrpass")
                .await
                .expect("login");
            maker
                .create_character(&CharSpec {
                    name: (*n).into(),
                    race: { combo.Race },
                    class: { combo.Class },
                    deity: { combo.Deity },
                    start_zone: zid,
                    gender: 0,
                    stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
                })
                .await
                .expect("create a shared task member");
            drop(maker);
        }
        let mut bots = vec![];
        for (i, n) in names.iter().enumerate() {
            let mut bot = Bot::connect(cfg.clone()).await.expect("connect");
            bot.login(&format!("shruser{i}"), "shrpass")
                .await
                .expect("login");
            bot.enter_world(n).await.expect("enter world");
            bots.push(bot);
        }
        // zoned in for good (the zone drops chat sent while the client is still connecting)
        eq_bot::time::sleep(Duration::from_secs(4)).await;
        let count = |sql: String| {
            let pool = pool.clone();
            async move {
                let mut c = pool.get_conn().await.unwrap();
                c.query_first::<u32, _>(sql).await.unwrap().unwrap_or(0)
            }
        };
        let members = format!("SELECT COUNT(*) FROM {prefix}shared_task_members");

        // both stand outside the explore area of the task (it begins 8 units east of the start point)
        let area_min_x: f32 = {
            let mut c = pool.get_conn().await.unwrap();
            c.query_first(format!(
                "SELECT min_x FROM {prefix}task_activities WHERE taskid = 9001"
            ))
            .await
            .unwrap()
            .unwrap()
        };
        for b in &bots {
            let x = b.with_model(|m| m.me.x);
            assert!(
                x < area_min_x,
                "a shared task bot at x {x} is outside the explore area (from x {area_min_x})"
            );
        }
        // the script assigns the task to the first bot: world creates it with that one member
        let since = bots[0].op_count(ops::OP_SharedTaskMemberList);
        bots[0].say("sharedtask");
        assert!(
            bots[0]
                .wait_op(ops::OP_SharedTaskMemberList, since, Duration::from_secs(10))
                .await,
            "the first bot gets the member list of its new shared task"
        );
        assert_eq!(count(members.clone()).await, 1, "one member");
        let shared_id: u32 = count(format!("SELECT id FROM {prefix}shared_tasks")).await;
        assert_ne!(shared_id, 0, "a shared task row");

        // the first bot asks for the second (field1, field2, player_name[64])
        let invited = bots[1].op_count(ops::OP_SharedTaskInvite);
        let mut add = vec![0u8; 72];
        add[8..8 + names[1].len()].copy_from_slice(names[1].as_bytes());
        bots[0].send_raw(ops::OP_SharedTaskAddPlayer, add);
        let got = bots[1]
            .wait_op(ops::OP_SharedTaskInvite, invited, Duration::from_secs(10))
            .await;
        assert!(
            got,
            "the second bot is invited (the leader was told string ids {:?}, texts {:?})",
            bots[0].with_model(|m| m.messages.clone()),
            bots[0].with_model(|m| m.texts.clone())
        );
        // it accepts (unknown00, invite_id, accepted + 3 bytes padding)
        let joined = bots[1].op_count(ops::OP_SharedTaskMemberList);
        let mut resp = vec![0u8; 12];
        resp[4..8].copy_from_slice(&shared_id.to_le_bytes());
        resp[8] = 1;
        bots[1].send_raw(ops::OP_SharedTaskInviteResponse, resp);
        assert!(
            bots[1]
                .wait_op(
                    ops::OP_SharedTaskMemberList,
                    joined,
                    Duration::from_secs(10)
                )
                .await,
            "the second bot gets the member list"
        );
        assert_eq!(count(members.clone()).await, 2, "two members");

        // the script makes a dynamic zone for the task (CreateTaskDynamicZone: world keeps the row) and the second
        // member goes into it; there the script reads the task of the dynamic zone
        bots[0].say("taskdz");
        let tdz = format!("SELECT COUNT(*) FROM {prefix}shared_task_dynamic_zones");
        for _ in 0..40 {
            if count(tdz.clone()).await == 1 {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(250)).await;
        }
        assert_eq!(count(tdz).await, 1, "a dynamic zone of the shared task");
        bots[1].say("enter");
        bots[1]
            .wait_until(
                |m| m.me.instance != 0 && m.zoned_in(),
                Duration::from_secs(120),
            )
            .await
            .expect("the second member zoned into the task's instance");
        eq_bot::time::sleep(Duration::from_secs(4)).await;
        bots[1].say("taskinfo");
        bots[1]
            .wait_until(
                |m| m.texts.iter().any(|t| t == "taskinfo 9001"),
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "no \"taskinfo 9001\" ({:?})",
                    bots[1].with_model(|m| m.texts.clone())
                )
            });

        // a walk completes the explore activity: both are told, world records the completion
        let done_a = bots[0].op_count(ops::OP_TaskActivityComplete);
        let done_b = bots[1].op_count(ops::OP_TaskActivityComplete);
        let (x, y, z) = bots[0].with_model(|m| (m.me.x, m.me.y, m.me.z));
        bots[0].move_to(x + 15.0, y + 15.0, z);
        assert!(
            bots[0]
                .wait_op(
                    ops::OP_TaskActivityComplete,
                    done_a,
                    Duration::from_secs(15)
                )
                .await,
            "the walker is told the activity is complete"
        );
        assert!(
            bots[1]
                .wait_op(
                    ops::OP_TaskActivityComplete,
                    done_b,
                    Duration::from_secs(15)
                )
                .await,
            "the other member is told too (world sends the update to every member)"
        );
        // world sends the packet first and writes the rows after it, here and below: wait for the rows
        let settled = async |sql: String, want: u32| {
            for _ in 0..40 {
                if count(sql.clone()).await == want {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(250)).await;
            }
            count(sql).await
        };
        assert_eq!(
            settled(
                format!(
                    "SELECT COUNT(*) FROM {prefix}completed_shared_task_members WHERE shared_task_id = {shared_id}"
                ),
                2
            )
            .await,
            2,
            "world recorded the completion with both members"
        );
        // leaving: the second bot quits, only the first is left
        let quit = bots[1].op_count(ops::OP_CancelTask);
        bots[1].send_raw(ops::OP_SharedTaskQuit, vec![0u8; 12]);
        assert!(
            bots[1]
                .wait_op(ops::OP_CancelTask, quit, Duration::from_secs(10))
                .await,
            "the quitter task window is cleared"
        );
        assert_eq!(settled(members, 1).await, 1, "one member is left");
        // the script of the one still inside the dynamic zone ends the task of that zone: world ends the shared task
        let cancelled = bots[0].op_count(ops::OP_CancelTask);
        bots[1].say("enddz");
        assert!(
            bots[0]
                .wait_op(ops::OP_CancelTask, cancelled, Duration::from_secs(15))
                .await,
            "the member left is told the task is over"
        );
        assert_eq!(
            settled(format!("SELECT COUNT(*) FROM {prefix}shared_tasks"), 0).await,
            0,
            "the shared task is gone"
        );
    }

    // ---- a player trade: two bots swap an item and coin (OP_TradeRequest and its ack, items from the
    // cursor into the trade slots, OP_MoveCoin, OP_TradeAcceptClick on both sides); then a second
    // trade is cancelled with coin in the window. Items and coin are counted in the database
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let names = ["Tradbota", "Tradbotb"];
        let items: Vec<u32> = c
            .query(
                "SELECT id FROM items WHERE nodrop = 1 AND loregroup = 0 AND norent = 1 AND stackable = 0 AND itemclass = 0 AND size <= 3 AND attuneable = 0 ORDER BY id LIMIT 2",
            )
            .await
            .unwrap();
        assert_eq!(items.len(), 2, "two plain tradeable items in the database");
        // the zone reads the scratch item table: it gets these two
        c.query_drop(format!(
            "INSERT IGNORE INTO {prefix}items SELECT * FROM items WHERE id IN ({}, {})",
            items[0], items[1]
        ))
        .await
        .unwrap();
        let mut cids = vec![];
        for (i, n) in names.iter().enumerate() {
            let mut maker = Bot::connect(cfg.clone()).await.expect("connect");
            maker
                .login(&format!("tradeuser{i}"), "tradepass")
                .await
                .expect("login");
            maker
                .create_character(&CharSpec {
                    name: (*n).into(),
                    race: { combo.Race },
                    class: { combo.Class },
                    deity: { combo.Deity },
                    start_zone: zid,
                    gender: 0,
                    stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
                })
                .await
                .expect("create a trader");
            drop(maker);
            let cid: u32 = c
                .query_first(format!(
                    "SELECT id FROM {prefix}character_data WHERE name = '{n}'"
                ))
                .await
                .unwrap()
                .unwrap();
            // the first bot has item 0 and 10 platinum, the second item 1 and 5 gold
            let (plat, gold) = if i == 0 { (10, 0) } else { (0, 5) };
            for stmt in [
                format!("DELETE FROM {prefix}inventory WHERE character_id = {cid}"),
                format!(
                    "INSERT INTO {prefix}inventory (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({cid}, 23, {}, 1, '', 0)",
                    items[i]
                ),
                format!("DELETE FROM {prefix}character_currency WHERE id = {cid}"),
                format!(
                    "INSERT INTO {prefix}character_currency (id, platinum, gold, silver, copper, platinum_bank, gold_bank, silver_bank, copper_bank, platinum_cursor, gold_cursor, silver_cursor, copper_cursor) VALUES ({cid}, {plat}, {gold}, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)"
                ),
            ] {
                c.query_drop(stmt).await.unwrap();
            }
            cids.push(cid);
        }
        let mut bots = vec![];
        for (i, n) in names.iter().enumerate() {
            let mut bot = Bot::connect(cfg.clone()).await.expect("connect");
            bot.login(&format!("tradeuser{i}"), "tradepass")
                .await
                .expect("login");
            bot.enter_world(n).await.expect("enter world");
            bots.push(bot);
        }
        let ids: Vec<u32> = bots
            .iter()
            .map(|b| u32::from(b.with_model(|m| m.me.id)))
            .collect();
        for (i, bot) in bots.iter().enumerate() {
            let other = ids[1 - i] as u16;
            bot.wait_until(|m| m.spawns.contains_key(&other), Duration::from_secs(10))
                .await
                .expect("the other trader is in sight");
        }
        let rows = |cid: u32| {
            let q = format!(
                "SELECT slot_id, item_id FROM {prefix}inventory WHERE character_id = {cid} ORDER BY slot_id"
            );
            let pool = pool.clone();
            async move {
                let mut conn = pool.get_conn().await.unwrap();
                conn.query::<(i32, u32), _>(q).await.unwrap()
            }
        };
        let purse = |cid: u32| {
            let q =
                format!("SELECT platinum, gold FROM {prefix}character_currency WHERE id = {cid}");
            let pool = pool.clone();
            async move {
                let mut conn = pool.get_conn().await.unwrap();
                conn.query_first::<(u32, u32), _>(q).await.unwrap().unwrap()
            }
        };
        // the zone saves behind the packets: wait for the rows
        macro_rules! until_db {
            ($what:expr, $cond:expr) => {{
                let t0 = eq_clock::real::now();
                while !$cond {
                    assert!(t0.elapsed() < Duration::from_secs(10), "timeout: {}", $what);
                    eq_bot::time::sleep(Duration::from_millis(100)).await;
                }
            }};
        }

        // the first asks, the second agrees
        let o0 = bots[1].op_count(ops::OP_TradeRequest);
        bots[0].trade_request(ids[1]);
        assert!(
            bots[1]
                .wait_op(ops::OP_TradeRequest, o0, Duration::from_secs(5))
                .await,
            "the second is asked to trade"
        );
        let o0 = bots[0].op_count(ops::OP_TradeRequestAck);
        bots[1].trade_request_ack(ids[0]);
        assert!(
            bots[0]
                .wait_op(ops::OP_TradeRequestAck, o0, Duration::from_secs(5))
                .await,
            "the first is told the second agreed"
        );
        // the first: the item and 4 platinum; the second: the item and 3 gold
        let (c0, c1) = (
            bots[1].op_count(ops::OP_TradeCoins),
            bots[0].op_count(ops::OP_TradeCoins),
        );
        bots[0].move_item_slot(23, 33, 0);
        bots[0].move_item_slot(33, 3000, 0);
        bots[0].move_coin(1, 3, 3, 4);
        bots[1].move_item_slot(23, 33, 0);
        bots[1].move_item_slot(33, 3000, 0);
        bots[1].move_coin(1, 3, 2, 3);
        assert!(
            bots[1]
                .wait_op(ops::OP_TradeCoins, c0, Duration::from_secs(5))
                .await
                && bots[0]
                    .wait_op(ops::OP_TradeCoins, c1, Duration::from_secs(5))
                    .await,
            "each side is told of the other's coin"
        );
        // the second sees the first's accept; nothing moves until it accepts too
        let f0 = bots[0].op_count(ops::OP_FinishTrade);
        let f1 = bots[1].op_count(ops::OP_FinishTrade);
        let a0 = bots[1].op_count(ops::OP_TradeAcceptClick);
        bots[0].trade_accept(ids[1]);
        assert!(
            bots[1]
                .wait_op(ops::OP_TradeAcceptClick, a0, Duration::from_secs(5))
                .await,
            "the second is shown the first's accept"
        );
        assert_eq!(bots[1].op_count(ops::OP_FinishTrade), f1, "not done yet");
        bots[1].trade_accept(ids[0]);
        assert!(
            bots[0]
                .wait_op(ops::OP_FinishTrade, f0, Duration::from_secs(5))
                .await
                && bots[1]
                    .wait_op(ops::OP_FinishTrade, f1, Duration::from_secs(5))
                    .await,
            "both are told the trade is finished"
        );
        until_db!(
            "items swapped",
            rows(cids[0]).await == vec![(23, items[1])]
                && rows(cids[1]).await == vec![(23, items[0])]
        );
        until_db!(
            "coin swapped",
            purse(cids[0]).await == (6, 3) && purse(cids[1]).await == (4, 2)
        );

        // a second trade: the second asks, the first agrees, the second puts 2 platinum in and the
        // first cancels: the platinum is back
        let o0 = bots[0].op_count(ops::OP_TradeRequest);
        bots[1].trade_request(ids[0]);
        assert!(
            bots[0]
                .wait_op(ops::OP_TradeRequest, o0, Duration::from_secs(5))
                .await
        );
        let o0 = bots[1].op_count(ops::OP_TradeRequestAck);
        bots[0].trade_request_ack(ids[1]);
        assert!(
            bots[1]
                .wait_op(ops::OP_TradeRequestAck, o0, Duration::from_secs(5))
                .await
        );
        bots[1].move_coin(1, 3, 3, 2);
        until_db!("coin in the window", purse(cids[1]).await == (2, 2));
        let k0 = bots[1].op_count(ops::OP_CancelTrade);
        bots[0].trade_cancel(ids[1]);
        assert!(
            bots[1]
                .wait_op(ops::OP_CancelTrade, k0, Duration::from_secs(5))
                .await,
            "the second is told the trade is cancelled"
        );
        until_db!(
            "coin back",
            purse(cids[1]).await == (4, 2) && purse(cids[0]).await == (6, 3)
        );
        assert_eq!(rows(cids[0]).await, vec![(23, items[1])]);
        assert_eq!(rows(cids[1]).await, vec![(23, items[0])]);
        for bot in &bots {
            bot.camp(Duration::from_millis(500)).await.expect("camp");
        }
    }

    // ---- hot reload of a script: a GM bot is in the zone while player.lua is edited; the file watcher
    // picks the edit up, then `#reload quests` does the same on request, with nobody disconnected
    {
        let mut cfg = Config::new(world_udp);
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
        cfg.timeout = Duration::from_secs(20);
        let mut gm = Bot::connect(cfg).await.expect("connect");
        gm.login("gmuser", "gmpass").await.expect("login");
        gm.enter_world("Gmbot").await.expect("enter world");
        let player = qdir.join("quests").join(&short).join("player.lua");
        let script = |v: &str| {
            format!(
                "function event_say(e) if e.message == \"version\" then e.self:Message(15, \"script {v}\") elseif e.message == \"rule\" then e.self:Message(15, \"rule \" .. eq.get_rule(\"Range:Say\")) end end"
            )
        };
        eq_bot::scenario::gm_say(&gm, "version", "script v1")
            .await
            .expect("the script answers");
        eq_clock::real::sleep(Duration::from_millis(1500)).await; // the watcher polls in real time
        std::fs::write(&player, script("v2")).unwrap();
        eq_clock::real::sleep(Duration::from_millis(2500)).await;
        eq_bot::scenario::gm_say(&gm, "version", "script v2")
            .await
            .expect("the watcher reloaded the edited script");
        std::fs::write(&player, script("v3")).unwrap();
        eq_bot::scenario::gm_say(&gm, "#reload quests", "Quests reloaded")
            .await
            .expect("#reload quests");
        eq_bot::scenario::gm_say(&gm, "version", "script v3")
            .await
            .expect("#reload quests loaded the new script");
        // a rule changed in the database applies after `#reload rules`, to the zone and to the scripts
        c.query_drop(format!(
            "REPLACE INTO {prefix}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Range:Say', '123')"
        ))
        .await
        .unwrap();
        eq_bot::scenario::gm_say(&gm, "#reload rules", "Rules reloaded")
            .await
            .expect("#reload rules");
        eq_bot::scenario::gm_say(&gm, "rule", "rule 123")
            .await
            .expect("the script sees the new rule");
        eq_bot::scenario::gm_say(&gm, "#reload status", "Content generation")
            .await
            .expect("#reload status");
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    }

    let _ = std::fs::remove_dir_all(&qdir);
    // the servers are gone before the caller drops the tables
    world_task.abort();
    let _ = eq_clock::real::timeout(Duration::from_secs(10), world_task).await;
    let _ = stop.send(());
    let _ = tokio::task::spawn_blocking(move || {
        let until = eq_clock::real::now() + Duration::from_secs(10);
        for t in [zone_thread, zone_thread2, zone_thread3] {
            while !t.is_finished() && eq_clock::real::now() < until {
                eq_clock::real::thread_sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    })
    .await;
    eq_bot::time::assert_kept_up();
}
