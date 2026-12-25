//! The vanilla C++ servers and the Rust servers under the same bot load, one after the other on the same
//! machine and database content: the soak loop's latencies and failures, and the memory and CPU time of
//! every server process. Writes `compare_<time>.md` / `.json` (crates/eq-bot/COMPARE.md says how to run it
//! and how to read the result).
//!
//! Both stacks run as programs, each from a folder of its own with the same `eqemu_config.json` and
//! `login.json`, against a scratch database of its own (`test_eqbot_cmp_<pid>_<side>`, a copy of the
//! source database's content with no characters or accounts), dropped at the end. Nothing of the server
//! folder is started, stopped or written; every port is a free loopback port.
//!
//! - `EQEMU_SERVER_DIR`: the server folder whose `eqemu_config.json` names the source database (read)
//! - `EQBOT_CPP_BIN` and `EQBOT_CPP_SRC`: the C++ build and its source tree, as for `diff_cpp`. Without
//!   them only the Rust side runs (a baseline, and a check of the harness)
//! - `EQBOT_RUST_BIN`: a folder with `rust-login`, `rust-world` and `rust-zone`; without it they are
//!   built here with `cargo build --release`
//! - `EQBOT_COMPARE_BOTS` (10), `EQBOT_COMPARE_SECS` (300), `EQBOT_COMPARE_ZONES` (zone processes, 3),
//!   `EQBOT_COMPARE_STEPS` (step names, comma separated; default `StepKind::COMPARABLE`),
//!   `EQBOT_COMPARE_OUT` (the report folder; default the soak's)

use std::io::{Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eq_bot::CharSpec;
use eq_bot::compare::{Comparison, Side};
use eq_bot::procstat::{Sampler, Watched};
use eq_bot::soak::{AfterCreate, MultiBotRunner, ServerLogCollector, SoakConfig, StepKind};
use mysql_async::prelude::Queryable;

const KEY: &str = "eqbotcomparekey";

/// Tables copied empty: what players write (the same list as diff_cpp's).
const EMPTY_PREFIX: &[&str] = &[
    "character_",
    "account",
    "inventory",
    "guild",
    "data_buckets",
    "login_",
    "player_event",
    "trader",
    "sharedbank",
    "bot_",
    "group_",
    "raid_",
    "instance_list_player",
    "mail",
    "ucs",
    "petitions",
    "chatchannel",
    "buyer",
    "gm_ips",
    "ip_exemptions",
    "hackers",
    "reports",
    "eventlog",
    "zone_flags",
    "adventure",
    "saylink",
    "completed_tasks",
    "completed_shared",
    "tasks_",
    "shared_task",
    "dynamic_zone",
    "expedition",
    "respawn_times",
    "spawn2_disabled",
    "faction_values",
    "timers",
    "object_contents",
    "quest_",
    "keyring",
    "discovered_items",
    "lfguild",
    "player_titlesets",
    "titles",
    "merchantlist_temp",
    "traps",
    "tradeskill_recipe_entries_temp",
    "zone_state",
];

/// The weapon skills and offense a new character fights with (1H blunt, 1H slashing, piercing, hand to
/// hand, offense): at 100, as the soak sets them, so the combat step measures the server and not the dice.
const COMBAT_SKILLS: &[u32] = &[0, 1, 36, 28, 33];

mod crowd;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Cpp,
    Rust,
    /// `rust-server`: login, world and the zones as threads of one process
    Host,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Cpp => "C++",
            Kind::Rust => "Rust",
            Kind::Host => "rust-server",
        }
    }
    fn tag(self) -> &'static str {
        match self {
            Kind::Cpp => "cpp",
            Kind::Rust => "rust",
            Kind::Host => "host",
        }
    }
    /// The program of a role ("login", "world", "zone").
    fn exe(self, role: &str) -> String {
        let base = match (self, role) {
            (Kind::Cpp, "login") => "loginserver",
            (Kind::Cpp, r) => r,
            (Kind::Host, _) => return format!("rust-server{}", std::env::consts::EXE_SUFFIX),
            (Kind::Rust, r) => return format!("rust-{r}{}", std::env::consts::EXE_SUFFIX),
        };
        format!("{base}{}", std::env::consts::EXE_SUFFIX)
    }
}

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_udp() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
fn free_tcp() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Creds {
    host: String,
    port: u16,
    user: String,
    pass: String,
    db: String,
}

fn creds(dir: &str) -> Creds {
    let j: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/eqemu_config.json")).unwrap())
            .unwrap();
    let d = &j["server"]["database"];
    let s = |k: &str| match &d[k] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    Creds {
        host: s("host"),
        port: s("port").parse().unwrap_or(3306),
        user: s("username"),
        pass: s("password"),
        db: s("db"),
    }
}

fn pool(c: &Creds, db: &str) -> mysql_async::Pool {
    mysql_async::Pool::new(eq_db_repos::conn::opts(
        &c.host, c.port, &c.user, &c.pass, db,
    ))
}

/// A pool of the harness itself, kept small so that its connections do not stand for the server's in the
/// database's connection count (the scaling run reads that count).
fn small_pool(c: &Creds, db: &str) -> mysql_async::Pool {
    mysql_async::Pool::new(
        mysql_async::OptsBuilder::from_opts(eq_db_repos::conn::opts(
            &c.host, c.port, &c.user, &c.pass, db,
        ))
        .pool_opts(
            mysql_async::PoolOpts::default()
                .with_constraints(mysql_async::PoolConstraints::new(1, 6).unwrap()),
        ),
    )
}

