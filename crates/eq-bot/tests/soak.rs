//! Multi-bot soak test for WP-BOT5: scale and soak testing with many bots.
//!
//! Runs against the Rust stack started in-process on loopback test ports (never live ports);
//! writes only to `zz_rustzone_soak<pid>_*` scratch tables; drops all scratch tables on exit.
//!
//! Run 5 bots x 2 min (CI short):
//!   cargo test -p eq-bot --test soak -- --ignored test_soak_5_bots_2_min --nocapture
//!
//! Run manual soak (25 bots x 10 min):
//!   cargo test -p eq-bot --test soak -- --ignored test_soak_25_bots_10_min --nocapture
//!
//! Run manual soak (50 bots x 10 min):
//!   cargo test -p eq-bot --test soak -- --ignored test_soak_50_bots_10_min --nocapture

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use eq_bot::soak::{MultiBotRunner, ServerLogCollector, SoakConfig, SoakReport};
use mysql_async::prelude::Queryable;
use rust_world::config::Config as WorldConfig;
use rust_world::db::Db as WorldDb;
use rust_world::rules::Rules;
use rust_world::{World, world};
use tokio::net::{TcpListener, UdpSocket};

const KEY: &str = "soaktestkey";
const FORBIDDEN_PORTS: &[u16] = &[5998, 5999, 6000, 7778, 9000, 9001, 9500, 15900];

fn is_forbidden(port: u16) -> bool {
    FORBIDDEN_PORTS.contains(&port) || (7000..=7100).contains(&port)
}

fn safe_free_udp() -> u16 {
    loop {
        // a std socket: tokio refuses a blocking one on Unix, and only the port is wanted
        let p = std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        if !is_forbidden(p) {
            return p;
        }
    }
}

fn safe_free_udp_range(count: u16) -> u16 {
    // Below the OS ephemeral range (Windows 49152+), so later `bind(:0)` calls (world UDP, bots)
    // cannot land inside the zone port range and make a zone fail to bind.
    let mut next = 20000 + (std::process::id() as u16 % 200) * 100;
    'outer: loop {
        let base = next;
        next = if next > 40000 {
            20000
        } else {
            next + count + 1
        };
        let mut sockets = Vec::with_capacity(count as usize);
        for offset in 0..count {
            let p = base.wrapping_add(offset);
            if is_forbidden(p) || p < 1024 {
                continue 'outer;
            }
            match std::net::UdpSocket::bind(format!("127.0.0.1:{p}")) {
                Ok(s) => sockets.push(s),
                Err(_) => continue 'outer,
            }
        }
        return base;
    }
}

fn safe_free_tcp() -> u16 {
    loop {
        let p = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        if !is_forbidden(p) {
            return p;
        }
    }
}

const FULL_TABLES: &[&str] = &[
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
    "npc_faction",
    "faction_list",
    "faction_list_mod",
    "faction_base_data",
    "faction_association",
    "npc_faction_entries",
    "faction_values",
    "aa_ability",
    "aa_rank_effects",
    "aa_rank_prereqs",
    "aa_ranks",
    "alternate_currency",
    "eqtime",
    "forage",
    "horses",
    "items_evolving_details",
    "launcher",
    "launcher_zones",
    "pets",
    "pets_beastlord_data",
    "pets_equipmentset",
    "pets_equipmentset_entries",
    "player_titlesets",
    "tasks",
    "task_activities",
    "tasksets",
    "tradeskill_recipe",
    "tradeskill_recipe_entries",
    "tributes",
    "titles",
    // Zone::LoadLevelEXPMods: read at zone boot with Zone:LevelBasedEXPMods (on in the PEQ rule set)
    "level_exp_mods",
];

const EMPTY_TABLES: &[&str] = &[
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
    "character_buffs",
    "character_tribute",
    "character_alternate_abilities",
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
    "character_pet_info",
    "character_pet_buffs",
    "account_ip",
    "account_alt_currency",
    "group_id",
    "group_leaders",
    "instance_list",
    "instance_list_player",
    "character_instance_safereturns",
    "player_event_log_settings",
    "npc_types_tint",
    // read at zone boot and for a world container; empty here
    "npc_emotes",
    "spawn2_disabled",
    "spawn_conditions",
    "spawn_condition_values",
    "spawn_events",
    "respawn_times",
    "login_accounts",
    "login_world_servers",
    "login_server_admins",
    "login_api_tokens",
    "spawn2",
    "spawngroup",
    "spawnentry",
    "npc_types",
    "grid",
    "grid_entries",
    "items",
    "spells_new",
    "merchantlist",
    "merchantlist_temp",
    "loottable",
    "loottable_entries",
    "lootdrop",
    "lootdrop_entries",
    "adventure_stats",
    "banned_ips",
    "buyer_buy_lines",
    "buyer_trade_items",
    "char_recipe_list",
    "character_aa_disabled",
    "character_activities",
    "character_alt_currency",
    "character_auras",
    "character_corpses",
    "character_disciplines",
    "character_dynamic_aa_timers",
    "character_enabledtasks",
    "character_exp_modifiers",
    "character_expedition_lockouts",
    "character_inspect_messages",
    "character_parcels",
    "character_parcels_containers",
    "character_peqzone_flags",
    "character_pet_command_states",
    "character_pet_inventory",
    "character_stats_record",
    "character_task_timers",
    "character_tasks",
    "completed_tasks",
    "dynamic_zone_members",
    "dynamic_zones",
    "friends",
    "gm_ips",
    "ip_exemptions",
    "keyring",
    // Client::ReadBook
    "books",
    "object_contents",
    "petitions",
    "player_event_logs",
    "quest_globals",
    "raid_details",
    "raid_leaders",
    "raid_members",
    "reports",
    "saylink",
    "shared_tasks",
    "shared_task_members",
    "shared_task_activity_state",
    "shared_task_dynamic_zones",
    "completed_shared_tasks",
    "completed_shared_task_members",
    "adventure_members",
    "adventure_template_entry_flavor",
    "traps",
    "discovered_items",
    "server_scheduled_events",
    "ldon_trap_templates",
    "ldon_trap_entries",
    "global_loot",
    "dynamic_zone_lockouts",
    "timers",
    "zone_state_spawns",
    "guild_ranks",
    "guild_permissions",
    "guild_bank",
    "guild_relations",
];

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

async fn wait_for(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>, needle: &str, secs: u64) {
    let end = eq_clock::real::now() + Duration::from_secs(secs);
    while let Ok(Some(l)) = eq_clock::real::timeout_at(end, rx.recv()).await {
        if l.contains(needle) {
            return;
        }
    }
    panic!("login server never logged {needle:?}");
}

