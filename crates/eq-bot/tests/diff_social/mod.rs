//! "diff_social": NPC AI, groups, raids, guilds and tasks, the vanilla C++ zone against the Rust zone
//! (DIFF_SOCIAL.md).
//!
//! A scenario is a script of steps that two or three bots play on each stack, one stack after the other, on the same
//! scratch database (`play`). After every step the script calls `Ctx::step(label)`, which waits for the servers to
//! answer and cuts every bot's packet capture there: what each bot received in a step, per opcode, is compared between
//! the stacks with the masks of `diff_cpp.rs` and the ones below (`diff::compare`), and so are the database rows the
//! scenario wrote and the "notes" a script records for what is not a packet (where an NPC stood, who it hit).
//! A step whose label starts with `~` is printed and not judged.
//!
//! Opt-in like the other diff scenarios: it needs `EQEMU_SERVER_DIR`, `EQBOT_CPP_BIN` and `EQBOT_CPP_SRC` and skips
//! without them. `EQBOT_SOCIAL_ONLY=rust|cpp` runs one stack, `EQBOT_SOCIAL_DUMP=<dir>` writes the first packet of
//! every unexplained difference (both sides) as `.bin` files.

mod ai;
mod groups;
mod guilds;
mod raids;
mod tasks;

use super::*;
use std::future::Future;
use std::pin::Pin;

pub type Fut<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// What a scenario is made of.
pub struct Scenario {
    /// at most 5 letters: part of the table prefix and the scratch database
    pub tag: &'static str,
    pub bots: usize,
    /// the class of every bot (a warrior by default: its start zone has the NPCs the arena clones)
    pub class: u32,
    pub level: u32,
    /// account status of the bots (a GM can use `#` commands)
    pub status: u32,
    /// rows written on the plain tables before either stack starts (content: NPCs, tasks); the Rust copies are
    /// made after them
    pub setup: Vec<String>,
    /// rows of one bot after its creation, before it enters the world: (table prefix, name, index in the scenario)
    pub per_bot: fn(&str, &str, usize) -> Vec<String>,
    pub script: for<'a> fn(&'a mut Ctx) -> Fut<'a>,
    /// opcodes left out of the comparison besides `NOISE` (the scenario's own noise)
    pub ignore: &'static [&'static str],
    /// tables dumped after the scenario besides `DUMP` of diff_cpp.rs
    pub dump: &'static [&'static str],
    /// the zone has no other NPC than the scenario's own (the default): a wanderer would take a bot's fight
    pub keep_npcs: bool,
    /// the scenario's own NPCs
    pub npcs: Vec<NpcRow>,
    /// steps with a divergence that is known and not fixed yet (DIFF_SOCIAL.md, "Open"): printed as OPEN and not
    /// counted; a step that is listed here and agrees fails the test (take it off the list)
    pub open: &'static [&'static str],
    /// how long a step waits for the servers to answer before the captures are cut (ms)
    pub settle_ms: u64,
    /// content tables the scenario's commands write on the C++ run (a spawn, an NPC edit): saved before it and put back
    /// before the Rust copies are made, so the Rust stack starts from the same rows
    pub restore: &'static [&'static str],
}

/// An NPC of the scenario: a harmless stationary level 1 clone of a zone NPC (no aggro, no faction, no spells, no
/// loot) with `set` (SQL assignments of `npc_types` columns) applied, `at` units from the start point.
#[derive(Clone, Debug)]
pub struct NpcRow {
    pub id: u32,
    pub name: &'static str,
    pub at: (f32, f32),
    pub set: String,
}

impl NpcRow {
    pub fn new(id: u32, name: &'static str, at: (f32, f32), set: &str) -> NpcRow {
        NpcRow {
            id,
            name,
            at,
            set: set.to_string(),
        }
    }
}

