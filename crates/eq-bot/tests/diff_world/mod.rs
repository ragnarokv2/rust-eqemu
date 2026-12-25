//! The zone's world state and the non-combat skills, C++ against Rust (`DIFF_WORLD.md`).
//!
//! `play` runs one `drive` closure on the vanilla C++ stack and then on the Rust stack, both on the same scratch copy
//! of the PEQ database, and hands back what each returned. The scratch database can hold several zones (`zones`): the
//! C++ zone process and the Rust one boot whichever zone a character is in, one after the other.
//!
//! Opt-in: `EQBOT_WORLD=1` (minutes per test), with the variables of the other `diff_cpp` scenarios.

pub mod audience;
pub mod clock;
pub mod grids;
pub mod respawn;
pub mod skills;
pub mod spawns;
#[path = "../combatstats/stats.rs"]
#[allow(clippy::duplicate_mod)]
pub mod stats;

use super::*;
use eq_clock::Instant;
use std::future::Future;

pub fn enabled() -> bool {
    std::env::var("EQBOT_WORLD").is_ok_and(|v| v == "1")
}

pub fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The zones of a scenario: `EQBOT_WORLD_ZONES=a,b` overrides the list.
pub fn zone_list(default: &str) -> Vec<String> {
    std::env::var("EQBOT_WORLD_ZONES")
        .unwrap_or_else(|_| default.into())
        .split(',')
        .map(|s| s.trim().to_string())
        .collect()
}

/// The zone the scenario's arena is in (the start zone of the first character) and where its start point is.
#[derive(Clone, Debug, Default)]
pub struct Arena {
    pub short: String,
    pub zone_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// What a `drive` closure gets: one stack.
#[derive(Clone)]
pub struct Side {
    pub cfg: Config,
    /// the scratch database and the table prefix of the stack ("" for C++)
    pub db: (mysql_async::Pool, String),
    pub rust: bool,
    /// a character to make: any class can be asked for with `spec_of`
    pub spec: CharSpec,
    pub arena: Arena,
}

impl Side {
    pub fn name(&self) -> &'static str {
        if self.rust { "Rust" } else { "C++" }
    }
}

pub struct Played<T> {
    pub cpp: T,
    pub rust: T,
}

/// Both stacks, one after the other. None when the C++ servers are not configured or `EQBOT_WORLD` is not 1.
/// `zones` are the short names whose content the Rust copy holds, `prep` is SQL run on the scratch database before
/// either stack starts (the Rust copy is made after it).
pub fn play<T, F, Fut>(
    tag: &'static str,
    zones: &[&str],
    prep: impl FnOnce(&Arena) -> Vec<String> + Send + 'static,
    pre: Vec<String>,
    drive: F,
) -> Option<Played<T>>
where
    T: Send + 'static,
    F: Fn(Side) -> Fut + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
{
    if !enabled() {
        return None;
    }
    let (Ok(dir), Ok(bin), Ok(src)) = (
        std::env::var("EQEMU_SERVER_DIR"),
        std::env::var("EQBOT_CPP_BIN"),
        std::env::var("EQBOT_CPP_SRC"),
    ) else {
        eprintln!(
            "diff_world {tag}: EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC not all set, skipping"
        );
        return None;
    };
    let zones: Vec<String> = zones.iter().map(|s| s.to_string()).collect();
    Some(rust_world::run_big_stack(play_async(
        tag, dir, bin, src, zones, prep, pre, drive,
    )))
}