fn env_num(k: &str, default: u64) -> u64 {
    std::env::var(k)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// Copies the source database's tables into `scratch`: content whole, what players write empty; then
/// lets `class` reach 100 in the combat skills at the first levels (as the soak does), before any
/// server reads the skill caps.
async fn seed(admin: &mysql_async::Pool, src: &str, scratch: &str, class: u32) {
    assert!(scratch.starts_with("test_eqbot_cmp_"));
    let mut c = admin.get_conn().await.unwrap();
    c.query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
        .await
        .unwrap();
    c.query_drop(format!("CREATE DATABASE {scratch}"))
        .await
        .unwrap();
    c.query_drop("SET SESSION foreign_key_checks = 0")
        .await
        .unwrap();
    let tables: Vec<String> = c
        .query(format!(
            "SELECT table_name FROM information_schema.tables WHERE table_schema='{src}' AND table_type='BASE TABLE' AND table_name NOT LIKE 'zz%'"
        ))
        .await
        .unwrap();
    for t in tables {
        c.query_drop(format!("CREATE TABLE {scratch}.`{t}` LIKE {src}.`{t}`"))
            .await
            .unwrap();
        if t.ends_with("_reference") || EMPTY_PREFIX.iter().any(|p| t.starts_with(p)) {
            continue;
        }
        c.query_drop(format!(
            "INSERT INTO {scratch}.`{t}` SELECT * FROM {src}.`{t}`"
        ))
        .await
        .unwrap();
    }
    let ruleset: Option<u32> = c
        .query_first(format!(
            "SELECT ruleset_id FROM {scratch}.rule_sets WHERE name = 'default'"
        ))
        .await
        .unwrap();
    for (name, value) in RULES {
        c.exec_drop(
            format!(
                "INSERT INTO {scratch}.rule_values (ruleset_id, rule_name, rule_value, notes) VALUES (?, ?, ?, '') \
                 ON DUPLICATE KEY UPDATE rule_value = VALUES(rule_value)"
            ),
            (ruleset.unwrap_or(1), name, value),
        )
        .await
        .unwrap();
    }
    for skill in COMBAT_SKILLS {
        for level in 1..=10 {
            c.query_drop(format!(
                "DELETE FROM {scratch}.skill_caps WHERE skill_id = {skill} AND class_id = {class} AND level = {level}"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "INSERT INTO {scratch}.skill_caps (skill_id, class_id, level, cap, class_) VALUES ({skill}, {class}, {level}, 100, {class})"
            ))
            .await
            .unwrap();
        }
    }
}

/// Rules both stacks run with, written to the scratch database's default rule set (the soak sets the
/// same in its zones): a dynamic zone whose zone shuts down keeps its process (otherwise the process
/// ends, which the report would count as a crash, and the stack has one zone process less), and a bot
/// that drops is not kept in the zone as linkdead.
const RULES: &[(&str, &str)] = &[
    ("Zone:KillProcessOnDynamicShutdown", "false"),
    ("Zone:ClientLinkdeadMS", "0"),
];

/// A new character's combat skills at 100 (the caps were raised in [`seed`]).
fn after_create(pool: mysql_async::Pool) -> AfterCreate {
    Arc::new(move |name: String| {
        let pool = pool.clone();
        Box::pin(async move {
            let Ok(mut c) = pool.get_conn().await else {
                return;
            };
            let id: Option<u32> = c
                .exec_first("SELECT id FROM character_data WHERE name = ?", (name,))
                .await
                .unwrap_or(None);
            let Some(id) = id else { return };
            for skill in COMBAT_SKILLS {
                let _ = c
                    .exec_drop(
                        "REPLACE INTO character_skills (id, skill_id, value) VALUES (?, ?, 100)",
                        (id, skill),
                    )
                    .await;
            }
        })
    })
}

/// The character every bot creates: the first race and class (a warrior if there is one) that starts
/// in the soak's start zone, with its point allocation.
async fn pick_spec(c: &mut mysql_async::Conn, start_zone: u32) -> CharSpec {
    let r: (u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32) = c
        .exec_first(
            "SELECT c.race, c.class, c.deity, c.start_zone, a.base_str, a.base_dex, a.base_agi, a.base_sta, \
             a.base_int, a.base_wis, a.base_cha \
             FROM char_create_combinations c \
             JOIN char_create_point_allocations a ON a.id = c.allocation_id \
             WHERE c.start_zone = ? ORDER BY c.class <> 1, c.race, c.class, c.deity LIMIT 1",
            (start_zone,),
        )
        .await
        .unwrap()
        .expect("a race and class that starts in the soak's start zone");
    CharSpec {
        name: String::new(),
        race: r.0,
        class: r.1,
        deity: r.2,
        start_zone: r.3,
        gender: 0,
        stats: [r.4, r.5, r.6, r.7, r.8, r.9, r.10],
    }
}

/// The Rust programs: `EQBOT_RUST_BIN`, else a release build of this tree.
fn rust_bin() -> PathBuf {
    if let Ok(d) = std::env::var("EQBOT_RUST_BIN") {
        return d.into();
    }
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "build",
            "--release",
            "-p",
            "rust-login",
            "-p",
            "rust-world",
            "-p",
            "rust-zone",
            "--message-format=json",
        ])
        .stderr(Stdio::inherit())
        .output()
        .expect("run cargo");
    assert!(out.status.success(), "cargo build --release of the servers");
    let exe = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|j| j["target"]["name"] == "rust-zone")
        .find_map(|j| j["executable"].as_str().map(PathBuf::from))
        .expect("rust-zone executable path");
    exe.parent().unwrap().to_path_buf()
}