/// The rows of one NPC, on the plain tables (the Rust copies are made afterwards): needs `npc_templates()` first.
fn npc_sql(n: &NpcRow, start: (f32, f32, f32, f32)) -> Vec<String> {
    let (x, y, z, h) = start;
    let (id, nm) = (n.id, n.name);
    let t = format!("t_n{id}");
    let extra = if n.set.is_empty() {
        String::new()
    } else {
        format!(", {}", n.set)
    };
    vec![
        format!("CREATE TEMPORARY TABLE {t} SELECT * FROM t_tpl"),
        format!(
            "UPDATE {t} SET id = {id}, name = '{nm}', lastname = '', level = 1, maxlevel = 1, race = 1, gender = 0, class = 1, bodytype = 1, \
             hp = 1000, mana = 0, hp_regen_rate = 0, hp_regen_per_second = 0, mana_regen_rate = 0, AC = 0, mindmg = 0, maxdmg = 1, \
             attack_delay = 30, attack_count = -1, npcspecialattks = '', special_abilities = '', runspeed = 0, walkspeed = 0, \
             aggroradius = 0, assistradius = 0, npc_aggro = 0, always_aggro = 0, loottable_id = 0, merchant_id = 0, npc_faction_id = 0, \
             npc_spells_id = 0, npc_spells_effects_id = 0, size = 6, see_invis = 0, see_invis_undead = 0, adventure_template_id = 0, \
             trap_template = 0, emoteid = 0, underwater = 0, _INT = 100{extra}"
        ),
        format!("INSERT INTO npc_types SELECT * FROM {t}"),
        format!("CREATE TEMPORARY TABLE t_g{id} SELECT * FROM t_sgtpl"),
        format!("UPDATE t_g{id} SET id = {id}, name = 'soc{id}'"),
        format!("INSERT INTO spawngroup SELECT * FROM t_g{id}"),
        format!("INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES ({id}, {id}, 100)"),
        format!("CREATE TEMPORARY TABLE t_s{id} SELECT * FROM t_sptpl"),
        format!(
            "UPDATE t_s{id} SET id = {id}, spawngroupID = {id}, x = {}, y = {}, z = {z}, heading = {h}, respawntime = 640000, variance = 0, pathgrid = 0",
            x + n.at.0,
            y + n.at.1
        ),
        format!("INSERT INTO spawn2 SELECT * FROM t_s{id}"),
    ]
}

/// What the NPC rows are cloned from: a stock NPC, its spawn group and spawn point (before the zone's own are deleted).
fn npc_templates() -> Vec<String> {
    vec![
        "CREATE TEMPORARY TABLE t_tpl SELECT * FROM npc_types WHERE id = (SELECT MIN(npcID) FROM spawnentry WHERE spawngroupID IN (SELECT spawngroupID FROM spawn2 WHERE zone = '{zone}' AND version = 0))".into(),
        "CREATE TEMPORARY TABLE t_sgtpl SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{zone}' AND version = 0)".into(),
        "CREATE TEMPORARY TABLE t_sptpl SELECT * FROM spawn2 WHERE zone = '{zone}' AND version = 0 LIMIT 1".into(),
    ]
}

/// The tables the Rust copy of a social scenario needs besides the ones of `start_rust` (the tasks of a character, what
/// a task reads and the shared tasks that are over).
pub fn extra_tables(kind: &str) -> &'static [&'static str] {
    match kind {
        "ssk" | "fuzz" => &[
            "character_tasks",
            "character_activities",
            "completed_tasks",
            "goallists",
            "tasksets",
            "proximities",
            "completed_shared_tasks",
            "completed_shared_task_members",
            "completed_shared_task_activity_state",
        ],
        _ => &[],
    }
}

/// Files a scenario puts into the quest folder of both stacks (`write_quests` of diff_cpp.rs calls this for the kinds
/// it does not know): (file name, text), under `quests/<zone short name>/`.
pub fn write_quests(kind: &str, dir: &Path, short: &str) {
    let files: &[(&str, &str)] = match kind {
        "ssk" => tasks::QUESTS,
        _ => return,
    };
    let q = dir.join("quests").join(short);
    std::fs::create_dir_all(&q).unwrap();
    for (name, text) in files {
        std::fs::write(q.join(name), text).unwrap();
    }
}

impl Scenario {
    pub fn new(
        tag: &'static str,
        bots: usize,
        script: for<'a> fn(&'a mut Ctx) -> Fut<'a>,
    ) -> Scenario {
        Scenario {
            tag,
            bots,
            class: 1,
            level: 30,
            status: 0,
            setup: vec![],
            per_bot: |_, _, _| vec![],
            script,
            ignore: &[],
            dump: &[],
            keep_npcs: false,
            npcs: vec![],
            open: &[],
            settle_ms: 1800,
            restore: &[],
        }
    }
}