#[allow(clippy::too_many_arguments)]
async fn play_async<T, F, Fut>(
    tag: &'static str,
    dir: String,
    bin: String,
    src: String,
    zones: Vec<String>,
    prep: impl FnOnce(&Arena) -> Vec<String> + Send + 'static,
    pre: Vec<String>,
    drive: F,
) -> Played<T>
where
    T: Send + 'static,
    F: Fn(Side) -> Fut + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
{
    let c = creds(&dir);
    let scratch = format!("test_eqbot_diff_{}_w{tag}", std::process::id());
    let admin = pool(&c, &c.db);
    if admin.get_conn().await.is_err() {
        eq_db_repos::conn::database_unreachable("the world state scenarios");
    }
    let res = tokio::spawn({
        let scratch = scratch.clone();
        async move { play_inner(tag, &c, &scratch, &bin, &src, &zones, prep, &pre, drive).await }
    })
    .await;
    // the scratch database goes whatever happened
    if let Ok(mut conn) = admin.get_conn().await {
        let _ = conn
            .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
            .await;
    }
    admin.disconnect().await.ok();
    match res {
        Ok(p) => p,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn play_inner<T, F, Fut>(
    tag: &'static str,
    c: &Creds,
    scratch: &str,
    bin: &str,
    src: &str,
    zones: &[String],
    prep: impl FnOnce(&Arena) -> Vec<String>,
    pre: &[String],
    drive: F,
) -> Played<T>
where
    F: Fn(Side) -> Fut,
    Fut: Future<Output = T>,
{
    let admin = pool(c, &c.db);
    seed_database(&admin, &c.db, scratch, true).await;
    let sp = pool(c, scratch);
    let mut conn = sp.get_conn().await.unwrap();
    // a zone that goes when its last player does, and the process stays for the next zone
    for (rule, value) in [
        ("Zone:KillProcessOnDynamicShutdown", "false"),
        ("Zone:AutoShutdownDelay", "2000"),
        ("Zone:ClientLinkdeadMS", "2000"),
        // the C++ zone crashes in Mob::CalculateNewFearpoint when a fleeing NPC finds no map (zonemap is null): no
        // maps here, so nothing flees on either stack
        ("Combat:FleeHPRatio", "0"),
        ("Combat:FleeGray", "false"),
    ] {
        conn.query_drop(format!(
            "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, '{rule}', '{value}')"
        ))
        .await
        .unwrap();
    }
    // the zone row's own delay (an hour) replaces the rule: a zone that empties goes after two seconds
    conn.query_drop("UPDATE zone SET shutdowndelay = 2000")
        .await
        .unwrap();
    let (spec, start_short) = pick_spec(&mut conn, 1).await;
    let (x, y, z, _h): (f32, f32, f32, f32) = conn
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    let arena = Arena {
        short: start_short.clone(),
        zone_id: spec.start_zone,
        x,
        y,
        z,
    };
    for q in prep(&arena) {
        conn.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let zones: Vec<String> = if zones.is_empty() {
        vec![start_short]
    } else {
        zones.to_vec()
    };
    let short = zones.join("','");
    eprintln!("diff_world {tag}: zones {zones:?}");

    let t0 = eq_clock::Instant::now();
    let tmp = std::env::temp_dir().join(format!("eqbot-cpp-{}-w{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let patches = Path::new(src).join("utils/patches");
    // what each stack starts from: the world clock reads its table when the world boots
    for q in pre {
        conn.query_drop(q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let cpp = start_cpp(Path::new(bin), &tmp, c, scratch, &patches, 1);
    let cpp_out = drive(Side {
        cfg: cpp.cfg.clone(),
        db: (sp.clone(), String::new()),
        rust: false,
        spec: spec.clone(),
        arena: arena.clone(),
    })
    .await;
    // the C++ log of the run, for a look when something differs (EQBOT_WORLD_CPP_LOG=<folder>)
    if let Ok(to) = std::env::var("EQBOT_WORLD_CPP_LOG") {
        let _ = std::fs::create_dir_all(&to);
        for f in ["zone.log", "world.log"] {
            let _ = std::fs::copy(tmp.join(f), Path::new(&to).join(format!("{tag}-{f}")));
        }
    }
    drop(cpp);
    eprintln!(
        "diff_world {tag}: C++ done in {:.0} s",
        t0.elapsed().as_secs_f64()
    );
    let t1 = eq_clock::Instant::now();
    for q in pre {
        conn.query_drop(q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let rust = start_rust("world", 0, &spec, &short, c, scratch, &sp, &mut conn).await;
    let rust_out = drive(Side {
        cfg: rust.cfg.clone(),
        db: (sp.clone(), rust.prefix.clone()),
        rust: true,
        spec: spec.clone(),
        arena: arena.clone(),
    })
    .await;
    rust.world_task.abort();
    let _ = std::fs::remove_dir_all(&rust.ztmp);
    eprintln!(
        "diff_world {tag}: Rust done in {:.0} s",
        t1.elapsed().as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&tmp);
    Played {
        cpp: cpp_out,
        rust: rust_out,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// bots

/// The login account and the character of bot number `i` (letters only: the name filter).
pub fn bot_names(i: usize) -> (String, String) {
    let l = |d: usize| (b'a' + (d % 26) as u8) as char;
    (
        format!("wld{}{}", l(i), l(i / 26)),
        format!("Wd{}s{}x", l(i), l(i / 26)),
    )
}

/// A bot of its own capture, logged in on its own account, the character made if it does not exist yet, `sql`
/// run (with the table prefix of the stack) and then entered into the world. `Err` says which step failed.
pub async fn enter(
    side: &Side,
    i: usize,
    class: u32,
    sql: &(dyn Fn(&str, &str) -> Vec<String> + Sync),
) -> Result<(Bot, Capture), String> {
    let (acct, name) = bot_names(i);
    let cap = Capture::default();
    let mut cfg = side.cfg.clone();
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    let mut spec = side.spec.clone();
    spec.name = name.clone();
    if class != spec.class {
        let mut c = side.db.0.get_conn().await.map_err(|e| e.to_string())?;
        spec = class_spec(&mut c, class, &name).await;
    }
    let mut last = String::new();
    let mut bot = None;
    for _ in 0..4 {
        let mut b = match Bot::connect(cfg.clone()).await {
            Ok(b) => b,
            Err(e) => {
                last = format!("connect: {e}");
                continue;
            }
        };
        match b.login(&acct, "botpass").await {
            Ok(chars) => {
                if !chars.iter().any(|c| c.name == name) {
                    b.create_character(&spec)
                        .await
                        .map_err(|e| format!("create: {e}"))?;
                }
                bot = Some(b);
                break;
            }
            Err(e) => last = format!("login: {e}"),
        }
    }
    let mut bot = bot.ok_or(last)?;
    {
        let mut c = side.db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
        for q in sql(&side.db.1, &name) {
            c.query_drop(&q)
                .await
                .map_err(|e| format!("seed {q}: {e}"))?;
        }
    }
    bot.enter_world(&name)
        .await
        .map_err(|e| format!("enter_world: {e}"))?;
    Ok((bot, cap))
}

/// A character of `class` (the first race, deity and start zone that make one).
pub async fn class_spec(c: &mut mysql_async::Conn, class: u32, name: &str) -> CharSpec {
    let (mut s, _) = pick_spec(c, class).await;
    assert_eq!(s.class, class, "no character of class {class}");
    s.name = name.into();
    s
}

/// The opcode name of a captured packet of the zone ("" for anything else).
pub fn op_name(c: &Captured) -> String {
    if c.link != "zone" || c.wire == 0 {
        return String::new();
    }
    let e = eq_rof2::opcodes().eq_to_emu(c.wire);
    if e.0 == 0 {
        String::new()
    } else {
        e.name().to_string()
    }
}

/// The zone packets received since index `from`, as (opcode name, body).
pub fn received(cap: &Capture, from: usize) -> Vec<(String, Vec<u8>)> {
    cap.lock().unwrap()[from..]
        .iter()
        .filter(|c| !c.sent)
        .map(|c| (op_name(c), c.body.clone()))
        .collect()
}

pub fn cap_len(cap: &Capture) -> usize {
    cap.lock().unwrap().len()
}

/// The string ids of the OP_SimpleMessage and OP_FormattedMessage packets in `pk`.
pub fn string_ids(pk: &[(String, Vec<u8>)]) -> Vec<u32> {
    pk.iter()
        .filter_map(|(n, b)| match n.as_str() {
            "OP_SimpleMessage" if b.len() >= 4 => {
                Some(u32::from_le_bytes(b[0..4].try_into().unwrap()))
            }
            // {i32 0, i32 string_id, i32 type, args}
            "OP_FormattedMessage" if b.len() >= 8 => {
                Some(u32::from_le_bytes(b[4..8].try_into().unwrap()))
            }
            _ => None,
        })
        .collect()
}

/// `(skill, value)` of the OP_SkillUpdate packets in `pk`.
pub fn skill_updates(pk: &[(String, Vec<u8>)]) -> Vec<(u32, u32)> {
    pk.iter()
        .filter(|(n, b)| n == "OP_SkillUpdate" && b.len() >= 8)
        .map(|(_, b)| {
            (
                u32::from_le_bytes(b[0..4].try_into().unwrap()),
                u32::from_le_bytes(b[4..8].try_into().unwrap()),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the arena: a zone with nothing in it but the scenario's NPCs

/// Templates of the zone's first NPC, spawn group and spawn point, and no other spawn point in the zone.
pub fn arena_head(short: &str) -> Vec<String> {
    vec![
        format!(
            "CREATE TEMPORARY TABLE t_tpl SELECT * FROM npc_types WHERE id = (SELECT MIN(npcID) FROM spawnentry WHERE spawngroupID IN (SELECT spawngroupID FROM spawn2 WHERE zone = '{short}' AND version = 0))"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sgtpl SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"
        ),
        format!(
            "CREATE TEMPORARY TABLE t_sptpl SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"
        ),
        format!("DELETE FROM spawn2 WHERE zone = '{short}'"),
    ]
}

/// A harmless stationary NPC (no damage, no aggro, no resists, hit points to spare) of its own spawn point:
/// `at` x, y, z; `respawn` (seconds, variance); `loot` the loot table id (0: none). The NPC type, the spawn group and
/// the spawn point share the id 99990001 + idx.
pub fn npc_rows(
    idx: usize,
    name: &str,
    level: u32,
    at: (f32, f32, f32),
    respawn: (u32, u32),
    loot: u32,
) -> Vec<String> {
    let id = 99_990_001 + idx as u32;
    let t = format!("t_n{idx}");
    vec![
        format!("CREATE TEMPORARY TABLE {t} SELECT * FROM t_tpl"),
        format!(
            "UPDATE {t} SET id = {id}, name = '{name}', lastname = '', level = {level}, maxlevel = {level}, race = 1, gender = 0, class = 1, bodytype = 1, \
             hp = 100000, mana = 0, hp_regen_rate = 0, hp_regen_per_second = 0, mindmg = 0, maxdmg = 0, attack_delay = 30, attack_count = -1, \
             npcspecialattks = '', special_abilities = '', runspeed = 0, walkspeed = 0, aggroradius = 1, assistradius = 1, npc_aggro = 0, always_aggro = 0, \
             loottable_id = {loot}, merchant_id = 0, npc_faction_id = 0, npc_spells_id = 0, npc_spells_effects_id = 0, \
             STR = 100, STA = 100, DEX = 100, AGI = 100, _INT = 100, WIS = 100, CHA = 100, size = 6, see_invis = 0, see_invis_undead = 0, \
             exp_mod = 0, scalerate = 100, spellscale = 100, healscale = 100, heroic_strikethrough = 0, adventure_template_id = 0, trap_template = 0, emoteid = 0"
        ),
        format!("INSERT INTO npc_types SELECT * FROM {t}"),
        format!("CREATE TEMPORARY TABLE t_g{idx} SELECT * FROM t_sgtpl"),
        format!("UPDATE t_g{idx} SET id = {id}, name = 'wldsg{idx}'"),
        format!("INSERT INTO spawngroup SELECT * FROM t_g{idx}"),
        format!("INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"),
        format!("CREATE TEMPORARY TABLE t_s{idx} SELECT * FROM t_sptpl"),
        format!(
            "UPDATE t_s{idx} SET id = {id}, spawngroupID = {id}, x = {}, y = {}, z = {}, heading = 0, respawntime = {}, variance = {}, pathgrid = 0",
            at.0, at.1, at.2, respawn.0, respawn.1
        ),
        format!("INSERT INTO spawn2 SELECT * FROM t_s{idx}"),
    ]
}

/// Make the account of bot `i` a GM (status 250) for the commands that need one.
pub fn gm_sql(p: &str, i: usize) -> String {
    format!(
        "UPDATE {p}account SET status = 250 WHERE name = '{}'",
        bot_names(i).0
    )
}