fn login_binary() -> PathBuf {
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

const NOT_IN_PEQ: &[&str] = &[
    "account_alt_currency",
    "character_aa_disabled",
    "character_dynamic_aa_timers",
    "character_pet_command_states",
];

async fn seed_soak_db(pool: &mysql_async::Pool, prefix: &str) {
    let mut c = pool.get_conn().await.unwrap();

    // 1. Drop and create scratch tables
    for t in FULL_TABLES.iter().chain(EMPTY_TABLES) {
        // world names these four (its dead account currency functions and its character delete list),
        // but upstream 1d9cb5c and the PEQ dump do not have them: copied only where the database does
        if NOT_IN_PEQ.contains(t) {
            let there: Option<String> = c
                .query_first(format!("SHOW TABLES LIKE '{t}'"))
                .await
                .unwrap();
            if there.is_none() {
                continue;
            }
        }
        let z = format!("{prefix}{t}");
        c.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .unwrap();
        c.query_drop(format!("CREATE TABLE {z} LIKE {t}"))
            .await
            .unwrap();
    }
    for t in FULL_TABLES {
        c.query_drop(format!("INSERT INTO {prefix}{t} SELECT * FROM {t}"))
            .await
            .unwrap();
    }

    // a database before upstream's 9326-9328 migrations lacks this column and the parcel reads fail on it
    for t in ["character_parcels", "character_parcels_containers"] {
        c.query_drop(format!(
            "ALTER TABLE {prefix}{t} ADD COLUMN IF NOT EXISTS evolve_amount bigint(20) NOT NULL DEFAULT 0"
        ))
        .await
        .unwrap();
    }

    // 2. Configure zones (qeynos2 = 2, qeynos = 1)
    let z_zone = format!("{prefix}zone");
    let _ = c
        .query_drop(format!(
            "UPDATE {z_zone} SET cancombat = 1, ruleset = 0, zone_exp_multiplier = 1 WHERE zoneidnumber IN (1, 2)"
        ))
        .await;

    // 3. Configure zone points between qeynos2 and qeynos
    let z_zp = format!("{prefix}zone_points");
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_zp} (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) VALUES \
             ('qeynos2', 1, 0, 0, 0, 0, 1, 10, 10, 3, 0, 4294967295), \
             ('qeynos', 1, 0, 0, 0, 0, 2, 10, 10, 3, 0, 4294967295)"
        ))
        .await;

    // 4. Test items
    let z_items = format!("{prefix}items");
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_items} (id, Name, idfile, price, nodrop, norent, size) VALUES \
             (1000, 'Soak Test Potion', 'IT63', 10, 1, 0, 1), \
             (1001, 'Soak Test Token', 'IT63', 50, 1, 0, 1), \
             (22292, 'Copper Coin', 'IT63', 1, 0, 0, 1)"
        ))
        .await;

    // 4b. Traps of the start zone: an alarm and a small damage trap whose radius covers the bots' walk, so
    // they trigger over and over (respawn 15 s)
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}traps (id, zone, version, x, y, z, chance, maxzdiff, radius, effect, effectvalue, effectvalue2, message, skill, level, respawn_time, respawn_var, triggered_number, `group`, despawn_when_triggered, undetectable) VALUES \
             (1900001, 'qeynos', 0, 0, 0, 0, 100, 1000, 2000, 1, 100, 0, '', 0, 0, 15, 0, 0, 0, 0, 0), \
             (1900002, 'qeynos', 0, 0, 0, 0, 100, 1000, 2000, 4, 1, 1, 'A soak trap stings.', 0, 0, 15, 0, 0, 0, 0, 0)"
        ))
        .await;

    // 5. Merchant list
    let z_ml = format!("{prefix}merchantlist");
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_ml} (merchantid, slot, item, faction_required, level_required, alt_currency_cost, classes_required) VALUES \
             (1900001, 1, 1000, 0, 0, 0, 65535), (1900001, 2, 1900102, 0, 0, 0, 65535), (1900001, 3, 1900103, 0, 0, 0, 65535)"
        ))
        .await;

    // 6. Loot tables
    let z_lt = format!("{prefix}loottable");
    let z_lte = format!("{prefix}loottable_entries");
    let z_ld = format!("{prefix}lootdrop");
    let z_lde = format!("{prefix}lootdrop_entries");
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_lt} (id, name, mincash, maxcash, avgcoin) VALUES (1900001, 'soak table', 100, 500, 200)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_lte} (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (1900001, 1900001, 1, 1, 1, 100)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_ld} (id, name) VALUES (1900001, 'soak drop')"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_lde} (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (1900001, 1001, 1, 0, 100, 1)"
        ))
        .await;

    // The merchant, the skeletons and the rest of what this seed places stand within 30 units of the
    // zone's origin, so new characters start there. In the PEQ dump a human cleric starts 680 units
    // away (start_zones: -677, -75): the bot spent most of the 20 s of the combat step walking, and on
    // a slower machine the skeleton was not dead in time.
    c.query_drop(format!(
        "UPDATE {prefix}start_zones SET x = 0, y = 0, z = 3 WHERE zone_id = 2"
    ))
    .await
    .unwrap();

    // 7. NPC types
    let z_npc = format!("{prefix}npc_types");
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_npc} (id, name, level, race, class, hp, gender, bodytype, merchant_id, loottable_id) VALUES \
             (1900001, 'Merchant_Soak', 50, 1, 41, 10000, 0, 1, 1900001, 0), \
             (1900002, 'a_decaying_skeleton', 1, 60, 1, 4, 2, 1, 0, 1900001)"
        ))
        .await;

    // 8. Spawngroups and Spawnentries
    let z_sg = format!("{prefix}spawngroup");
    let z_se = format!("{prefix}spawnentry");
    let z_s2 = format!("{prefix}spawn2");

    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_sg} (id, name) VALUES (1900001, 'Merchant soak group')"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_se} (spawngroupID, npcID, chance) VALUES (1900001, 1900001, 100)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_s2} (id, spawngroupID, zone, x, y, z, heading, respawntime, variance) VALUES \
             (1900001, 1900001, 'qeynos2', 0.0, 10.0, 3.0, 0.0, 60, 0)"
        ))
        .await;

    // Multiple skeleton spawns with 3s respawn time
    for i in 2..=20 {
        let sg_id = 1900000 + i;
        let x = ((i % 5) as f32) * 5.0 + 5.0;
        let y = ((i / 5) as f32) * 5.0 + 5.0;
        let _ = c
            .query_drop(format!(
                "INSERT INTO {z_sg} (id, name) VALUES ({sg_id}, 'Skeleton soak group {i}')"
            ))
            .await;
        let _ = c
            .query_drop(format!(
                "INSERT INTO {z_se} (spawngroupID, npcID, chance) VALUES ({sg_id}, 1900002, 100)"
            ))
            .await;
        let _ = c
            .query_drop(format!(
                "INSERT INTO {z_s2} (id, spawngroupID, zone, x, y, z, heading, respawntime, variance) VALUES \
                 ({sg_id}, {sg_id}, 'qeynos2', {x}, {y}, 3.0, 0.0, 3, 0)"
            ))
            .await;
    }

    // 9. Spells (Spell 1 = Minor Healing)
    let z_sp = format!("{prefix}spells_new");
    let blank = ",254".repeat(11);
    let classes_all = (1..=16)
        .map(|i| format!(",classes{i}=1"))
        .collect::<String>();
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_sp} (id, name, player_1, `range`, cast_time, recovery_time, recast_time, mana, goodEffect, targettype, buffdurationformula, buffduration, skill, resisttype, effectid1, effect_base_value1, formula1, effectid2, effectid3, effectid4, effectid5, effectid6, effectid7, effectid8, effectid9, effectid10, effectid11, effectid12) VALUES \
             (1, 'Minor Healing', 'PLAYER_1', 50, 100, 0, 0, 1, 1, 6, 0, 0, 24, 0, 0, 12, 100{blank})"
        ))
        .await;
    let _ = c
        .query_drop(format!("UPDATE {z_sp} SET id=1 {classes_all} WHERE id=1"))
        .await;

    // 10. Guild, task, pet, tradeskill and door data so the later loop steps run real code
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}guilds (id, name, leader, minstatus, motd, tribute, motd_setter, channel, url, favor) VALUES \
             (9001, 'Soak Guild', 0, 0, '', 0, '', '', '', 0)"
        ))
        .await;
    // guild ids from 50000 up are ignored by the guild loader, a member needs a rank from 1 to 8
    // and the guild needs permission rows (perm 19: see guild chat, 20: speak in it)
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}guild_permissions (perm_id, guild_id, permission) VALUES (19, 9001, 255), (20, 9001, 255)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}tasks (id, type, duration, duration_code, title, description, reward_text, reward_id_list, cash_reward, exp_reward, reward_method, min_level, max_level, repeatable, enabled) \
             VALUES ({}, 0, 0, 0, 'Soak task', 'Kill a skeleton', 'Soak reward', '', 0, 0, 0, 0, 100, 1, 1)",
            eq_bot::soak::SOAK_TASK_ID
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}task_activities (taskid, activityid, req_activity_id, step, activitytype, target_name, goalmethod, goalcount, npc_match_list, item_id_list, optional) \
             VALUES ({}, 0, -1, 0, 2, 'skeleton', 0, 1, '1900002', '', 0)",
            eq_bot::soak::SOAK_TASK_ID
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}pets (type, petpower, npcID, temp, petcontrol, petnaming, monsterflag, equipmentset) \
             VALUES ('SoakPet', 0, 1900002, 0, 2, 0, 0, -1)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_sp} (id, name, player_1, teleport_zone, `range`, cast_time, recovery_time, recast_time, mana, goodEffect, targettype, buffdurationformula, buffduration, skill, resisttype, effectid1, effect_base_value1, formula1, effectid2, effectid3, effectid4, effectid5, effectid6, effectid7, effectid8, effectid9, effectid10, effectid11, effectid12) VALUES \
             ({}, 'Soak Pet', 'PLAYER_1', 'SoakPet', 50, 100, 0, 0, 0, 1, 6, 0, 0, 24, 0, 33, 1, 100{blank})",
            eq_bot::soak::SOAK_PET_SPELL_ID
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "UPDATE {z_sp} SET id=id {classes_all} WHERE id={}",
            eq_bot::soak::SOAK_PET_SPELL_ID
        ))
        .await;
    // a self buff: armor class for a while, free to cast
    let _ = c
        .query_drop(format!(
            "INSERT INTO {z_sp} (id, name, player_1, `range`, cast_time, recovery_time, recast_time, mana, goodEffect, targettype, buffdurationformula, buffduration, skill, resisttype, effectid1, effect_base_value1, formula1, effectid2, effectid3, effectid4, effectid5, effectid6, effectid7, effectid8, effectid9, effectid10, effectid11, effectid12) VALUES              ({}, 'Soak Buff', 'PLAYER_1', 50, 100, 0, 0, 0, 1, 6, 3, 100, 24, 0, 1, 10, 100{blank})",
            eq_bot::soak::SOAK_BUFF_SPELL_ID
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "UPDATE {z_sp} SET id=id {classes_all} WHERE id={}",
            eq_bot::soak::SOAK_BUFF_SPELL_ID
        ))
        .await;
    // a baker's oven (bag type 15) with flour and water, and one recipe for them
    for (id, name, cols, vals) in [
        (
            1900101,
            "Soak Oven",
            "itemclass, bagslots, bagtype, bagsize, size",
            "1, 10, 15, 4, 3",
        ),
        (
            1900102,
            "Soak Flour",
            "size, stackable, stacksize, price",
            "1, 1, 20, 1",
        ),
        (
            1900103,
            "Soak Water",
            "size, stackable, stacksize, price",
            "1, 1, 20, 1",
        ),
        (1900104, "Soak Bread", "size", "1"),
        (1900105, "Soak Doughball", "size", "1"),
    ] {
        let _ = c
            .query_drop(format!(
                "INSERT INTO {z_items} (id, Name, idfile, nodrop, norent, {cols}) VALUES ({id}, '{name}', 'IT63', 1, 1, {vals})"
            ))
            .await;
    }
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES (1900001, 'Soak Bread', 60, 0, 30, 1)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES \
             (1900001, 15, 0, 0, 0, 0, 1), (1900001, 1900101, 0, 0, 0, 0, 1), (1900001, 1900104, 1, 0, 0, 0, 0), (1900001, 1900105, 0, 1, 0, 0, 0), \
             (1900001, 1900102, 0, 0, 1, 0, 0), (1900001, 1900103, 0, 0, 1, 0, 0)"
        ))
        .await;
    // forges (world container, object type 17) near the merchant and a recipe for them: the same ingredients
    // as the oven's, into the same bread (two recipes of one component set: the oven's recipe names the oven's item
    // too, since upstream tells them apart by the container's item id)
    for i in 0..6 {
        let _ = c
            .query_drop(format!(
                "INSERT INTO {prefix}object (id, zoneid, version, xpos, ypos, zpos, heading, itemid, charges, objectname, type, icon, size) VALUES \
                 ({}, 2, 0, {}, 10.0, 3.0, 0, 0, 0, 'IT66_ACTORDEF', 17, 0, 100)",
                1900301 + i,
                -12.0 - 4.0 * i as f32
            ))
            .await;
    }
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}tradeskill_recipe (id, name, tradeskill, skillneeded, trivial, enabled) VALUES (1900002, 'Soak Forge Bread', 63, 0, 30, 1)"
        ))
        .await;
    let _ = c
        .query_drop(format!(
            "INSERT INTO {prefix}tradeskill_recipe_entries (recipe_id, item_id, successcount, failcount, componentcount, salvagecount, iscontainer) VALUES \
             (1900002, 17, 0, 0, 0, 0, 1), (1900002, 1900104, 1, 0, 0, 0, 0), (1900002, 1900105, 0, 1, 0, 0, 0), \
             (1900002, 1900102, 0, 0, 1, 0, 0), (1900002, 1900103, 0, 0, 1, 0, 0)"
        ))
        .await;
    // doors that only open and close, so a click never zones a bot away
    let _ = c
        .query_drop(format!(
            "UPDATE {prefix}doors SET dest_zone = 'NONE', dest_instance = 0, opentype = 5, lockpick = 0, keyitem = 0, nokeyring = 1, is_ldon_door = 0, triggerdoor = 0 WHERE zone IN ('qeynos2', 'qeynos')"
        ))
        .await;
}

