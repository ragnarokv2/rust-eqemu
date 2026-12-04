//! The client, world and GM command fuzzes again with a scratch database behind the zone, full of rows with extreme
//! values (needs EQEMU_SERVER_DIR; skips without). Scratch copies `zz_rustzone_fuzz<pid>_<table>` of the
//! tables the DB-backed handlers read (merchant, guild bank, parcels, trader, ...) are filled with rows
//! whose ids match the fuzzing clients and the merchant and whose numbers sit at the ends of their column
//! types. Any panic, hang or created coin/item is a bug.

use super::*;
use mysql_async::prelude::Queryable;

const DB_TABLES: &[&str] = &[
    "guild_bank",
    "guilds",
    "guild_members",
    "guild_ranks",
    "guild_permissions",
    "character_parcels",
    "character_parcels_containers",
    "trader",
    "buyer",
    "merchantlist",
    "merchantlist_temp",
    "character_data",
    "inventory",
    "character_pet_info",
    "character_pet_inventory",
    "character_corpses",
    "character_corpse_items",
    "player_titlesets",
    "titles",
    "tasks",
    "character_tasks",
    "character_activities",
    "completed_tasks",
    "account",
    "mail",
    "character_spells",
    "character_memmed_spells",
    "character_buffs",
    "character_skills",
    "character_bind",
    "character_alt_currency",
    "alternate_currency",
    "character_leadership_abilities",
    "character_alternate_abilities",
    "faction_values",
    "character_item_recast",
    "character_enabledtasks",
    "character_languages",
    "character_material",
    "character_currency",
    "character_potionbelt",
    "character_bandolier",
    "character_tribute",
    "keyring",
    "friends",
    "quest_globals",
    "data_buckets",
    // what the GM commands read
    "npc_types",
    "spawn2",
    "spawngroup",
    "spawnentry",
    "grid",
    "grid_entries",
    "doors",
    "object",
    "ground_spawns",
    "traps",
    "zone",
    "zone_points",
    "zone_flags",
    "graveyard",
    "rule_values",
    "variables",
    "command_settings",
    "command_subsettings",
    "account_ip",
    "account_flags",
    "banned_ips",
    "petitions",
    "bug_reports",
    "loottable",
    "loottable_entries",
    "lootdrop",
    "lootdrop_entries",
    "npc_faction",
    "faction_list",
    "instance_list",
    "instance_list_player",
    "character_instance_safereturns",
    "task_activities",
    "npc_spells",
    "npc_spells_entries",
    "aa_ability",
    "aa_ranks",
    "skill_caps",
    "level_exp_mods",
    "character_exp_modifiers",
    "raid_details",
    "raid_members",
    "group_id",
    "group_leaders",
    "saylink",
    "name_filter",
    "character_disciplines",
    "character_inspect_messages",
    "spell_buckets",
    "spell_globals",
    "zone_state_spawns",
    "respawn_times",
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
        "from_char_id",
        "to_char_id",
        "buyer_id",
        "account_id",
        "accid",
        "lsaccount_id",
    ]
    .contains(&lname.as_str())
        || (lname == "id" && r.below(3) == 0)
    {
        return Some(pick(r, &["1", "2", "3"]));
    }
    if ["merchantid", "merchant_id", "npcid", "npc_id"].contains(&lname.as_str()) {
        return Some(pick(r, &["77", "1", "0"]));
    }
    if lname == "guild_id" || lname == "guildid" {
        return Some(pick(r, &["1", "2", "0"]));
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
fn the_database_handlers_survive_extreme_rows() {
    let iters: usize = std::env::var("FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500);
    let seeds: u64 = std::env::var("FUZZ_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let gm_rounds: usize = std::env::var("FUZZ_GM_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut found: BTreeMap<String, (u32, String)> = BTreeMap::new();
    rt.block_on(async {
        let _g = crate::itest::DB_LOCK.lock().await;
        let Some(pool) = crate::itest::db_pool().await else {
            return;
        };
        let prefix = format!("zz_rustzone_fuzz{}_", std::process::id());
        for seed in 1..=seeds {
            let mut r = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
            make_scratch(&pool, &mut r, &prefix).await;
            let db = crate::db::Db::with_prefix(pool.clone(), &prefix);
            one_seed(seed, iters, db.clone(), &mut found).await;
            one_world_seed(seed, iters, db.clone(), &mut found).await;
            one_gm_seed(seed, gm_rounds, db, &mut found).await;
            drop_scratch(&pool, &prefix).await;
        }
        pool.disconnect().await.ok();
    });
    for (at, (n, desc)) in &found {
        eprintln!("FUZZ PANIC x{n} at {at}\n    first input: {desc}");
    }
    assert!(
        found.is_empty(),
        "{} distinct panics (see FUZZ PANIC lines)",
        found.len()
    );
}