/// Packets that carry timing, regeneration or world state and not what the scenario is about.
pub const NOISE: &[&str] = &[
    "OP_ClientUpdate",
    "OP_HPUpdate",
    "OP_ManaUpdate",
    "OP_EnduranceUpdate",
    "OP_Stamina",
    "OP_TimeOfDay",
    "OP_Weather",
    "OP_MobHealth",
    "OP_ManaChange",
    "OP_ExpUpdate",
    "OP_AAExpUpdate",
    "OP_RestState",
    "OP_SpawnAppearance",
    "OP_SendFindableNPCs",
    "OP_MobRename",
    "OP_ZoneEntry",
    "OP_NewSpawn",
    "OP_DeleteSpawn",
    "OP_WearChange",
    "OP_Illusion",
    // what a target change sends (a bot that targets itself or a member)
    "OP_TargetHoTT",
    "OP_TargetBuffs",
    // an opcode of no name that a zone-in window holds once or twice: the world's answer to the client's zone change
    // arrives before or after the client has left the first zone (a race of the two servers' speed: DIFF_ZONING.md,
    // zinst and zrez leave it out as well)
    "OP_0(unmapped)",
];

/// Regeneration moves a member's mana or endurance percent when its own timer says (the stacks' timers are not in
/// step), so these two count only in a step that is about joining a group, where the zone sends them on purpose.
const TIMED: &[&str] = &["OP_MobManaUpdate", "OP_MobEnduranceUpdate", "OP_MobHealth"];

/// What the script sees of its bots and records.
pub struct Ctx {
    pub stack: &'static str,
    pub bots: Vec<Bot>,
    pub names: Vec<String>,
    caps: Vec<Capture>,
    cuts: Vec<Vec<usize>>,
    labels: Vec<String>,
    notes: Vec<(String, String)>,
    pub db: (mysql_async::Pool, String),
    settle_ms: u64,
}

impl Ctx {
    /// Wait for the servers to answer what the script just did, then cut the captures here: what the bots received
    /// before this point belongs to `label`.
    pub async fn step(&mut self, label: &str) {
        tokio::time::sleep(Duration::from_millis(self.settle_ms)).await;
        self.cuts
            .push(self.caps.iter().map(|c| c.lock().unwrap().len()).collect());
        self.labels.push(label.to_string());
    }

    /// A value to compare between the stacks that is not a packet.
    pub fn note(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let (k, v) = (key.into(), value.into());
        eprintln!("diff_social {} note {k}: {v}", self.stack);
        self.notes.push((k, v));
    }

    /// The body of the last packet of this opcode bot `i` received.
    pub fn last_body(&self, i: usize, op: &str) -> Option<Vec<u8>> {
        let cap = self.caps[i].lock().unwrap();
        diff::trace(&cap)
            .iter()
            .rev()
            .find(|e| !e.sent && e.op == op)
            .map(|e| e.body.clone())
    }

    /// Where the NPC of this name stands, as bot `i` last heard.
    pub fn npc_at(&self, i: usize, name: &str) -> Option<(f32, f32)> {
        self.bots[i].with_model(|m| m.spawn_by_name(name).map(|s| (s.info.x, s.info.y)))
    }

    pub fn npc_id(&self, i: usize, name: &str) -> Option<u16> {
        self.bots[i].with_model(|m| m.spawn_by_name(name).map(|s| s.info.id as u16))
    }

    /// How many OP_Damage packets (hits and misses) from `source` on `target` bot `i` has received.
    pub fn hits(&self, i: usize, source: u16, target: u16) -> usize {
        let cap = self.caps[i].lock().unwrap();
        diff::trace(&cap)
            .iter()
            .filter(|e| !e.sent && e.op == "OP_Damage" && e.body.len() >= 4)
            .filter(|e| {
                u16::from_le_bytes([e.body[0], e.body[1]]) == target
                    && u16::from_le_bytes([e.body[2], e.body[3]]) == source
            })
            .count()
    }