/// Gives a freshly created soak character what the extra loop steps need.
fn after_create_hook(pool: mysql_async::Pool, prefix: String) -> eq_bot::soak::AfterCreate {
    std::sync::Arc::new(move |name: String| {
        let pool = pool.clone();
        let prefix = prefix.clone();
        Box::pin(async move {
            let mut c = pool.get_conn().await.unwrap();
            let row: Option<(u32, u32, u32)> = c
                .query_first(format!(
                    "SELECT id, class, level FROM {prefix}character_data WHERE name = '{name}'"
                ))
                .await
                .unwrap();
            let Some((cid, class, level)) = row else {
                return;
            };
            let pet = eq_bot::soak::SOAK_PET_SPELL_ID;
            let buff = eq_bot::soak::SOAK_BUFF_SPELL_ID;
            let q = [
                format!(
                    "INSERT IGNORE INTO {prefix}guild_members (char_id, guild_id, `rank`, tribute_enable, total_tribute, last_tribute, banker, public_note, alt, online) VALUES ({cid}, 9001, 8, 0, 0, 0, 0, '', 0, 0)"
                ),
                format!(
                    "INSERT IGNORE INTO {prefix}character_spells (id, slot_id, spell_id) VALUES ({cid}, 0, 1), ({cid}, 1, {pet}), ({cid}, 2, {buff})"
                ),
                format!(
                    "INSERT IGNORE INTO {prefix}character_memmed_spells (id, slot_id, spell_id) VALUES ({cid}, 0, 1), ({cid}, 1, {pet}), ({cid}, 2, {buff})"
                ),
                format!(
                    "INSERT INTO {prefix}character_currency (id, platinum, gold, silver, copper) VALUES ({cid}, 100, 0, 0, 0) ON DUPLICATE KEY UPDATE platinum = 100"
                ),
                format!(
                    "INSERT INTO {prefix}inventory (character_id, slot_id, item_id, charges, custom_data, guid) VALUES ({cid}, 23, 1900101, 0, '', 0)"
                ),
                format!("DELETE FROM {prefix}character_skills WHERE id = {cid} AND skill_id = 60"),
                format!(
                    "INSERT INTO {prefix}character_skills (id, skill_id, value) VALUES ({cid}, 60, 10)"
                ),
                format!(
                    "DELETE FROM {prefix}skill_caps WHERE skill_id = 60 AND class_id = {class} AND level = {level}"
                ),
                format!(
                    "INSERT INTO {prefix}skill_caps (skill_id, class_id, level, cap, class_) VALUES (60, {class}, {level}, 250, {class})"
                ),
            ];
            // The combat step gives a kill 20 s. A new level 1 character swings about five times in
            // that, and with the skills it starts with it missed about half of them and hit for 1 to 4
            // (measured on the PEQ dump): the 4 hit point skeleton survived one fight in five. The
            // weapon skills and offense (1H blunt 0, 1H slashing 1, piercing 36, hand to hand 28,
            // offense 33) start at 100 so that the step measures the server and not the dice.
            let mut q = q.to_vec();
            for skill in [0, 1, 28, 33, 36] {
                q.push(format!(
                    "DELETE FROM {prefix}character_skills WHERE id = {cid} AND skill_id = {skill}"
                ));
                q.push(format!(
                    "INSERT INTO {prefix}character_skills (id, skill_id, value) VALUES ({cid}, {skill}, 100)"
                ));
                q.push(format!(
                    "DELETE FROM {prefix}skill_caps WHERE skill_id = {skill} AND class_id = {class} AND level = {level}"
                ));
                q.push(format!(
                    "INSERT INTO {prefix}skill_caps (skill_id, class_id, level, cap, class_) VALUES ({skill}, {class}, {level}, 100, {class})"
                ));
            }
            for sql in q {
                if let Err(e) = c.query_drop(&sql).await {
                    eprintln!("soak after_create: {e} for {sql}");
                }
            }
        })
    })
}

