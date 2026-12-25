//! The world servertalk and client opcode fuzzes again with a scratch database behind world, full of rows with extreme
//! values (needs EQEMU_SERVER_DIR; skips without). Scratch copies `zz_rustworldfuzz<pid>_<table>` of the
//! tables the handlers read are filled with rows whose ids match the fake players and zones and whose
//! numbers sit at the ends of their column types.

use super::*;
use mysql_async::prelude::Queryable;

const DB_TABLES: &[&str] = &[
    "guilds",
    "guild_members",
    "guild_ranks",
    "guild_permissions",
    "guild_bank",
    "guild_relations",
    "character_data",
    "character_parcels",
    "character_parcels_containers",
    "account",
    "character_corpses",
    "adventure_details",
    "adventure_members",
    "adventure_stats",
    "adventure_template",
    "adventure_template_entry",
    "instance_list",
    "instance_list_player",
    "dynamic_zones",
    "dynamic_zone_members",
    "dynamic_zone_templates",
    "shared_task_members",
    "shared_task_activity_state",
    "shared_task_dynamic_zones",
    "shared_tasks",
    "tasks",
    "task_activities",
    "character_task_timers",
    "data_buckets",
    "character_expedition_lockouts",
    "inventory",
    "mail",
    "character_buffs",
    "character_pet_info",
    "character_bind",
    "character_skills",
    "character_spells",
    "zone",
    "zone_points",
    "variables",
    "rule_sets",
    "rule_values",
    "launcher",
    "launcher_zones",
    "name_filter",
    "player_titlesets",
    "player_event_logs",
    // what the client handlers read (character select, creation, deletion, entering the world)
    "char_create_combinations",
    "char_create_point_allocations",
    "start_zones",
    "starting_items",
    "skill_caps",
    "account_ip",
    "account_flags",
    "banned_ips",
    "gm_ips",
    "ip_exemptions",
    "character_material",
    "character_currency",
    "character_languages",
    "character_instance_safereturns",
];

fn extreme_value(r: &mut Rng, name: &str, ty: &str) -> Option<String> {
    let low = ty.to_lowercase();
    let unsigned = low.contains("unsigned");
    let lname = name.to_lowercase();
    let pick = |r: &mut Rng, v: &[&str]| v[r.below(v.len() as u64) as usize].to_string();
    if [
        "character_id",
        "char_id",
        "charid",
        "player_id",
        "owner_id",
        "account_id",
        "accid",
        "lsaccount_id",
    ]
    .contains(&lname.as_str())
        || (lname == "id" && r.below(3) == 0)
    {
        return Some(pick(r, &["1000", "1001", "1002", "500", "501", "502"]));
    }
    if lname == "guild_id" || lname == "guildid" {
        return Some(pick(r, &["1", "2", "0"]));
    }
    if lname == "zone" && low.contains("char") {
        return Some(pick(r, &["\"qeynos\"", "\"x\"", "\"\""]));
    }
    if low.contains("int") {
        let (lo, hi): (i128, i128) = match (low.split('(').next().unwrap_or(""), unsigned) {
            ("tinyint", true) => (0, 255),
            ("tinyint", false) => (-128, 127),
            ("smallint", true) => (0, 65535),
            ("smallint", false) => (-32768, 32767),
            ("mediumint", true) => (0, 16_777_215),
            ("mediumint", false) => (-8_388_608, 8_388_607),
            ("bigint", true) => (0, i128::from(u64::MAX)),
            ("bigint", false) => (i128::from(i64::MIN), i128::from(i64::MAX)),
            (_, true) => (0, i128::from(u32::MAX)),
            _ => (i128::from(i32::MIN), i128::from(i32::MAX)),
        };
        let v = match r.below(8) {
            0 => lo,
            1 => hi,
            2 => 0,
            3 => 1,
            4 => hi - 1,
            5 => (lo + hi) / 2,
            _ => i128::from(r.below(2000)).clamp(lo, hi),
        };
        return Some(v.to_string());
    }
    if low.contains("float") || low.contains("double") || low.contains("decimal") {
        return Some(pick(r, &["0", "1", "-1", "99999999", "0.5"]));
    }
    if low.contains("char") || low.contains("text") || low.contains("blob") {
        let n: usize = low
            .split(['(', ')'])
            .nth(1)
            .and_then(|x| x.parse().ok())
            .unwrap_or(300)
            .min(300);
        let len = [0, 1, n / 2, n][r.below(4) as usize];
        return Some(format!("\"{}\"", "x".repeat(len)));
    }
    if low.contains("date") || low.contains("time") {
        return Some("\"2026-01-01 00:00:00\"".into());
    }
    None
}