/// What the build is: the commit of this tree for Rust, the folder for C++.
fn describe(kind: Kind, bin: &Path) -> String {
    match kind {
        Kind::Rust | Kind::Host => {
            let sha = Command::new("git")
                .args(["rev-parse", "--short", "HEAD"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            format!("rust-eqemu {sha}, release build ({})", bin.display())
        }
        Kind::Cpp => format!("upstream EQEmu, the build in {}", bin.display()),
    }
}

fn machine() -> String {
    let cpus = std::thread::available_parallelism().map_or(0, |n| n.get());
    format!(
        "{} {}, {cpus} CPUs",
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// Copies new lines of the stack's log files into the collector the soak scans for errors.
struct Tail {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Tail {
    fn start(files: Vec<(String, PathBuf)>, logs: ServerLogCollector) -> Tail {
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut pos = vec![0u64; files.len()];
            let mut rest = vec![String::new(); files.len()];
            loop {
                let last = st.load(Ordering::Relaxed);
                for (i, (name, path)) in files.iter().enumerate() {
                    let Ok(mut f) = std::fs::File::open(path) else {
                        continue;
                    };
                    if f.seek(SeekFrom::Start(pos[i])).is_err() {
                        continue;
                    }
                    let mut buf = Vec::new();
                    if f.read_to_end(&mut buf).is_err() {
                        continue;
                    }
                    pos[i] += buf.len() as u64;
                    rest[i].push_str(&String::from_utf8_lossy(&buf));
                    while let Some(n) = rest[i].find('\n') {
                        let line: String = rest[i].drain(..=n).collect();
                        logs.push(format!("[{name}] {}", line.trim_end()));
                    }
                }
                if last {
                    break;
                }
                eq_clock::real::thread_sleep(Duration::from_millis(500));
            }
        });
        Tail {
            stop,
            thread: Some(thread),
        }
    }

    fn finish(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A server program's command. With `EQBOT_COMPARE_SERVER_CPUS` (a `taskset -c` list, Linux) the servers run on
/// those CPUs only, so the bots and the database keep the others; `taskset` execs, so the pid stays the server's.
fn server_command(exe: &Path) -> Command {
    match std::env::var("EQBOT_COMPARE_SERVER_CPUS") {
        Ok(cpus) if cfg!(target_os = "linux") && !cpus.is_empty() => {
            let mut c = Command::new("taskset");
            c.arg("-c").arg(cpus).arg(exe);
            c
        }
        _ => Command::new(exe),
    }
}

fn count_in(path: &Path, needle: &str) -> usize {
    std::fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).matches(needle).count())
        .unwrap_or(0)
}

async fn wait_until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = eq_clock::real::now() + Duration::from_secs(secs);
    while !f() {
        assert!(eq_clock::real::now() < end, "{what} within {secs} s");
        eq_bot::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What `rust-server` is started with: the zones that are always up, and the port the zones' metrics follow.
struct HostPlan {
    zones: Vec<String>,
    metrics_port: u16,
}

struct Stack {
    world_udp: u16,
    login_udp: u16,
    procs: Vec<(String, Guard)>,
    logs: Vec<(String, PathBuf)>,
    ready_ms: u64,
}

/// Starts the login server, world and `zones` sleeping zone processes of `kind` in `tmp`, and waits
/// until world is registered with the login server and every zone process with world.
#[allow(clippy::too_many_arguments)] // one stack, started the way the run names
async fn start(
    kind: Kind,
    bin: &Path,
    tmp: &Path,
    c: &Creds,
    db: &str,
    zones: usize,
    patches: Option<&Path>,
    host: Option<&HostPlan>,
    metrics: Option<u16>,
) -> Stack {
    assert_eq!(
        eq_clock::speed(),
        1,
        "the compared servers run in real time (docs/adr/0005-test-clock.md)"
    );
    std::fs::create_dir_all(tmp.join("logs")).unwrap();
    if let Some(p) = patches {
        for f in std::fs::read_dir(p).unwrap().flatten() {
            let n = f.file_name();
            if n.to_string_lossy().ends_with(".conf") {
                std::fs::copy(f.path(), tmp.join(n)).unwrap();
            }
        }
    }
    // the C++ zone refuses to start without a quest plugin that mentions CheckHandin (even with no Lua/Perl)
    for d in [
        "lua_modules",
        "plugins",
        "quests/plugins",
        "quests/lua_modules",
    ] {
        std::fs::create_dir_all(tmp.join(d)).unwrap();
        std::fs::write(tmp.join(d).join("stub.txt"), "CheckHandin").unwrap();
    }
    let (ltcp, sod, wudp, wtcp, ports) =
        (free_tcp(), free_udp(), free_udp(), free_tcp(), free_udp());
    let mut dbj = serde_json::json!({"host": c.host, "port": c.port.to_string(), "username": c.user,
        "password": c.pass, "db": db});
    // EQBOT_SCALE_POOL_MAX: `server.database.pool_max`, the most connections each zone thread opens
    if let (Some(_), Ok(m)) = (host, std::env::var("EQBOT_SCALE_POOL_MAX")) {
        dbj["pool_max"] = m.into();
    }
    let cfg = serde_json::json!({"server": {
        "zones": {"defaultstatus": "0", "ports": {"low": ports.to_string(), "high": (ports + 2 * zones as u16 + 9).to_string()}},
        "world": {"address": "127.0.0.1", "localaddress": "127.0.0.1", "bind_address": "127.0.0.1",
                  "tcp": {"ip": "127.0.0.1", "port": wtcp.to_string()},
                  "telnet": {"ip": "127.0.0.1", "port": free_tcp().to_string(), "enabled": "false"},
                  "api": {"enabled": false}, "key": KEY, "shortname": "cmp", "longname": "Comparison World",
                  "loginserver1": {"host": "127.0.0.1", "port": ltcp.to_string(), "account": "", "password": "", "legacy": "0"}},
        "database": dbj, "qsdatabase": dbj,
        "ucs": {"host": "127.0.0.1", "port": free_tcp().to_string()},
        "directories": {"shared_memory": "shared/", "logs": "logs/", "maps": "maps/", "quests": "quests/"}}});
    let mut cfg = cfg;
    if let Some(h) = host {
        // no sleeping spares: the zones the bots use are static, so every zone thread has its zone from the start
        cfg["server"]["host"] = serde_json::json!({"static_zones": h.zones, "spare_zones": 0,
            "ucs": false, "queryserv": false, "login": true});
        cfg["server"]["metrics"] = serde_json::json!({"port": h.metrics_port.to_string()});
    }
    if let Some(p) = metrics {
        cfg["server"]["metrics"] = serde_json::json!({"port": p.to_string()});
    }
    std::fs::write(tmp.join("eqemu_config.json"), cfg.to_string()).unwrap();
    let login = serde_json::json!({
        "database": {"host": c.host, "port": c.port, "db": db, "user": c.user, "password": c.pass},
        "account": {"auto_create_accounts": true},
        "worldservers": {"unregistered_allowed": true},
        "web_api": {"enabled": false},
        "security": {"mode": 14},
        "general": {"listen_port": ltcp, "bind_address": "127.0.0.1"},
        "client_configuration": {"titanium_port": free_udp(), "sod_port": sod, "larion_port": free_udp(),
                                 "display_expansions": true, "max_expansions_mask": 524287}});
    std::fs::write(tmp.join("login.json"), login.to_string()).unwrap();
    let sodconf = include_str!("../../loginserver/tests/sod_opcodes.conf");
    for f in [
        "login_opcodes.conf",
        "login_opcodes_sod.conf",
        "login_opcodes_larion.conf",
    ] {
        std::fs::write(tmp.join(f), sodconf).unwrap();
    }

    let t0 = eq_clock::real::now();
    if kind == Kind::Cpp {
        // the C++ zone reads items and spells from shared memory: part of its start
        let exe = format!("shared_memory{}", std::env::consts::EXE_SUFFIX);
        let st = server_command(&bin.join(&exe))
            .current_dir(tmp)
            .stdout(Stdio::from(
                std::fs::File::create(tmp.join("shared_memory.log")).unwrap(),
            ))
            .stderr(Stdio::null())
            .status()
            .unwrap_or_else(|e| panic!("run {exe}: {e}"));
        assert!(
            st.success(),
            "{exe} (see {}/shared_memory.log)",
            tmp.display()
        );
    }
    let mut procs = Vec::new();
    let mut logs = Vec::new();
    let mut spawn = |role: &str, name: String, args: &[&str]| {
        let path = tmp.join(format!("{name}.log"));
        let log = std::fs::File::create(&path).unwrap();
        let exe = bin.join(kind.exe(role));
        let child = server_command(&exe)
            .args(args)
            .current_dir(tmp)
            .env("EQEMU_WORLD_UDP_PORT", wudp.to_string())
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap_or_else(|e| panic!("start {}: {e}", exe.display()));
        logs.push((name.clone(), path.clone()));
        procs.push((name, Guard(child)));
        path
    };
    spawn(
        if host.is_some() { "server" } else { "login" },
        if host.is_some() { "server" } else { "login" }.into(),
        &[],
    );
    wait_until(
        &format!("{} login server listening", kind.label()),
        60,
        || std::net::TcpStream::connect(("127.0.0.1", ltcp)).is_ok(),
    )
    .await;
    let world_log = match host {
        Some(_) => tmp.join("server.log"),
        None => spawn("world", "world".into(), &[]),
    };
    wait_until(
        &format!("{} world connected to the login server", kind.label()),
        120,
        || count_in(&world_log, "Connected to Loginserver") > 0,
    )
    .await;
    for i in 1..=if host.is_some() { 0 } else { zones } {
        let arg = format!("dynamic_cmp{i}");
        spawn("zone", format!("zone{i}"), &[arg.as_str()]);
    }
    // a zone process is free for world to boot a zone on once world gave it its port
    wait_until(
        &format!("{} zones registered with world", kind.label()),
        120,
        || count_in(&world_log, "Auto zone port configuration") >= zones,
    )
    .await;
    let ready_ms = t0.elapsed().as_millis() as u64;
    Stack {
        world_udp: wudp,
        login_udp: sod,
        procs,
        logs,
        ready_ms,
    }
}

struct Plan {
    bots: usize,
    secs: u64,
    zones: usize,
    steps: Vec<StepKind>,
    out: PathBuf,
}

async fn run_side(
    kind: Kind,
    bin: &Path,
    patches: Option<&Path>,
    c: &Creds,
    plan: &Plan,
    spec: &CharSpec,
) -> Side {
    let scratch = format!("test_eqbot_cmp_{}_{}", std::process::id(), kind.tag());
    let admin = pool(c, &c.db);
    seed(&admin, &c.db, &scratch, spec.class).await;
    let tmp = std::env::temp_dir().join(format!(
        "eqbot-compare-{}-{}",
        std::process::id(),
        kind.tag()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    let stack = start(
        kind, bin, &tmp, c, &scratch, plan.zones, patches, None, None,
    )
    .await;
    eprintln!(
        "compare: {} stack ready in {} ms; {} bots for {} s",
        kind.label(),
        stack.ready_ms,
        plan.bots,
        plan.secs
    );

    let logs = ServerLogCollector::new();
    let tail = Tail::start(stack.logs.clone(), logs.clone());
    let scratch_pool = pool(c, &scratch);
    let mut cfg = SoakConfig::default_for(
        SocketAddr::from(([127, 0, 0, 1], stack.world_udp)),
        plan.bots,
        Duration::from_secs(plan.secs),
    );
    cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], stack.login_udp)));
    cfg.char_spec = spec.clone();
    cfg.steps = Some(plan.steps.clone());
    cfg.after_create = Some(after_create(scratch_pool.clone()));
    cfg.output_dir = plan.out.clone();
    let watched: Vec<Watched> = stack
        .procs
        .iter()
        .map(|(name, g)| Watched {
            name: name.clone(),
            pid: g.0.id(),
        })
        .collect();
    let sampler = Sampler::start(watched, Duration::from_secs(1));
    let soak = MultiBotRunner::new(cfg, logs).run().await;
    let procs = sampler.finish();
    tail.finish();
    drop(stack.procs);
    scratch_pool.disconnect().await.ok();
    if let Ok(mut conn) = admin.get_conn().await {
        let _ = conn
            .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
            .await;
    }
    admin.disconnect().await.ok();
    eprintln!(
        "compare: {} done: {} loops, {} findings; logs in {}",
        kind.label(),
        soak.total_loops,
        soak.findings_count,
        tmp.display()
    );
    Side {
        label: kind.label().into(),
        build: describe(kind, bin),
        ready_ms: stack.ready_ms,
        soak,
        procs,
    }
}

#[test]
#[ignore = "manual: the C++ and the Rust servers under the same bot load (crates/eq-bot/COMPARE.md)"]
fn cpp_and_rust_under_the_same_load() {
    rust_world::run_big_stack(async {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        };
        let c = creds(&dir);
        let admin = pool(&c, &c.db);
        let Ok(mut conn) = admin.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the C++ comparison");
        };
        let steps = match std::env::var("EQBOT_COMPARE_STEPS") {
            Ok(s) => s
                .split(',')
                .map(|n| {
                    StepKind::from_name(n.trim())
                        .unwrap_or_else(|| panic!("EQBOT_COMPARE_STEPS: no step {n:?}"))
                })
                .collect(),
            Err(_) => StepKind::COMPARABLE.to_vec(),
        };
        let plan = Plan {
            bots: env_num("EQBOT_COMPARE_BOTS", 10) as usize,
            secs: env_num("EQBOT_COMPARE_SECS", 300),
            zones: env_num("EQBOT_COMPARE_ZONES", 3) as usize,
            steps,
            out: std::env::var_os("EQBOT_COMPARE_OUT")
                .map(PathBuf::from)
                .unwrap_or_else(eq_bot::soak::default_output_dir),
        };
        let start_zone =
            SoakConfig::default_for(SocketAddr::from(([127, 0, 0, 1], 0)), 0, Duration::ZERO)
                .start_zone_id;
        let spec = pick_spec(&mut conn, start_zone).await;
        drop(conn);
        admin.disconnect().await.ok();

        // EQBOT_COMPARE_ONLY=cpp|rust runs one stack: scripts/compare_rounds.sh alternates them and takes medians
        let only = std::env::var("EQBOT_COMPARE_ONLY").unwrap_or_default();
        let mut sides = Vec::new();
        match (
            std::env::var("EQBOT_CPP_BIN"),
            std::env::var("EQBOT_CPP_SRC"),
        ) {
            _ if only == "rust" => {}
            (Ok(bin), Ok(src)) => {
                let patches = Path::new(&src).join("utils/patches");
                sides.push(
                    run_side(Kind::Cpp, Path::new(&bin), Some(&patches), &c, &plan, &spec).await,
                );
            }
            _ => eprintln!(
                "compare: EQBOT_CPP_BIN and EQBOT_CPP_SRC not both set: only the Rust side runs"
            ),
        }
        if only != "cpp" {
            let rust = rust_bin();
            sides.push(run_side(Kind::Rust, &rust, None, &c, &plan, &spec).await);
        }

        let cmp = Comparison {
            timestamp: sides[0].soak.timestamp.clone(),
            bots: plan.bots,
            duration_secs: plan.secs,
            steps: plan.steps.iter().map(|s| s.name().to_string()).collect(),
            machine: machine(),
            sides,
        };
        let (md, js) = cmp.save_to(&plan.out).expect("write the report");
        println!("{}", cmp.to_markdown());
        eprintln!("compare: report in {} and {}", md.display(), js.display());
        for s in &cmp.sides {
            assert!(
                s.soak.total_loops > 0,
                "{}: no bot finished a loop (logs in the temp folder named above)",
                s.label
            );
        }
    });
}

