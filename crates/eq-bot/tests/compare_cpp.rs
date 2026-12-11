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
use std::time::{Duration, Instant};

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

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Cpp,
    Rust,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Cpp => "C++",
            Kind::Rust => "Rust",
        }
    }
    fn tag(self) -> &'static str {
        match self {
            Kind::Cpp => "cpp",
            Kind::Rust => "rust",
        }
    }
    /// The program of a role ("login", "world", "zone").
    fn exe(self, role: &str) -> String {
        let base = match (self, role) {
            (Kind::Cpp, "login") => "loginserver",
            (Kind::Cpp, r) => r,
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
        Kind::Rust => {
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
                std::thread::sleep(Duration::from_millis(500));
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
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "{what} within {secs} s");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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
async fn start(
    kind: Kind,
    bin: &Path,
    tmp: &Path,
    c: &Creds,
    db: &str,
    zones: usize,
    patches: Option<&Path>,
) -> Stack {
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
    let dbj = serde_json::json!({"host": c.host, "port": c.port.to_string(), "username": c.user,
        "password": c.pass, "db": db});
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

    let t0 = Instant::now();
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
    spawn("login", "login".into(), &[]);
    wait_until(
        &format!("{} login server listening", kind.label()),
        60,
        || std::net::TcpStream::connect(("127.0.0.1", ltcp)).is_ok(),
    )
    .await;
    let world_log = spawn("world", "world".into(), &[]);
    wait_until(
        &format!("{} world connected to the login server", kind.label()),
        120,
        || count_in(&world_log, "Connected to Loginserver") > 0,
    )
    .await;
    for i in 1..=zones {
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
    let stack = start(kind, bin, &tmp, c, &scratch, plan.zones, patches).await;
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