    pub fn id(&self, i: usize) -> u16 {
        self.bots[i].with_model(|m| m.me.id)
    }

    /// `SELECT` one column as text, from a table of this stack (the prefix is added).
    pub async fn rows(&self, sql: &str) -> Vec<Vec<String>> {
        let sql = sql.replace("{p}", &self.db.1);
        let mut c = self.db.0.get_conn().await.expect("db");
        let rows: Vec<mysql_async::Row> = c.query(sql).await.unwrap_or_default();
        rows.iter()
            .map(|r| {
                (0..r.len())
                    .map(|i| r[i].as_sql(true).trim_matches('\'').to_string())
                    .collect()
            })
            .collect()
    }

    #[allow(dead_code)]
    pub async fn exec(&self, sql: &str) {
        let sql = sql.replace("{p}", &self.db.1);
        let mut c = self.db.0.get_conn().await.expect("db");
        c.query_drop(&sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

/// What one stack gave.
#[derive(Default)]
pub struct StackRun {
    /// per step: (label, per bot the packets it received)
    pub steps: Vec<(String, Vec<Vec<diff::Entry>>)>,
    pub notes: Vec<(String, String)>,
    pub rows: Rows,
    pub err: Option<String>,
}

fn letter(i: usize) -> char {
    (b'a' + (i % 26) as u8) as char
}

/// Both stacks, one after the other. None when the C++ servers are not configured.
pub fn play(sc: Scenario) -> Option<(StackRun, StackRun)> {
    let (Ok(dir), Ok(bin), Ok(src)) = (
        std::env::var("EQEMU_SERVER_DIR"),
        std::env::var("EQBOT_CPP_BIN"),
        std::env::var("EQBOT_CPP_SRC"),
    ) else {
        eprintln!(
            "diff_social {}: EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC not all set, skipping",
            sc.tag
        );
        return None;
    };
    Some(rust_world::run_big_stack(play_async(sc, dir, bin, src)))
}

async fn play_async(sc: Scenario, dir: String, bin: String, src: String) -> (StackRun, StackRun) {
    let c = creds(&dir);
    let scratch = format!("test_eqbot_diff_{}_s{}", std::process::id(), sc.tag);
    let admin = pool(&c, &c.db);
    if admin.get_conn().await.is_err() {
        eq_db_repos::conn::database_unreachable("the social scenarios");
    }
    let res = tokio::spawn({
        let scratch = scratch.clone();
        async move { play_inner(&sc, &c, &scratch, &bin, &src).await }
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

async fn play_inner(
    sc: &Scenario,
    c: &Creds,
    scratch: &str,
    bin: &str,
    src: &str,
) -> (StackRun, StackRun) {
    let admin = pool(c, &c.db);
    seed_database(&admin, &c.db, scratch, true).await;
    let sp = pool(c, scratch);
    let mut conn = sp.get_conn().await.unwrap();
    let (wspec, short) = pick_spec(&mut conn, sc.class).await;
    let start: (f32, f32, f32, f32) = conn
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            wspec.start_zone, wspec.race, wspec.class, wspec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    let zone = (wspec.start_zone, start.0, start.1, start.2, start.3);
    let specs: Vec<CharSpec> = (0..sc.bots)
        .map(|i| {
            let mut s = wspec.clone();
            // letters only, at most 15, never three of one in a row (the name filter)
            s.name = format!("Sc{}t{}x", letter(i), sc.tag);
            s
        })
        .collect();
    // the scenario's rows first (they clone a stock NPC), then the zone's own NPCs go
    let mut setup: Vec<String> = vec![];
    if !sc.npcs.is_empty() {
        setup.extend(npc_templates());
        for n in &sc.npcs {
            setup.extend(npc_sql(n, start));
        }
    }
    setup.extend(sc.setup.iter().cloned());
    if !sc.keep_npcs {
        setup.push(format!(
            "DELETE FROM spawn2 WHERE zone = '{short}' AND id < 99000000"
        ));
    }
    // EQBOT_SOCIAL_LOG_CATS="3, 80": the C++ zone logs these categories (3 aggro, 80 hate list) to its log folder
    if let Ok(cats) = std::env::var("EQBOT_SOCIAL_LOG_CATS") {
        setup.push(format!(
            "UPDATE logsys_categories SET log_to_file = 3 WHERE log_category_id IN ({cats})"
        ));
    }
    for q in &setup {
        let q = q.replace("{zone}", &short);
        conn.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    eprintln!(
        "diff_social {}: start zone {short}, {} bots",
        sc.tag, sc.bots
    );
    let only = std::env::var("EQBOT_SOCIAL_ONLY").unwrap_or_default();

    // ---- C++
    let tmp = std::env::temp_dir().join(format!("eqbot-cpp-{}-s{}", std::process::id(), sc.tag));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let patches = Path::new(src).join("utils/patches");
    write_quests(&format!("s{}", sc.tag), &tmp, &short);
    for t in sc.restore {
        conn.query_drop(format!("DROP TABLE IF EXISTS zzbak_{t}"))
            .await
            .unwrap();
        conn.query_drop(format!("CREATE TABLE zzbak_{t} AS SELECT * FROM {t}"))
            .await
            .unwrap();
    }
    let cpp_run = if only == "rust" {
        StackRun::default()
    } else {
        let cpp = start_cpp(Path::new(bin), &tmp, c, scratch, &patches, 1, false);
        stack_run(
            sc,
            "C++",
            cpp.cfg.clone(),
            &specs,
            (sp.clone(), String::new()),
            zone,
            scratch,
        )
        .await
    };
    if std::env::var("EQBOT_SOCIAL_KEEP").is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    for t in sc.restore {
        conn.query_drop(format!("DELETE FROM {t}")).await.unwrap();
        conn.query_drop(format!("INSERT INTO {t} SELECT * FROM zzbak_{t}"))
            .await
            .unwrap();
    }

    // ---- Rust
    let rust_run = if only == "cpp" {
        StackRun::default()
    } else {
        let kind = format!("s{}", sc.tag);
        let rust = start_rust(&kind, 0, &wspec, &short, c, scratch, &sp, &mut conn).await;
        let r = stack_run(
            sc,
            "Rust",
            rust.cfg.clone(),
            &specs,
            (sp.clone(), rust.prefix.clone()),
            zone,
            scratch,
        )
        .await;
        rust.world_task.abort();
        let _ = std::fs::remove_dir_all(&rust.ztmp);
        r
    };
    (cpp_run, rust_run)
}

#[allow(clippy::too_many_arguments)]
async fn stack_run(
    sc: &Scenario,
    stack: &'static str,
    cfg: Config,
    specs: &[CharSpec],
    db: (mysql_async::Pool, String),
    zone: (u32, f32, f32, f32, f32),
    scratch: &str,
) -> StackRun {
    let mut out = StackRun::default();
    let mut ctx = Ctx {
        stack,
        bots: vec![],
        names: vec![],
        caps: vec![],
        cuts: vec![],
        labels: vec![],
        notes: vec![],
        db: db.clone(),
        settle_ms: sc.settle_ms,
    };
    let ready: Result<(), String> = async {
        for (i, spec) in specs.iter().enumerate() {
            let mut cfg = cfg.clone();
            let cap = Capture::default();
            cfg.capture = Some(cap.clone());
            cfg.timeout = Duration::from_secs(30);
            let mut bot = None;
            let mut last = String::new();
            for _ in 0..3 {
                let mut b = match Bot::connect(cfg.clone()).await {
                    Ok(b) => b,
                    Err(e) => {
                        last = format!("connect: {e}");
                        continue;
                    }
                };
                match b.login(&format!("sc{}{i}", sc.tag), "botpass").await {
                    Ok(_) => {
                        bot = Some(b);
                        break;
                    }
                    Err(e) => last = format!("login: {e}"),
                }
            }
            let mut bot = bot.ok_or(last)?;
            bot.create_character(spec)
                .await
                .map_err(|e| format!("create: {e}"))?;
            {
                let mut c = db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
                let (zid, x, y, z, h) = zone;
                let p = &db.1;
                let name = &spec.name;
                let mut qs = vec![
                    format!(
                        "UPDATE {p}character_data SET level = {}, cur_hp = 999999, mana = 999999, endurance = 999999, zone_id = {zid}, zone_instance = 0, \
                         x = {x}, y = {y}, z = {z}, heading = {h} WHERE name = '{name}'",
                        sc.level
                    ),
                    format!(
                        "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT cd.id, sc.skill_id, sc.cap FROM {p}character_data cd \
                         JOIN {p}skill_caps sc ON sc.class_id = cd.class AND sc.level = cd.level WHERE cd.name = '{name}'"
                    ),
                    format!(
                        "UPDATE {p}character_data SET gm = {} WHERE name = '{name}'",
                        u32::from(sc.status > 0)
                    ),
                    format!(
                        "UPDATE {p}account SET status = {} WHERE id = (SELECT account_id FROM {p}character_data WHERE name = '{name}')",
                        sc.status
                    ),
                ];
                qs.extend((sc.per_bot)(p, name, i));
                for q in qs {
                    c.query_drop(&q)
                        .await
                        .map_err(|e| format!("seed {q}: {e}"))?;
                }
            }
            if sc.status > 0 {
                // the Rust world reads the account's status at the login: log in again after it was set
                drop(bot);
                tokio::time::sleep(Duration::from_millis(500)).await;
                bot = Bot::connect(cfg.clone())
                    .await
                    .map_err(|e| format!("connect again: {e}"))?;
                bot.login(&format!("sc{}{i}", sc.tag), "botpass")
                    .await
                    .map_err(|e| format!("login again: {e}"))?;
            }
            bot.enter_world(&spec.name)
                .await
                .map_err(|e| format!("enter_world: {e}"))?;
            tokio::time::sleep(Duration::from_millis(1500)).await;
            ctx.names.push(spec.name.clone());
            ctx.caps.push(cap);
            ctx.bots.push(bot);
        }
        Ok(())
    }
    .await;
    let mut err = ready.err();
    if err.is_none() {
        ctx.step("~entered").await;
        err = (sc.script)(&mut ctx).await.err();
    }
    // the last packets, then camp: the rows are written at camp
    ctx.step("~end").await;
    for b in &ctx.bots {
        let _ = b.camp(Duration::from_secs(25)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let extra: Vec<&str> = sc.dump.to_vec();
    out.rows = dump(&db.0, scratch, &db.1, &extra).await;
    // cut the captures into steps
    let mut from = vec![0usize; ctx.caps.len()];
    for (k, label) in ctx.labels.iter().enumerate() {
        let mut per_bot = vec![];
        for (j, cap) in ctx.caps.iter().enumerate() {
            let cap = cap.lock().unwrap();
            let to = ctx.cuts[k][j].min(cap.len());
            let slice: Vec<Captured> = cap[from[j].min(to)..to].to_vec();
            from[j] = to;
            per_bot.push(diff::trace(&slice));
        }
        out.steps.push((label.clone(), per_bot));
    }
    out.notes = ctx.notes.clone();
    out.err = err;
    drop(ctx);
    out
}

/// Masks of this module: what may differ in these scenarios besides the ones of `masks()`.
pub fn social_masks() -> Vec<Mask> {
    let mut m = masks();
    m.push(Mask {
        op: "OP_TaskDescription",
        from: 0,
        len: 0,
        after_name: false,
        custom: Some(blank_task_start_time),
        why: "the time the task was accepted, on each stack's own clock",
    });
    m
}

/// OP_TaskDescription: header (17 bytes), the title, then duration, duration code and the start time.
fn blank_task_start_time(b: &mut [u8]) {
    let Some(end) = b.get(17..).and_then(|t| t.iter().position(|&c| c == 0)) else {
        return;
    };
    let at = 17 + end + 1 + 8;
    for x in b.iter_mut().skip(at).take(4) {
        *x = 0;
    }
}

/// gm_commands/guild.cpp passes `DeleteGuild()` and `GetGuildNameByID()` to one `fmt::format` call, so C++ orders them
/// in no defined way: GCC on arm64 (CI and the server's platform, what Rust does) deletes first and names the guild
/// "Invalid Guild"; GCC on x86_64 reads the name first. Off arm64 the C++ line is read as the arm64 build writes it.
fn name_read_after_the_delete(e: &mut diff::Entry) {
    const SAID: &[u8] = b"Guild Successfully Deleted | Name: ";
    if e.op != "OP_SpecialMesg" {
        return;
    }
    let Some(from) = e.body.windows(SAID.len()).position(|w| w == SAID) else {
        return;
    };
    let from = from + SAID.len();
    if let Some(len) = e.body[from..].windows(2).position(|w| w == b" (") {
        e.body.splice(from..from + len, *b"Invalid Guild");
    }
}

/// Compare the two runs; returns the number of differences nobody explains.
pub fn judge(
    tag: &str,
    sc_ignore: &[&str],
    open: &[&str],
    cpp: &StackRun,
    rust: &StackRun,
) -> usize {
    let masks = social_masks();
    let mut bad = 0;
    eprintln!(
        "diff_social {tag}: C++ error {:?}, Rust error {:?}",
        cpp.err, rust.err
    );
    for (i, (label, bots_c)) in cpp.steps.iter().enumerate() {
        let Some((_, bots_r)) = rust.steps.get(i) else {
            eprintln!("diff_social {tag} {label}: the Rust run has no such step");
            bad += 1;
            continue;
        };
        let judged = !label.starts_with('~');
        let is_open = open.contains(&label.as_str());
        let mut step_bad = 0;
        for (j, (a, b)) in bots_c.iter().zip(bots_r).enumerate() {
            let keep = |e: &&diff::Entry| {
                !e.sent
                    && e.link == "zone"
                    && !NOISE.contains(&e.op.as_str())
                    && (label.contains("join") || !TIMED.contains(&e.op.as_str()))
                    && !sc_ignore.contains(&e.op.as_str())
            };
            let mut a: Vec<diff::Entry> = a.iter().filter(keep).cloned().collect();
            let mut b: Vec<diff::Entry> = b.iter().filter(keep).cloned().collect();
            // the doors of the zone-in come in the standard library's order, a door at a time as a set
            super::split_doors(&mut a);
            super::split_doors(&mut b);
            if !cfg!(target_arch = "aarch64") {
                a.iter_mut().for_each(name_read_after_the_delete);
            }
            let rep = diff::compare(&a, &b, &masks, super::UNORDERED);
            let mut line = vec![];
            for (k, d) in &rep.ops {
                let bad_op = d.unexplained.len() + d.count_a.abs_diff(d.count_b);
                line.push(format!(
                    "{}{} {}/{}",
                    if bad_op > 0 { "!" } else { "" },
                    k.rsplit(' ').next().unwrap_or(k),
                    d.count_a,
                    d.count_b
                ));
                if bad_op > 0 {
                    // the order the packets came in: first word of each and the first name's first letters, both sides
                    let seq = |v: &[diff::Entry]| -> String {
                        let op = k.rsplit(' ').next().unwrap_or(k);
                        v.iter()
                            .filter(|e| e.op == op)
                            .map(|e| {
                                let w = e
                                    .body
                                    .get(0..4)
                                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                                let n: String = e
                                    .body
                                    .get(4..)
                                    .unwrap_or(&[])
                                    .iter()
                                    .take_while(|&&c| c != 0)
                                    .take(8)
                                    .map(|&c| c as char)
                                    .filter(|c| c.is_ascii_graphic())
                                    .collect();
                                format!("{w}:{}:{}", e.body.len(), n.chars().last().unwrap_or(' '))
                            })
                            .collect::<Vec<_>>()
                            .join(" ")
                    };
                    eprintln!(
                        "diff_social {tag} [{label}] bot {j} {k} order (word:len:lastletter) C++ [{}] Rust [{}]",
                        seq(&a),
                        seq(&b)
                    );
                }
                {
                    // the text of the first packet of each side (messages), printable bytes only
                    let op = k.rsplit(' ').next().unwrap_or(k);
                    let text = |v: &[diff::Entry]| -> String {
                        v.iter()
                            .filter(|e| e.op == op)
                            .take(2)
                            .map(|e| {
                                e.body
                                    .iter()
                                    .map(|&c| {
                                        if (32..127).contains(&c) {
                                            c as char
                                        } else {
                                            '.'
                                        }
                                    })
                                    .collect::<String>()
                            })
                            .collect::<Vec<_>>()
                            .join(" | ")
                    };
                    if !d.unexplained.is_empty() {
                        eprintln!(
                            "diff_social {tag} [{label}] bot {j} {op} text C++ [{}] Rust [{}]",
                            text(&a),
                            text(&b)
                        );
                    }
                }
                for (n, off, la, lb, ha, hb) in &d.unexplained {
                    eprintln!(
                        "diff_social {tag} [{label}] bot {j} {k} #{n}: first difference at {off:?}, C++ {la} bytes {ha}, Rust {lb} bytes {hb}"
                    );
                }
            }
            eprintln!(
                "diff_social {tag} [{label}] bot {j} (C++/Rust): {}",
                line.join(" ")
            );
            if judged {
                step_bad += rep.unexplained();
            }
            if let Ok(dir) = std::env::var("EQBOT_SOCIAL_DUMP") {
                for (k, d) in &rep.ops {
                    if d.unexplained.is_empty() {
                        continue;
                    }
                    let op = k.rsplit(' ').next().unwrap_or(k);
                    for (side, v) in [("cpp", &a), ("rust", &b)] {
                        if let Some(e) = v.iter().find(|e| e.op == op) {
                            let _ = std::fs::write(
                                Path::new(&dir).join(format!("{tag}-{label}-{j}-{op}-{side}.bin")),
                                &e.body,
                            );
                        }
                    }
                }
            }
        }
        if is_open {
            if step_bad == 0 {
                eprintln!(
                    "diff_social {tag} [{label}] is listed as open and agrees: take it off the list"
                );
                bad += 1;
            } else {
                eprintln!("diff_social {tag} [{label}] OPEN: {step_bad} known differences");
            }
        } else {
            bad += step_bad;
        }
    }
    for (k, v) in &cpp.notes {
        match rust.notes.iter().find(|(rk, _)| rk == k) {
            Some((_, rv)) if rv == v => {}
            Some((_, rv)) => {
                eprintln!("diff_social {tag} note {k}: C++ {v:?}, Rust {rv:?}");
                bad += 1;
            }
            None => {
                eprintln!("diff_social {tag} note {k}: C++ {v:?}, Rust none");
                bad += 1;
            }
        }
    }
    for (k, v) in &rust.notes {
        if !cpp.notes.iter().any(|(ck, _)| ck == k) {
            eprintln!("diff_social {tag} note {k}: C++ none, Rust {v:?}");
            bad += 1;
        }
    }
    // the time a task was accepted is the stacks' own clock
    let mut volatile = VOLATILE_COLS.to_vec();
    volatile.extend([
        "acceptedtime",
        "accepted_time",
        // what a fight does to the character
        "cur_hp",
        "mana",
        "endurance",
    ]);
    let rows = diff::compare_rows(&cpp.rows, &rust.rows, &volatile);
    for r in &rows {
        eprintln!("diff_social {tag} rows: {r}");
    }
    bad + rows.len()
}

/// Run a scenario and fail on any difference no mask explains (or when either stack failed to finish).
pub fn agree(sc: Scenario) {
    let tag = sc.tag;
    let ignore = sc.ignore;
    let open = sc.open;
    let Some((cpp, rust)) = play(sc) else { return };
    let bad = judge(tag, ignore, open, &cpp, &rust);
    if std::env::var("EQBOT_SOCIAL_ONLY").is_ok() {
        return;
    }
    assert!(
        cpp.err.is_none() && rust.err.is_none(),
        "diff_social {tag}: a scenario failed: C++ {:?}, Rust {:?}",
        cpp.err,
        rust.err
    );
    assert_eq!(
        bad, 0,
        "diff_social {tag}: {bad} differences no mask explains"
    );
}

/// A body of `n` zero bytes with names at the given offsets (the fixed 64 byte name fields of the RoF2 structs).
pub fn body(n: usize, names: &[(usize, &str)]) -> Vec<u8> {
    let mut b = vec![0u8; n];
    for (off, s) in names {
        let s = s.as_bytes();
        b[*off..*off + s.len().min(63)].copy_from_slice(&s[..s.len().min(63)]);
    }
    b
}