/// Windows working set and private bytes of this process, in MB.
#[cfg(windows)]
fn process_memory_mb() -> (f64, f64) {
    #[repr(C)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_ws: usize,
        ws: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(p: isize, c: *mut Counters, cb: u32) -> i32;
    }
    // SAFETY: the struct matches PROCESS_MEMORY_COUNTERS and only this call writes into it.
    unsafe {
        let mut c: Counters = std::mem::zeroed();
        c.cb = std::mem::size_of::<Counters>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) == 0 {
            return (0.0, 0.0);
        }
        (c.ws as f64 / 1048576.0, c.pagefile as f64 / 1048576.0)
    }
}

/// The open handles of this process by kind, most first: the object type of every handle of the system table that
/// is ours, and for files what they are (a disk file, a pipe, a socket). The soak says with it whether a
/// growing handle count is sockets of bots in flight or something the server keeps.
#[cfg(windows)]
fn handle_breakdown() -> Vec<(String, u32)> {
    use std::collections::BTreeMap;
    #[repr(C)]
    struct Entry {
        object: usize,
        pid: usize,
        handle: usize,
        access: u32,
        backtrace: u16,
        type_index: u16,
        attrs: u32,
        reserved: u32,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, buf: *mut u8, len: u32, ret: *mut u32) -> i32;
        fn NtQueryObject(h: isize, class: u32, buf: *mut u8, len: u32, ret: *mut u32) -> i32;
    }
    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn getsockopt(s: usize, level: i32, name: i32, val: *mut u8, len: *mut i32) -> i32;
    }
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn GetFileType(h: isize) -> u32;
    }
    // SAFETY: the buffer is the one the call fills (SystemExtendedHandleInformation = 64); entries are
    // read inside the length it returned; a handle of this process stays valid while it is asked about
    // (a handle closed in between makes the call fail, which is skipped).
    unsafe {
        let mut buf = vec![0u8; 8 << 20];
        loop {
            let mut ret = 0u32;
            let st = NtQuerySystemInformation(64, buf.as_mut_ptr(), buf.len() as u32, &mut ret);
            if st == 0xC000_0004u32 as i32 {
                let n = (ret as usize).max(buf.len() * 2);
                buf.resize(n, 0);
                continue;
            }
            if st < 0 {
                return vec![(format!("NtQuerySystemInformation {st:#x}"), 1)];
            }
            break;
        }
        let count = usize::from_le_bytes(buf[0..8].try_into().unwrap());
        let pid = GetCurrentProcessId() as usize;
        let mut names: BTreeMap<u16, String> = BTreeMap::new();
        let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
        for i in 0..count {
            let off = 16 + i * std::mem::size_of::<Entry>();
            if off + std::mem::size_of::<Entry>() > buf.len() {
                break;
            }
            let e = &*(buf.as_ptr().add(off) as *const Entry);
            if e.pid != pid {
                continue;
            }
            let h = e.handle as isize;
            let name = names.entry(e.type_index).or_insert_with(|| {
                let mut t = vec![0u8; 1024];
                let mut r = 0u32;
                if NtQueryObject(h, 2, t.as_mut_ptr(), t.len() as u32, &mut r) < 0 {
                    return format!("type {}", e.type_index);
                }
                let len = u16::from_le_bytes([t[0], t[1]]) as usize / 2;
                let p = usize::from_le_bytes(t[8..16].try_into().unwrap()) as *const u16;
                String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
            });
            let kind = if name.as_str() == "File" {
                match GetFileType(h) {
                    1 => "File:disk".to_string(),
                    t => {
                        let (mut v, mut l) = ([0u8; 4], 4i32);
                        // SOL_SOCKET = 0xffff, SO_TYPE = 0x1008: only a socket answers
                        if getsockopt(e.handle, 0xffff, 0x1008, v.as_mut_ptr(), &mut l) == 0 {
                            "File:socket".to_string()
                        } else if t == 3 {
                            "File:pipe".to_string()
                        } else {
                            "File:other".to_string()
                        }
                    }
                }
            } else {
                name.clone()
            };
            *kinds.entry(kind).or_default() += 1;
        }
        let mut v: Vec<(String, u32)> = kinds.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    }
}