async fn make_scratch(pool: &mysql_async::Pool, r: &mut Rng, prefix: &str) {
    let mut c = pool.get_conn().await.unwrap();
    for t in DB_TABLES {
        let z = format!("{prefix}{t}");
        assert!(z.starts_with("zz_rust"));
        let _ = c.query_drop(format!("DROP TABLE IF EXISTS {z}")).await;
        if c.query_drop(format!("CREATE TABLE {z} LIKE {t}"))
            .await
            .is_err()
        {
            continue; // this schema has no such table
        }
        let cols: Vec<(String, String, String)> = c
            .query(format!(
                "SELECT COLUMN_NAME, COLUMN_TYPE, EXTRA FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '{z}' ORDER BY ORDINAL_POSITION"
            ))
            .await
            .unwrap_or_default();
        for _ in 0..24 {
            let mut names = vec![];
            let mut vals = vec![];
            for (n, ty, extra) in &cols {
                if (extra.contains("auto_increment") && r.below(2) == 0)
                    || extra.contains("GENERATED")
                {
                    continue;
                }
                if let Some(v) = extreme_value(r, n, ty) {
                    names.push(format!("`{n}`"));
                    vals.push(v);
                }
            }
            if names.is_empty() {
                break;
            }
            let _ = c
                .query_drop(format!(
                    "INSERT IGNORE INTO {z} ({}) VALUES ({})",
                    names.join(","),
                    vals.join(",")
                ))
                .await;
        }
    }
}

async fn drop_scratch(pool: &mysql_async::Pool, prefix: &str) {
    if let Ok(mut c) = pool.get_conn().await {
        for t in DB_TABLES {
            let z = format!("{prefix}{t}");
            assert!(z.starts_with("zz_rust"));
            let _ = c.query_drop(format!("DROP TABLE IF EXISTS {z}")).await;
        }
    }
}

#[test]
fn world_handlers_survive_extreme_rows() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the world database fuzz");
        return;
    };
    let Ok(opts) = eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
    else {
        eprintln!("no eqemu_config.json, skipping");
        return;
    };
    let iters: usize = std::env::var("WFUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);
    let seeds: u64 = std::env::var("WFUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    crate::run_big_stack(async move {
        let pool = mysql_async::Pool::new(opts);
        if pool.get_conn().await.is_err() {
            eq_db_repos::conn::database_unreachable("the world database fuzz");
        }
        let prefix = format!("zz_rustworldfuzz{}_", std::process::id());
        let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
        for seed in 1..=seeds {
            let mut r = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
            make_scratch(&pool, &mut r, &prefix).await;
            let db = Db::with_scratch_prefix(pool.clone(), &prefix);
            one_seed(seed, iters, db, &mut found).await;
            let db = Db::with_scratch_prefix(pool.clone(), &prefix);
            one_client_seed(seed, iters, db, &mut found).await;
            drop_scratch(&pool, &prefix).await;
        }
        pool.disconnect().await.ok();
        for (at, (n, desc)) in &found {
            eprintln!("FUZZ PANIC x{n} at {at}\n    first input: {desc}");
        }
        assert!(
            found.is_empty(),
            "{} distinct panics (see FUZZ PANIC lines)",
            found.len()
        );
    });
}

/// A `name_filter` row that matches every name (an empty one) does not hold world for ever when a client
/// asks for a random name: the generator gives up after its tries and answers (needs EQEMU_SERVER_DIR).
#[test]
fn a_name_filter_that_matches_everything_does_not_hang_the_random_name() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping");
        return;
    };
    let Ok(opts) = eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
    else {
        eprintln!("no eqemu_config.json, skipping");
        return;
    };
    crate::run_big_stack(async move {
        let pool = mysql_async::Pool::new(opts);
        let Ok(mut c) = pool.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the world name test");
        };
        let prefix = format!("zz_rustworldname{}_", std::process::id());
        for t in ["name_filter", "character_data"] {
            let _ = c
                .query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await;
            c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                .await
                .unwrap();
        }
        c.query_drop(format!(
            "INSERT INTO {prefix}name_filter (name) VALUES ('')"
        ))
        .await
        .unwrap();
        let mut w = world(Db::with_scratch_prefix(pool.clone(), &prefix));
        let sock = std::sync::Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        w.attach_client_socket(sock);
        let id = w.add_test_client(1, 1);
        let kept = eq_clock::real::timeout(
            std::time::Duration::from_secs(30),
            w.client_handle_packet(id, eq_rof2::ops::OP_RandomNameGenerator, vec![0; 72]),
        )
        .await;
        for t in ["name_filter", "character_data"] {
            let _ = c
                .query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                .await;
        }
        drop(c);
        pool.disconnect().await.ok();
        assert_eq!(kept.ok(), Some(true), "the handler did not come back");
        let named = w.client(id).is_some_and(|c| {
            c.outbox
                .iter()
                .any(|(o, d)| *o == eq_rof2::ops::OP_RandomNameGenerator && d[0] != 0)
        });
        assert!(named, "no name was sent");
    });
}