// ---- zone threads of one rust-server under load -------------------------------------------------------

/// CPU seconds per thread name of a process (Linux: `/proc/<pid>/task/*`); threads of one name are summed.
fn thread_cpu(pid: u32) -> std::collections::BTreeMap<String, f64> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(dir) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return out;
    };
    for t in dir.flatten() {
        let (Ok(name), Ok(stat)) = (
            std::fs::read_to_string(t.path().join("comm")),
            std::fs::read_to_string(t.path().join("stat")),
        ) else {
            continue;
        };
        // fields after the "(comm)": state is the first, utime and stime the 12th and 13th
        let f: Vec<&str> = stat
            .rsplit_once(')')
            .map_or("", |r| r.1)
            .split_whitespace()
            .collect();
        let ticks: f64 = [11, 12]
            .iter()
            .filter_map(|&i| f.get(i)?.parse::<f64>().ok())
            .sum();
        *out.entry(name.trim().to_string()).or_insert(0.0) += ticks / 100.0;
    }
    out
}

/// A histogram of a zone's `/metrics`: (le, cumulative count), sum seconds, count.
#[derive(Clone, Default)]
struct Hist {
    buckets: Vec<(f64, f64)>,
    sum: f64,
    count: f64,
}

impl Hist {
    fn since(&self, before: &Hist) -> Hist {
        Hist {
            buckets: self
                .buckets
                .iter()
                .zip(before.buckets.iter().chain(std::iter::repeat(&(0.0, 0.0))))
                .map(|(a, b)| (a.0, a.1 - b.1))
                .collect(),
            sum: self.sum - before.sum,
            count: self.count - before.count,
        }
    }
    fn mean_ms(&self) -> f64 {
        if self.count > 0.0 {
            self.sum / self.count * 1e3
        } else {
            0.0
        }
    }
    fn p95_ms(&self) -> f64 {
        let want = self.count * 0.95;
        self.buckets
            .iter()
            .find(|b| b.1 >= want)
            .map_or(0.0, |b| b.0 * 1e3)
    }
}