#[cfg(not(windows))]
fn handle_breakdown() -> Vec<(String, u32)> {
    vec![]
}

#[cfg(windows)]
fn process_handles() -> u32 {
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessHandleCount(p: isize, n: *mut u32) -> i32;
    }
    let mut n = 0u32;
    // SAFETY: one out parameter of the right type.
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
    n
}

#[cfg(not(windows))]
fn process_handles() -> u32 {
    std::fs::read_dir("/proc/self/fd").map_or(0, |d| d.count() as u32)
}

/// Linux: resident set and data+stack (`/proc/self/statm`, pages of 4 KiB); elsewhere 0.
#[cfg(not(windows))]
fn process_memory_mb() -> (f64, f64) {
    let Ok(s) = std::fs::read_to_string("/proc/self/statm") else {
        return (0.0, 0.0);
    };
    let f: Vec<f64> = s
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    let mb = |pages: Option<&f64>| pages.map_or(0.0, |p| p * 4096.0 / 1_048_576.0);
    (mb(f.get(1)), mb(f.get(5)))
}

/// The soak's quest scripts: a global NPC script and a player script with timers; every third
/// round one of them is syntactically broken (the old version must keep running).
fn write_soak_scripts(dir: &std::path::Path, round: u32) {
    let broken = round % 3 == 2;
    let npc = if broken {
        "function event_spawn(e) eq.set_timer('t', 1000 this is not lua".to_string()
    } else {
        format!(
            "function event_spawn(e) eq.set_timer('t', 1000) end
function event_timer(e) eq.stop_timer('t') end
function event_say(e) e.self:Say('v{round}') end
function event_death_complete(e) end"
        )
    };
    let player = format!(
        "function event_say(e) if e.message == 'soaktask' then e.self:AssignTask(1900001) else e.self:Message(15, 'v{round}') end end
function event_enter_zone(e) eq.set_timer('p', 2000) end
function event_timer(e) eq.stop_timer('p') end"
    );
    let q = dir.join("quests/global");
    let _ = std::fs::write(q.join("global_npc.lua"), npc);
    let _ = std::fs::write(q.join("global_player.lua"), player);
}

async fn run_soak_stack(num_bots: usize, duration: Duration) -> SoakReport {
    assert_eq!(
        eq_clock::speed(),
        1,
        "the soak runs at 1x: eq_bot::time::REAL_TIME_ONLY"
    );
    let dir =
        std::env::var("EQEMU_SERVER_DIR").expect("EQEMU_SERVER_DIR must be set to run soak tests");
    let opts = eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
        .expect("valid eqemu_config.json");
    // the pool as a zone process makes it (server.database.pool_* of the config); SOAK_POOL_LEGACY=1 is
    // mysql_async's own default (10..100, an idle connection above the minimum is closed at once), and
    // SOAK_POOL_MIN / SOAK_POOL_MAX / SOAK_POOL_IDLE override the config
    let mut db_cfg = rust_zone::config::Config::load(std::path::Path::new(&dir))
        .map(|c| c.db)
        .unwrap_or_default();
    let env_num = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    if let Some(v) = env_num("SOAK_POOL_MIN") {
        db_cfg.pool_min = v as usize;
    }
    if let Some(v) = env_num("SOAK_POOL_MAX") {
        db_cfg.pool_max = v as usize;
    }
    if let Some(v) = env_num("SOAK_POOL_IDLE") {
        db_cfg.pool_idle_secs = v;
    }
    let pool_opts = if std::env::var("SOAK_POOL_LEGACY").is_ok() {
        mysql_async::PoolOpts::default()
    } else {
        rust_zone::db::Db::pool_opts(&db_cfg)
    };
    eprintln!("soak pool: {pool_opts:?}");
    let pool = mysql_async::Pool::new(opts.pool_opts(pool_opts));
    let prefix = format!("zz_rustzone_soak{}_", std::process::id());

    seed_soak_db(&pool, &prefix).await;

    let log_collector = ServerLogCollector::new();

    // 1. rust-login on safe ephemeral ports
    let wcfg_ls_port = safe_free_tcp();
    let sod_port = safe_free_udp();
    let tmp = std::env::temp_dir().join(format!("eq-bot-soak-login-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();

    let ec: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/eqemu_config.json")).unwrap())
            .unwrap();
    let d = &ec["server"]["database"];
    let login_cfg = serde_json::json!({
        "database": {
            "host": d["host"],
            "port": d["port"].as_str().and_then(|p| p.parse::<u16>().ok()).unwrap_or(3306),
            "db": d["db"],
            "user": d["username"],
            "password": d["password"]
        },
        "account": {"auto_create_accounts": true},
        "worldservers": {"unregistered_allowed": true, "show_player_count": true},
        "web_api": {"enabled": false},
        "security": {"mode": 14},
        "general": {"listen_port": wcfg_ls_port, "bind_address": "127.0.0.1"},
        "client_configuration": {
            "titanium_port": safe_free_udp(),
            "sod_port": sod_port,
            "larion_port": safe_free_udp(),
            "display_expansions": true,
            "max_expansions_mask": 524287
        }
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
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let stdout = child.stdout.take().unwrap();
    // stderr is read too: a pipe nobody reads fills up (4 KB on Windows) and the login server then
    // blocks in its next write to it
    let stderr = child.stderr.take().unwrap();
    {
        let lc = log_collector.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(stderr).lines().map_while(Result::ok) {
                lc.push(format!("[login] {l}"));
            }
        });
    }
    let _login_guard = ChildGuard(child);

    let (ltx, mut lrx) = tokio::sync::mpsc::unbounded_channel();
    let lc = log_collector.clone();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            lc.push(format!("[login] {l}"));
            let _ = ltx.send(l);
        }
    });
    wait_for(&mut lrx, "[main] server started", 20).await;
    let _ = std::fs::remove_dir_all(&tmp);

    // 2. rust-world
    let zone_ports_low = safe_free_udp_range(50);
    let wdb = WorldDb::with_scratch_prefix(pool.clone(), &prefix);
    let world_json = format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Soak World","key":"{KEY}",
        "address":"127.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{{"host":"127.0.0.1","port":"{wcfg_ls_port}","account":"a","password":"p"}}}},
        "ucs":{{"host":"127.0.0.1","port":"7778"}},
        "zones":{{"ports":{{"low":"{zone_ports_low}","high":"{}"}}}}}}}}"#,
        zone_ports_low + 49
    );
    let wcfg = WorldConfig::parse(&world_json).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(wcfg, Rules::default(), wdb, tx.clone());
    w.zone_rows = w.db.zones().await;
    w.load_char_create().await;
    w.guilds_load().await;
    w.shared_tasks_load().await;

    let combo = w
        .char_create
        .combos
        .iter()
        .find(|c| c.Zone == 2)
        .or_else(|| w.char_create.combos.first())
        .copied()
        .expect("char create combo");
    let alloc = w
        .char_create
        .allocations
        .iter()
        .find(|a| a.Index == combo.AllocationIndex)
        .copied()
        .expect("allocation");
    let b = alloc.BaseStats;
    let char_spec = eq_bot::CharSpec {
        name: String::new(),
        race: combo.Race,
        class: combo.Class,
        deity: combo.Deity,
        start_zone: combo.Zone,
        gender: 0,
        stats: [b[0], b[1], b[2], b[3], b[4], b[5], b[6]],
    };

    let world_udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let world_udp_addr: SocketAddr = world_udp.local_addr().unwrap();
    w.attach_client_socket(world_udp);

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

    let mut zone_stats = Vec::new();
    // EQBOT_SOAK_RELOAD=1: quest scripts with timers, rewritten (sometimes broken) and every reload type
    // sent to both zones while the bots play (the world's ServerReload request, straight into the zones)
    let reload_soak = std::env::var("EQBOT_SOAK_RELOAD").is_ok();
    let qdir = std::env::temp_dir().join(format!("eq-bot-soak-quests-{}", std::process::id()));
    let mut reload_tx = Vec::new();
    std::fs::create_dir_all(qdir.join("quests/global")).unwrap();
    if reload_soak {
        write_soak_scripts(&qdir, 0);
    } else {
        // the task step: a player says 'soaktask' and the script offers the task (an accept the server
        // never offered is ignored, as upstream's CanAcceptNewTask does)
        std::fs::write(
            qdir.join("quests/global/global_player.lua"),
            "function event_say(e) if e.message == 'soaktask' then e.self:AssignTask(1900001) end end",
        )
        .unwrap();
    }
    // 3. Two dynamic zone servers (Server 1 for start zone, Server 2 for neighbour zone)
    for i in 1..=2 {
        // SOAK_METRICS=1: the zones run with metrics on (their pages on a free port + 1 and + 2)
        let metrics_port = if std::env::var("SOAK_METRICS").is_ok() {
            safe_free_tcp().saturating_sub(1)
        } else {
            0
        };
        let zcfg = rust_zone::config::Config {
            shared_key: KEY.into(),
            world_ip: "127.0.0.1".into(),
            world_tcp_port: world_tcp,
            qs_host: "127.0.0.1".into(),
            qs_port: 0,
            bind_address: "127.0.0.1".into(),
            metrics_port,
            zone_port_low: zone_ports_low,
            dir: qdir.clone(),
            quest_dir: "quests/".into(),
            quest_watch: reload_soak,
            ..Default::default()
        };
        let (ztx, zrx) = tokio::sync::mpsc::unbounded_channel();
        reload_tx.push(ztx.clone());
        let mut s = rust_zone::Server::new(
            zcfg,
            rust_zone::db::Db::with_prefix(pool.clone(), &prefix),
            ztx,
        );
        s.launcher_name = "NONE".into();
        s.launched_name = format!("dynamic_eqbot_{i}");
        s.enable_metrics_if_configured();
        s.rules.set("Logging:PlayerEventsQSProcess", "false");
        s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
        s.rules.set("Zone:ClientLinkdeadMS", "0");
        s.rules.set("Character:EnableHackedFastCampForGM", "true");
        // the systems the pair steps and the merchant exercise: parcels (a delay of one millisecond between
        // sends), item discovery (the first buyer of an item writes its row)
        s.rules.set("Parcel:EnableParcelMerchants", "true");
        s.rules.set("Parcel:ParcelDeliveryDelay", "1");
        s.rules.set("Character:EnableDiscoveredItems", "true");
        let st = Arc::new(std::sync::Mutex::new(
            rust_zone::loop_stats::LoopStats::default(),
        ));
        s.loop_stats = Some(st.clone());
        zone_stats.push((
            format!("zone {i} ({})", if i == 1 { "start" } else { "neighbour" }),
            st,
        ));
        assert!(s.startup().await, "zone {i} startup");

        let lc_z = log_collector.clone();
        let _ = std::thread::Builder::new()
            .name(format!("zone_{i}"))
            .stack_size(64 << 20)
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async {
                    lc_z.push(format!("[zone_{i}] server running"));
                    rust_zone::serve(s, zrx, ".".into(), 0).await
                })
            });
    }

    eq_bot::time::sleep(Duration::from_millis(600)).await;

    // 4. Run MultiBotRunner
    let mut soak_cfg = SoakConfig::default_for(world_udp_addr, num_bots, duration);
    soak_cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod_port)));
    soak_cfg.start_zone_id = combo.Zone;
    soak_cfg.char_spec = char_spec;

    soak_cfg.after_create = Some(after_create_hook(pool.clone(), prefix.clone()));

    // Panics (a zone thread dying on a debug assertion) go into the report's findings.
    let lc_panic = log_collector.clone();
    std::panic::set_hook(Box::new(move |info| {
        let line = format!("{info}");
        eprintln!("PANIC: {line}");
        lc_panic.push(format!("panic: {line}"));
    }));

    let samples = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sampler = {
        let samples = samples.clone();
        tokio::spawn(async move {
            let t0 = eq_clock::real::now();
            loop {
                let (ws, private) = process_memory_mb();
                let secs = t0.elapsed().as_secs();
                // by kind: on a thread of its own with a time limit (asking a pipe handle can block)
                let handle_types = if (secs / 5).is_multiple_of(4) {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let _ = std::thread::Builder::new()
                        .name("handle-sampler".into())
                        .spawn(move || {
                            let _ = tx.send(handle_breakdown());
                        });
                    tokio::task::spawn_blocking(move || {
                        rx.recv_timeout(Duration::from_secs(4))
                            .unwrap_or_else(|_| vec![("sampling timed out".into(), 1)])
                    })
                    .await
                    .unwrap_or_default()
                } else {
                    vec![]
                };
                samples.lock().unwrap().push(eq_bot::soak::MemSample {
                    secs,
                    working_set_mb: ws,
                    private_mb: private,
                    handles: process_handles(),
                    handle_types,
                });
                eq_bot::time::sleep(Duration::from_secs(5)).await;
            }
        })
    };

    let reloader = reload_soak.then(|| {
        let qdir = qdir.clone();
        tokio::spawn(async move {
            // every type from upstream's ServerReload plus the Rust-only ones, 100+ rounds
            let kinds = [22, 23, 24, 100, 101, 102];
            for round in 0..u32::MAX {
                write_soak_scripts(&qdir, round);
                for tx in &reload_tx {
                    let k = kinds[round as usize % kinds.len()];
                    let _ = tx.send((
                        "world",
                        rust_zone::servertalk::LinkEvent::Message(
                            rust_zone::servertalk::OP_SERVER_RELOAD_REQUEST,
                            rust_zone::hot_reload::request(k, 0),
                        ),
                    ));
                }
                eq_bot::time::sleep(Duration::from_millis(700)).await;
            }
        })
    });
    let runner = MultiBotRunner::new(soak_cfg, log_collector);
    let mut report = runner.run().await;
    if let Some(r) = reloader {
        r.abort();
    }
    sampler.abort();
    report.memory = samples.lock().unwrap().clone();
    report.zone_timing = zone_stats
        .iter()
        .map(|(name, st)| eq_bot::ZoneTiming {
            zone: name.clone(),
            rows: st
                .lock()
                .unwrap()
                .rows()
                .into_iter()
                .map(|(n, unit, (count, p50, p95, max))| eq_bot::TimingRow {
                    name: n.into(),
                    unit: unit.into(),
                    n: count,
                    p50,
                    p95,
                    max,
                })
                .collect(),
        })
        .collect();

    // Conservation checks on what the zones saved: one item per slot, nothing for a character that
    // does not exist, no wrapped coin
    {
        let mut conn = pool.get_conn().await.unwrap();
        let checks = [
            (
                "inventory slot twice",
                format!(
                    "SELECT COUNT(*) FROM (SELECT 1 FROM {prefix}inventory GROUP BY character_id, slot_id HAVING COUNT(*) > 1) d"
                ),
            ),
            (
                "inventory of a missing character",
                format!(
                    "SELECT COUNT(*) FROM {prefix}inventory i LEFT JOIN {prefix}character_data c ON c.id = i.character_id WHERE c.id IS NULL"
                ),
            ),
            // the pair steps only move the tradeskill oven between the bots (a trade, a parcel): every bot's
            // oven is in an inventory or in a mailbox at the end
            (
                "ovens lost or made by trades and parcels (the bots' ovens minus the ovens kept)",
                format!(
                    "SELECT ABS(CAST({} AS SIGNED) - ((SELECT COUNT(*) FROM {prefix}inventory WHERE item_id = 1900101) + (SELECT COALESCE(SUM(1), 0) FROM {prefix}character_parcels WHERE item_id = 1900101)))",
                    "(SELECT COUNT(*) FROM {prefix}character_data)".replace("{prefix}", &prefix)
                ),
            ),
            (
                "an item discovered twice",
                format!(
                    "SELECT COUNT(*) FROM (SELECT item_id FROM {prefix}discovered_items GROUP BY item_id HAVING COUNT(*) > 1) d"
                ),
            ),
            (
                "coin above 2 billion in one denomination",
                format!(
                    "SELECT COUNT(*) FROM {prefix}character_currency WHERE platinum > 2000000000 OR gold > 2000000000 OR silver > 2000000000 OR copper > 2000000000"
                ),
            ),
        ];
        for (what, q) in checks {
            let n: u64 = conn.query_first(q).await.unwrap_or(None).unwrap_or(0);
            println!("conservation check [{what}]: {n}");
            if n > 0 {
                report.findings.push(eq_bot::soak::Finding {
                    kind: "conservation".into(),
                    occurrences: n as usize,
                    bot_indices: vec![],
                    step: None,
                    detail: format!("{what}: {n} rows"),
                    server_log_excerpt: None,
                });
            }
        }
        report.findings_count = report.findings.len();
        // what the bots ended up carrying: the slot of every item kind (the oven should be in slot 23, and
        // little else should be in the general slots)
        let rows: Vec<(i32, u32, u64)> = conn
            .query(format!(
                "SELECT slot_id, item_id, COUNT(*) FROM {prefix}inventory WHERE slot_id BETWEEN 22 AND 34 OR slot_id >= 3000 GROUP BY slot_id, item_id ORDER BY slot_id, item_id"
            ))
            .await
            .unwrap_or_default();
        println!("inventory by slot and item (slot, item, characters):");
        for (slot, item, n) in rows {
            println!("  slot {slot} item {item}: {n}");
        }
        let parcels: Vec<(u32, u64)> = conn
            .query(format!(
                "SELECT item_id, COUNT(*) FROM {prefix}character_parcels GROUP BY item_id"
            ))
            .await
            .unwrap_or_default();
        println!("parcels left in mailboxes (item, count): {parcels:?}");
    }

    // Save the report to the output folder
    let out_dir = eq_bot::soak::default_output_dir();
    let (md_path, json_path) = report.save_to(&out_dir).expect("save soak report");
    println!(
        "Report written to {} and {}",
        md_path.display(),
        json_path.display()
    );

    world_task.abort();

    // 5. Cleanup scratch tables
    let mut conn = pool.get_conn().await.unwrap();
    let tables: Vec<String> = conn
        .query(format!("SHOW TABLES LIKE '{prefix}%'"))
        .await
        .unwrap_or_default();
    for t in tables {
        assert!(t.starts_with("zz_"));
        let _ = conn.query_drop(format!("DROP TABLE IF EXISTS {t}")).await;
    }
    drop(conn);
    pool.disconnect().await.ok();
    eq_bot::time::assert_kept_up();

    report
}