/// The series of `name` whose label set contains `label` (`kind="wall"`), from a Prometheus text body.
fn hist(body: &str, name: &str, label: &str) -> Hist {
    let mut h = Hist::default();
    for l in body
        .lines()
        .filter(|l| l.starts_with(name) && l.contains(label))
    {
        let Some((series, v)) = l.rsplit_once(' ') else {
            continue;
        };
        let v: f64 = v.parse().unwrap_or(0.0);
        if series.starts_with(&format!("{name}_bucket")) {
            let le = series
                .split("le=\"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .unwrap_or("");
            h.buckets.push((le.parse().unwrap_or(f64::INFINITY), v));
        } else if series.starts_with(&format!("{name}_sum")) {
            h.sum = v;
        } else if series.starts_with(&format!("{name}_count")) {
            h.count = v;
        }
    }
    h
}

fn scrape(port: u16) -> Option<String> {
    use std::io::Write;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    s.write_all(b"GET /metrics HTTP/1.0\r\n\r\n").ok()?;
    let mut body = String::new();
    s.read_to_string(&mut body).ok()?;
    Some(body)
}

/// Every zone's metrics: the ports are `metrics_port + 1 + (zone port - low)`, so the first `span` are asked.
fn scrape_all(metrics_port: u16, span: u16) -> Vec<(u16, String)> {
    (1..=span)
        .filter_map(|o| Some((o, scrape(metrics_port + o)?)))
        .collect()
}

fn gauge(body: &str, name: &str) -> f64 {
    body.lines()
        .find(|l| l.starts_with(name) && !l.starts_with('#'))
        .and_then(|l| l.rsplit_once(' ')?.1.parse().ok())
        .unwrap_or(0.0)
}

/// `EQBOT_SCALE_ZONES` zone threads of one `rust-server`, each with `EQBOT_SCALE_BOTS` bots walking and talking
/// in it, for `EQBOT_SCALE_SECS` seconds. Prints, per zone and in all, what a zone loop pass costs
/// (wall, CPU, how late it starts: `zone_tick_seconds`, `zone_tick_lag_seconds`) and what each thread used.
/// `EQBOT_RUST_BIN` is a folder with `rust-server` (else it is built with `cargo build --release -p rust-server`).
#[test]
#[ignore = "manual: the zone threads of one rust-server under bot load (crates/eq-bot/COMPARE.md)"]
fn rust_server_zone_scaling() {
    rust_world::run_big_stack(async {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        };
        let c = creds(&dir);
        let (zones, per_zone, secs) = (
            env_num("EQBOT_SCALE_ZONES", 8) as usize,
            env_num("EQBOT_SCALE_BOTS", 2) as usize,
            env_num("EQBOT_SCALE_SECS", 60),
        );
        let admin = small_pool(&c, &c.db);
        let mut conn = admin.get_conn().await.expect("the source database");
        // classic zones a character may enter: name, number and where to stand
        let rows: Vec<(String, u32, f32, f32, f32)> = conn
            .exec(
                "SELECT short_name, MIN(zoneidnumber) AS n, MIN(safe_x), MIN(safe_y), MIN(safe_z) FROM zone WHERE min_status = 0 \
                 AND zoneidnumber BETWEEN 1 AND 200 AND short_name NOT LIKE '%tutorial%' AND short_name <> 'bazaar' \
                 GROUP BY short_name ORDER BY n LIMIT ?",
                (zones as u64,),
            )
            .await
            .unwrap();
        assert_eq!(rows.len(), zones, "{zones} zones to run in");
        let spec = pick_spec(&mut conn, 2).await;
        drop(conn);

        let bin = {
            let b = std::env::var("EQBOT_RUST_BIN")
                .map(PathBuf::from)
                .unwrap_or_else(|_| {
                    let ok =
                        Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
                            .args(["build", "--release", "-p", "rust-server"])
                            .status()
                            .expect("run cargo")
                            .success();
                    assert!(ok, "cargo build --release -p rust-server");
                    PathBuf::from("target/release")
                });
            b.canonicalize().unwrap_or(b)
        };
        let scratch = format!("test_eqbot_cmp_{}_host", std::process::id());
        seed(&admin, &c.db, &scratch, spec.class).await;
        let tmp = std::env::temp_dir().join(format!("eqbot-scale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let metrics_port = free_tcp().min(60000);
        let plan = HostPlan {
            zones: rows.iter().map(|r| r.0.clone()).collect(),
            metrics_port,
        };
        let stack = start(
            Kind::Host,
            &bin,
            &tmp,
            &c,
            &scratch,
            zones,
            None,
            Some(&plan),
            None,
        )
        .await;
        let pid = stack
            .procs
            .iter()
            .find(|p| p.0 == "server")
            .unwrap()
            .1
            .0
            .id();
        eprintln!(
            "scale: {zones} zones up in {} ms (logs in {})",
            stack.ready_ms,
            tmp.display()
        );

        let scratch_pool = small_pool(&c, &scratch);
        let logs = ServerLogCollector::new();
        let tail = Tail::start(stack.logs.clone(), logs.clone());
        let span = (2 * zones + 10) as u16;
        // players come after the zones are up, not while they load: the connections a zone opened to load
        // are given back after `HOSTED_POOL_IDLE_SECS`
        eq_bot::time::sleep(Duration::from_secs(env_num("EQBOT_SCALE_SETTLE", 15))).await;
        // what the zones hold open once they are up, before any client
        let mut sampler = admin.get_conn().await.unwrap();
        let idle_conns: u64 = sampler
            .query_first::<(String, u64), _>("SHOW STATUS LIKE 'Threads_connected'")
            .await
            .unwrap_or(None)
            .map_or(0, |n| n.1);
        let (cpu0, t0) = (thread_cpu(pid), eq_clock::real::now());
        let before = scrape_all(metrics_port, span);
        let mut runs = Vec::new();
        for (k, z) in rows.iter().enumerate().filter(|_| per_zone > 0) {
            let mut cfg = SoakConfig::default_for(
                SocketAddr::from(([127, 0, 0, 1], stack.world_udp)),
                per_zone,
                Duration::from_secs(secs),
            );
            cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], stack.login_udp)));
            cfg.char_spec = spec.clone();
            // steps that need nothing of the zone: logging in, walking, talking
            cfg.steps = Some(vec![StepKind::ZoneIn, StepKind::Walk, StepKind::Say]);
            cfg.start_zone_id = z.1;
            cfg.name_base = k * per_zone;
            cfg.stagger_interval = Duration::from_millis(300);
            let (base, sp, z) = (
                after_create(scratch_pool.clone()),
                scratch_pool.clone(),
                z.clone(),
            );
            cfg.after_create = Some(Arc::new(move |name: String| {
                let (base, sp, z) = (base.clone(), sp.clone(), z.clone());
                Box::pin(async move {
                    base(name.clone()).await;
                    if let Ok(mut c) = sp.get_conn().await {
                        let _ = c
                            .exec_drop(
                                "UPDATE character_data SET zone_id = ?, zone_instance = 0, x = ?, y = ?, z = ? WHERE name = ?",
                                (z.1, z.2, z.3, z.4, name),
                            )
                            .await;
                    }
                })
            }));
            cfg.output_dir = tmp.clone();
            let runner = MultiBotRunner::new(cfg, logs.clone());
            runs.push(tokio::spawn(async move { runner.run().await }));
        }
        // the longest a pass of any zone and the most MariaDB connections seen while the bots play
        let (mut max_conns, mut peak_clients) = (0u64, 0.0f64);
        let sampler = admin.get_conn().await.unwrap();
        let mut sampler = sampler;
        let idle_until = eq_clock::real::now() + Duration::from_secs(secs);
        while runs.iter().any(|r| !r.is_finished())
            || eq_clock::real::now() < idle_until && per_zone == 0
        {
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let n: Option<(String, u64)> = sampler
                .query_first("SHOW STATUS LIKE 'Threads_connected'")
                .await
                .unwrap_or(None);
            max_conns = max_conns.max(n.map_or(0, |n| n.1));
            let now: f64 = scrape_all(metrics_port, span)
                .iter()
                .map(|z| gauge(&z.1, "zone_clients"))
                .sum();
            peak_clients = peak_clients.max(now);
        }
        let (mut loops, mut findings) = (0, 0);
        for r in runs {
            let rep = r.await.expect("a bot run");
            loops += rep.total_loops;
            findings += rep.findings_count;
        }
        // what the zones still hold 20 s after the last client left
        eq_bot::time::sleep(Duration::from_secs(20)).await;
        let kept_conns: u64 = sampler
            .query_first::<(String, u64), _>("SHOW STATUS LIKE 'Threads_connected'")
            .await
            .unwrap_or(None)
            .map_or(0, |n| n.1);
        let (cpu1, wall) = (thread_cpu(pid), t0.elapsed().as_secs_f64());
        let after = scrape_all(metrics_port, span);
        tail.finish();

        let mut out = format!(
            "## {zones} zones x {per_zone} bots, {secs} s (+ login/stagger: {wall:.0} s window), {}\n\n\
             bot loops {loops}, findings {findings}, clients in all zones at most {peak_clients}, MariaDB connections: {idle_conns} open with the zones up and no client, peak {max_conns}, {kept_conns} 20 s after the last client left\n\n\
             | zone | passes | wall mean ms | wall p95 ms | cpu mean ms | lag mean ms | lag p95 ms |\n|---|---:|---:|---:|---:|---:|---:|\n",
            machine()
        );
        let (mut all_wall, mut all_cpu, mut all_lag) =
            (Hist::default(), Hist::default(), Hist::default());
        for (o, body) in &after {
            let Some((_, b)) = before.iter().find(|b| b.0 == *o) else {
                continue;
            };
            let d = |n, l| hist(body, n, l).since(&hist(b, n, l));
            let (w, cpu, lag) = (
                d("zone_tick_seconds", "wall"),
                d("zone_tick_seconds", "cpu"),
                d("zone_tick_lag_seconds", ""),
            );
            out += &format!(
                "| {o} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} |\n",
                w.count,
                w.mean_ms(),
                w.p95_ms(),
                cpu.mean_ms(),
                lag.mean_ms(),
                lag.p95_ms()
            );
            for (a, h) in [(&mut all_wall, w), (&mut all_cpu, cpu), (&mut all_lag, lag)] {
                if a.buckets.is_empty() {
                    a.buckets = h.buckets.clone();
                } else {
                    for (x, y) in a.buckets.iter_mut().zip(&h.buckets) {
                        x.1 += y.1;
                    }
                }
                a.sum += h.sum;
                a.count += h.count;
            }
        }
        out += &format!(
            "\nall zones: wall mean {:.2} ms p95 {:.2} ms, cpu mean {:.2} ms, lag mean {:.2} ms p95 {:.2} ms\n\n| thread | CPU s | CPU % of one core |\n|---|---:|---:|\n",
            all_wall.mean_ms(),
            all_wall.p95_ms(),
            all_cpu.mean_ms(),
            all_lag.mean_ms(),
            all_lag.p95_ms()
        );
        let mut tot = 0.0;
        let (mut zone_cpu, mut zmax) = (0.0, 0.0f64);
        for (n, v) in &cpu1 {
            let d = v - cpu0.get(n).copied().unwrap_or(0.0);
            tot += d;
            if n.starts_with("zone-") {
                zone_cpu += d;
                zmax = zmax.max(d);
            } else if d > 0.0 {
                out += &format!("| {n} | {d:.1} | {:.0} |\n", d / wall * 100.0);
            }
        }
        out += &format!(
            "| zone-N (sum of {zones}) | {zone_cpu:.1} | {:.0} |\n| busiest zone thread | {zmax:.1} | {:.0} |\n| process total | {tot:.1} | {:.0} |\n",
            zone_cpu / wall * 100.0,
            zmax / wall * 100.0,
            tot / wall * 100.0
        );
        println!("{out}");
        let _ = std::fs::write(tmp.join("scaling.md"), &out);
        drop((stack.procs, sampler));
        if let Ok(mut c) = admin.get_conn().await {
            let _ = c
                .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
                .await;
        }
        // the bot runs leave tasks behind that keep the runtime from ending: a manual benchmark just exits
        std::process::exit(0);
    });
}