#[test]
#[ignore = "verify one bot completes full loop"]
fn test_soak_1_bot_1_loop() {
    rust_world::run_big_stack(async {
        if std::env::var("EQEMU_SERVER_DIR").is_err() {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        }
        // Long enough for a second loop, so camp -> relog -> target runs and relogs at least once.
        let report = run_soak_stack(1, Duration::from_secs(70)).await;
        println!("{:#?}", report);
        assert_eq!(report.num_bots, 1);
        assert!(
            report.total_loops >= 1,
            "expected at least 1 full loop completed"
        );
        // every step must really have happened: the outcome counters come from server packets
        assert!(
            report.findings.is_empty(),
            "findings: {:#?}",
            report.findings
        );
        for k in [
            "kills_by_bot",
            "xp_updates",
            "items_looted",
            "coin_looted",
            "items_bought",
            "items_sold",
            "spells_landed",
            "pets_summoned",
            "tasks_accepted",
            "doors_moved",
            "ingredients_bought",
            "camps_finished",
        ] {
            assert!(
                report.outcomes.get(k).copied().unwrap_or(0) >= 1,
                "outcome {k} never happened: {:#?}",
                report.outcomes
            );
        }
        let combines = report
            .outcomes
            .get("combines_succeeded")
            .copied()
            .unwrap_or(0)
            + report
                .outcomes
                .get("combines_failed_roll")
                .copied()
                .unwrap_or(0);
        assert!(combines >= 1, "no combine happened");
        // one bot never meets another at a forge: the combine in the world container happened too
        let world = report
            .outcomes
            .get("world_combines_succeeded")
            .copied()
            .unwrap_or(0)
            + report
                .outcomes
                .get("world_combines_failed_roll")
                .copied()
                .unwrap_or(0);
        assert!(world >= 1, "no world container combine happened");
    });
}

#[test]
#[ignore = "requires database and local server environment"]
fn test_soak_5_bots_2_min() {
    rust_world::run_big_stack(async {
        if std::env::var("EQEMU_SERVER_DIR").is_err() {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        }
        let report = run_soak_stack(5, Duration::from_secs(120)).await;
        println!("{:#?}", report);
        assert_eq!(report.num_bots, 5);
        assert!(report.total_packets_sent > 0);
        assert!(report.total_packets_recv > 0);
    });
}

#[test]
#[ignore = "manual soak test: 25 bots x 10 min"]
fn test_soak_25_bots_10_min() {
    rust_world::run_big_stack(async {
        if std::env::var("EQEMU_SERVER_DIR").is_err() {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        }
        let report = run_soak_stack(25, Duration::from_secs(600)).await;
        println!("{:#?}", report);
        assert_eq!(report.num_bots, 25);
    });
}

#[test]
#[ignore = "manual soak test: 25 bots with a reload every 0.7 s (EQBOT_SOAK_RELOAD)"]
fn test_soak_25_bots_reload() {
    rust_world::run_big_stack(async {
        if std::env::var("EQEMU_SERVER_DIR").is_err() {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        }
        // SAFETY: set before any other thread reads it
        unsafe { std::env::set_var("EQBOT_SOAK_RELOAD", "1") };
        let secs = std::env::var("EQBOT_SOAK_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(240);
        let report = run_soak_stack(25, Duration::from_secs(secs)).await;
        println!("{:#?}", report);
        assert_eq!(report.num_bots, 25);
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.kind != "ServerError" || !f.detail.contains("panic")),
            "a zone panicked"
        );
    });
}

#[test]
#[ignore = "manual soak test: 50 bots x 10 min"]
fn test_soak_50_bots_10_min() {
    rust_world::run_big_stack(async {
        if std::env::var("EQEMU_SERVER_DIR").is_err() {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        }
        let report = run_soak_stack(50, Duration::from_secs(600)).await;
        println!("{:#?}", report);
        assert_eq!(report.num_bots, 50);
    });
}

#[test]
#[ignore = "custom configurable soak test"]
fn test_soak_custom() {
    rust_world::run_big_stack(async {
        if std::env::var("EQEMU_SERVER_DIR").is_err() {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        }
        let bots: usize = std::env::var("SOAK_BOTS")
            .ok()
            .and_then(|b| b.parse().ok())
            .unwrap_or(5);
        let mins: u64 = std::env::var("SOAK_MINS")
            .ok()
            .and_then(|m| m.parse().ok())
            .unwrap_or(2);
        let report = run_soak_stack(bots, Duration::from_secs(mins * 60)).await;
        println!("{:#?}", report);
    });
}