// ---- how long zoning takes ----------------------------------------------------------------------------

/// The packets of one zoning as the client sees them, in order: (link, sent by the bot, opcode).
const ZONING_STEPS: &[(&str, bool, eq_rof2::EmuOp)] = {
    use eq_rof2::ops::*;
    &[
        ("zone", true, OP_ZoneChange),
        ("zone", false, OP_ZoneChange),
        ("world", true, OP_SendLoginInfo),
        ("world", false, OP_EnterWorld),
        ("world", true, OP_EnterWorld),
        ("world", false, OP_ZoneServerInfo),
        ("zone", true, OP_ZoneEntry),
        ("zone", false, OP_PlayerProfile),
        ("zone", false, OP_NewZone),
        ("zone", true, OP_ReqClientSpawn),
        ("zone", false, OP_WorldObjectsSent),
        ("zone", true, OP_WorldObjectsSent),
        ("zone", true, OP_ClientReady),
    ]
};

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// Zones one character from the start zone to its neighbour and back, `EQBOT_ZONING_HOPS` (20) hops, against
/// the Rust release programs, and prints the median time of each step as the client sees it, plus one line
/// per hop into a zone that had to boot. The character's coin, experience and inventory rows must be the same
/// after the last hop as before the first.
/// `cargo test -p eq-bot --test compare_cpp zoning_latency -- --ignored --nocapture`
#[test]
#[ignore = "manual: how long zoning takes (crates/eq-bot/COMPARE.md)"]
fn zoning_latency() {
    rust_world::run_big_stack(async {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eq_bot::skip("EQEMU_SERVER_DIR not set");
            return;
        };
        let c = creds(&dir);
        let admin = pool(&c, &c.db);
        let Ok(mut conn) = admin.get_conn().await else {
            eq_db_repos::conn::database_unreachable("the zoning timing");
        };
        let soak =
            SoakConfig::default_for(SocketAddr::from(([127, 0, 0, 1], 0)), 0, Duration::ZERO);
        let (start_zone, neighbour) = (soak.start_zone_id as u16, soak.neighbour_zone_id as u16);
        let spec = pick_spec(&mut conn, soak.start_zone_id).await;
        drop(conn);
        let scratch = format!("test_eqbot_cmp_{}_zoning", std::process::id());
        seed(&admin, &c.db, &scratch, spec.class).await;
        let scratch_pool = pool(&c, &scratch);
        let mut db = scratch_pool.get_conn().await.unwrap();
        // an emptied zone stays up: every hop after the first into a zone finds it running
        db.query_drop("UPDATE zone SET shutdowndelay = 3600000")
            .await
            .unwrap();
        let tmp = std::env::temp_dir().join(format!("eqbot-zoning-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let bin = rust_bin();
        let stack = start(Kind::Rust, &bin, &tmp, &c, &scratch, 3, None, None, None).await;

        let mut cfg = eq_bot::Config::new(SocketAddr::from(([127, 0, 0, 1], stack.world_udp)));
        cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], stack.login_udp)));
        cfg.timeout = Duration::from_secs(20);
        // a real client is far slower to the zone than world's admission; the server must not count on it
        cfg.zone_connect_delay = Duration::ZERO;
        let capture: eq_bot::net::Capture = Default::default();
        cfg.capture = Some(capture.clone());
        let mut bot = eq_bot::Bot::connect(cfg).await.expect("bot");
        let mut spec = spec;
        spec.name = "Zonetimer".into();
        bot.login("zonetimer", "zonetimer").await.expect("login");
        bot.create_character(&spec).await.expect("create");
        let id: u32 = db
            .exec_first(
                "SELECT id FROM character_data WHERE name = ?",
                (&spec.name,),
            )
            .await
            .unwrap()
            .expect("the character");
        // coin to lose or double: read at the zone-in, saved again at every zoning
        db.query_drop(format!(
            "REPLACE INTO character_currency (id, platinum, gold, silver, copper, platinum_bank) VALUES ({id}, 11, 22, 33, 44, 55)"
        ))
        .await
        .unwrap();
        bot.enter_world(&spec.name).await.expect("enter world");
        let holdings = format!(
            "SELECT CONCAT_WS('/', (SELECT exp FROM character_data WHERE id = {id}), \
             (SELECT CONCAT_WS(',', platinum, gold, silver, copper, platinum_bank) FROM character_currency WHERE id = {id}), \
             (SELECT GROUP_CONCAT(CONCAT_WS(':', slot_id, item_id, charges) ORDER BY slot_id) FROM inventory WHERE character_id = {id}))"
        );
        let hops = env_num("EQBOT_ZONING_HOPS", 20);
        let mut runs: Vec<(u16, Vec<f64>)> = Vec::new();
        let mut before: Option<String> = None;
        for hop in 0..hops {
            eq_bot::time::sleep(Duration::from_millis(1500 + hop * 7 % 32)).await;
            let target = if hop % 2 == 0 { neighbour } else { start_zone };
            let from = capture.lock().unwrap().len();
            let mut ev = bot.events();
            bot.zone_to(target, 0);
            ev.wait_for(
                |e| matches!(e, eq_bot::Event::ZonedIn),
                Duration::from_secs(30),
            )
            .await
            .expect("zoned in");
            assert_eq!(bot.with_model(|m| m.me.zone_id), target, "hop {hop}");
            let seen = capture.lock().unwrap()[from..].to_vec();
            let mut rest = seen.iter();
            let mut at = Vec::new();
            for (link, sent, op) in ZONING_STEPS {
                let wire = eq_rof2::opcodes().emu_to_eq(*op);
                let p = rest
                    .find(|p| p.link == *link && p.sent == *sent && p.wire == wire)
                    .unwrap_or_else(|| panic!("hop {hop}: no {} {sent}", op.name()));
                at.push(p.at);
            }
            let ms: Vec<f64> = at
                .windows(2)
                .map(|w| w[1].duration_since(w[0]).as_secs_f64() * 1000.0)
                .collect();
            runs.push((target, ms));
            if hop == 0 {
                eq_bot::time::sleep(Duration::from_secs(1)).await;
                before = db.query_first(&holdings).await.unwrap();
            }
        }
        eq_bot::time::sleep(Duration::from_secs(1)).await;
        let after: Option<String> = db.query_first(&holdings).await.unwrap();
        assert_eq!(
            before, after,
            "experience / coin / inventory after {hops} hops"
        );
        let before = before.expect("holdings");
        assert!(before.contains("11,22,33,44,55"), "{before}");

        let names: Vec<String> = ZONING_STEPS[1..]
            .iter()
            .map(|(l, s, op)| format!("{l} {} {}", if *s { "send" } else { "recv" }, op.name()))
            .collect();
        // hop 0 boots the neighbour zone; the start zone is up from the first enter world
        let (boot, warm) = runs.split_at(1);
        println!("hop into a zone that had to boot (ms):");
        for (n, v) in names.iter().zip(&boot[0].1) {
            println!("  {n:40} {v:8.1}");
        }
        println!("  {:40} {:8.1}", "total", boot[0].1.iter().sum::<f64>());
        println!("hops into a running zone, median of {} (ms):", warm.len());
        for (i, n) in names.iter().enumerate() {
            let mut v: Vec<f64> = warm.iter().map(|r| r.1[i]).collect();
            println!("  {n:40} {:8.1}", median(&mut v));
        }
        let mut total: Vec<f64> = warm.iter().map(|r| r.1.iter().sum()).collect();
        let med = median(&mut total);
        println!(
            "  {:40} {med:8.1}   min {:.1}  max {:.1}",
            "total",
            total[0],
            total[total.len() - 1]
        );

        drop(bot);
        drop(stack.procs);
        drop(db);
        scratch_pool.disconnect().await.ok();
        if let Ok(mut conn) = admin.get_conn().await {
            let _ = conn
                .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
                .await;
        }
        admin.disconnect().await.ok();
        eprintln!("zoning: server logs in {}", tmp.display());
    });
}
