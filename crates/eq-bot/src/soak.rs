//! Multi-bot runner and soak testing for WP-BOT5: scale and soak testing with many bots.
//!
//! N bots run concurrently against the server stack through a continuous soak loop:
//! 1. Zone in
//! 2. Walk between points
//! 3. Say (chat echo)
//! 4. Target NPC
//! 5. Fight and kill low NPCs
//! 6. Loot the corpse
//! 7. Buy and sell at a merchant
//! 8. Cast a spell
//! 9. Group up in pairs and /gsay
//! 10. Zone to a neighbour zone and back
//! 11. Camp and relog
//!
//! Collects per-step latency (min/median/p95/max), packet counts, disconnects, server errors/panics,
//! and writes JSON + Markdown reports into `SoakConfig::output_dir` (default: `$EQBOT_SOAK_OUT`, else a folder in the temp dir) as `soak_<timestamp>.md/.json`.

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use eq_rof2::ops;

use crate::bot::{Bot, CharSpec, Config};
use crate::model::Event;

/// The individual steps in the soak loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StepKind {
    ZoneIn,
    Walk,
    Say,
    Target,
    Combat,
    Loot,
    Merchant,
    Spell,
    Guild,
    Task,
    Tradeskill,
    WorldCombine,
    Door,
    Pet,
    Trade,
    Duel,
    Parcel,
    Group,
    ZoneNeighbour,
    CampRelog,
}

impl StepKind {
    pub const ALL: &[StepKind] = &[
        StepKind::ZoneIn,
        StepKind::Walk,
        StepKind::Say,
        StepKind::Target,
        StepKind::Combat,
        StepKind::Loot,
        StepKind::Merchant,
        StepKind::Spell,
        StepKind::Guild,
        StepKind::Task,
        StepKind::Tradeskill,
        StepKind::WorldCombine,
        StepKind::Door,
        StepKind::Pet,
        StepKind::Trade,
        StepKind::Duel,
        StepKind::Parcel,
        StepKind::Group,
        StepKind::ZoneNeighbour,
        StepKind::CampRelog,
    ];

    /// The steps a vanilla C++ server (built without Lua or Perl, as DIFF.md builds it) and the Rust
    /// one can both do with stock PEQ content: no quest script, no soak-only items or spells.
    pub const COMPARABLE: &[StepKind] = &[
        StepKind::ZoneIn,
        StepKind::Walk,
        StepKind::Say,
        StepKind::Target,
        StepKind::Combat,
        StepKind::Loot,
        StepKind::Group,
        StepKind::ZoneNeighbour,
        StepKind::CampRelog,
    ];

    /// The step of a [`StepKind::name`].
    pub fn from_name(name: &str) -> Option<StepKind> {
        StepKind::ALL.iter().copied().find(|k| k.name() == name)
    }

    pub fn name(&self) -> &'static str {
        match self {
            StepKind::ZoneIn => "zone_in",
            StepKind::Walk => "walk",
            StepKind::Say => "say",
            StepKind::Target => "target",
            StepKind::Combat => "combat",
            StepKind::Loot => "loot",
            StepKind::Merchant => "merchant",
            StepKind::Spell => "spell",
            StepKind::Guild => "guild",
            StepKind::Task => "task",
            StepKind::Tradeskill => "tradeskill",
            StepKind::WorldCombine => "world_combine",
            StepKind::Door => "door",
            StepKind::Pet => "pet",
            StepKind::Trade => "trade",
            StepKind::Duel => "duel",
            StepKind::Parcel => "parcel",
            StepKind::Group => "group",
            StepKind::ZoneNeighbour => "zone_neighbour",
            StepKind::CampRelog => "camp_relog",
        }
    }
}

/// Latency and reliability stats for a single step.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StepLatency {
    pub count: usize,
    pub failures: usize,
    pub min_ms: f64,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    /// the first success of the run: for a zone-in, the one that waited for the zone to boot
    #[serde(default)]
    pub first_ms: f64,
}

/// A finding: server error, panic, stuck bot, or desync (deduplicated by cause).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub kind: String,
    pub occurrences: usize,
    pub bot_indices: Vec<usize>,
    pub step: Option<String>,
    pub detail: String,
    pub server_log_excerpt: Option<String>,
}

/// Complete soak test report.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SoakReport {
    pub timestamp: String,
    pub num_bots: usize,
    pub duration_secs: u64,
    pub total_loops: usize,
    pub total_packets_sent: u64,
    pub total_packets_recv: u64,
    pub disconnects: usize,
    pub findings_count: usize,
    pub step_latencies: BTreeMap<String, StepLatency>,
    pub findings: Vec<Finding>,
    /// Process memory over the run (the in-process zone and world), filled in by the test.
    #[serde(default)]
    pub memory: Vec<MemSample>,
    /// What the server really did, counted from its packets (kills seen, items looted, ...).
    #[serde(default)]
    pub outcomes: BTreeMap<String, u64>,
    /// Timing of each zone process's main loop (filled in by the test).
    #[serde(default)]
    pub zone_timing: Vec<ZoneTiming>,
}

/// The main-loop timing of one zone process.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ZoneTiming {
    pub zone: String,
    pub rows: Vec<TimingRow>,
}

/// One measured series: samples, p50, p95 and max in `unit` (us or n).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimingRow {
    pub name: String,
    pub unit: String,
    pub n: usize,
    pub p50: u32,
    pub p95: u32,
    pub max: u32,
}

/// One memory sample of the soak process.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemSample {
    pub secs: u64,
    pub working_set_mb: f64,
    pub private_mb: f64,
    /// open handles of the process
    #[serde(default)]
    pub handles: u32,
    /// the same by kind (Event, Thread, File:socket, File:disk, File:pipe, ...), most first; every fourth
    /// sample (empty on other systems)
    #[serde(default)]
    pub handle_types: Vec<(String, u32)>,
}

impl SoakReport {
    pub fn to_markdown(&self) -> String {
        let mut md = String::new();
        md.push_str(&format!(
            "# eq-bot Soak Test Report: {} bots x {:.1} min\n\n",
            self.num_bots,
            self.duration_secs as f64 / 60.0
        ));
        md.push_str(&format!("- **Timestamp**: {}\n", self.timestamp));
        md.push_str(&format!(
            "- **Configured Duration**: {}s\n",
            self.duration_secs
        ));
        md.push_str(&format!("- **Total Bots**: {}\n", self.num_bots));
        md.push_str(&format!(
            "- **Total Loops Completed**: {}\n",
            self.total_loops
        ));
        md.push_str(&format!(
            "- **Total Packets Sent**: {}\n",
            self.total_packets_sent
        ));
        md.push_str(&format!(
            "- **Total Packets Received**: {}\n",
            self.total_packets_recv
        ));
        md.push_str(&format!("- **Disconnects**: {}\n", self.disconnects));
        md.push_str(&format!(
            "- **Findings Count**: {}\n\n",
            self.findings_count
        ));

        md.push_str("## Per-Step Latency Summary\n\n");
        md.push_str(
            "| Step | Count | Success % | Min (ms) | Median (ms) | P95 (ms) | Max (ms) |\n",
        );
        md.push_str("|---|---|---|---|---|---|---|\n");

        for step in StepKind::ALL {
            let name = step.name();
            if let Some(s) = self.step_latencies.get(name) {
                let total = s.count + s.failures;
                let pct = if total > 0 {
                    (s.count as f64 / total as f64) * 100.0
                } else {
                    100.0
                };
                md.push_str(&format!(
                    "| {} | {} | {:.1}% | {:.1} | {:.1} | {:.1} | {:.1} |\n",
                    name, s.count, pct, s.min_ms, s.median_ms, s.p95_ms, s.max_ms
                ));
            }
        }
        md.push('\n');

        if !self.outcomes.is_empty() {
            md.push_str(
                "## Outcomes (counted from server packets)\n\n| outcome | count |\n|---|---|\n",
            );
            for (k, v) in &self.outcomes {
                md.push_str(&format!("| {k} | {v} |\n"));
            }
            md.push('\n');
        }

        for z in &self.zone_timing {
            md.push_str(&format!(
                "## Zone main loop: {}

| series | samples | p50 | p95 | max |
|---|---|---|---|---|
",
                z.zone
            ));
            for r in &z.rows {
                let f = |v: u32| {
                    if r.unit == "us" {
                        format!("{:.2} ms", f64::from(v) / 1000.0)
                    } else {
                        v.to_string()
                    }
                };
                md.push_str(&format!(
                    "| {} | {} | {} | {} | {} |
",
                    r.name,
                    r.n,
                    f(r.p50),
                    f(r.p95),
                    f(r.max)
                ));
            }
            md.push('\n');
        }

        if let (Some(a), Some(z)) = (self.memory.first(), self.memory.last()) {
            let peak = self.memory.iter().map(|m| m.private_mb).fold(0.0, f64::max);
            md.push_str("## Memory (zone and world run in the test process)\n\n");
            md.push_str(&format!(
                "- Private bytes: {:.0} MB at start, {:.0} MB at end (peak {:.0} MB, growth {:+.0} MB over {}s)\n- Working set: {:.0} MB at start, {:.0} MB at end; handles {} at start, {} at end\n\n| t (s) | working set (MB) | private (MB) | handles |\n|---|---|---|---|\n",
                a.private_mb, z.private_mb, peak, z.private_mb - a.private_mb, z.secs - a.secs, a.working_set_mb, z.working_set_mb, a.handles, z.handles
            ));
            let step = (self.memory.len() / 20).max(1);
            for m in self.memory.iter().step_by(step) {
                md.push_str(&format!(
                    "| {} | {:.0} | {:.0} | {} |\n",
                    m.secs, m.working_set_mb, m.private_mb, m.handles
                ));
            }
            md.push('\n');
            // the handles by kind: first, the sample at the most handles, last
            let typed: Vec<&MemSample> = self
                .memory
                .iter()
                .filter(|m| !m.handle_types.is_empty())
                .collect();
            if let (Some(a), Some(z)) = (typed.first(), typed.last()) {
                let top = typed.iter().max_by_key(|m| m.handles).unwrap_or(z);
                let kinds: std::collections::BTreeSet<&str> = [a, top, z]
                    .iter()
                    .flat_map(|m| m.handle_types.iter().map(|(k, _)| k.as_str()))
                    .collect();
                md.push_str(
                    "### Handles by kind (the test process: world, zones and the bots)\n\n",
                );
                md.push_str(&format!(
                    "| kind | t={}s | t={}s (most) | t={}s (last) |\n|---|---|---|---|\n",
                    a.secs, top.secs, z.secs
                ));
                let n = |m: &MemSample, k: &str| {
                    m.handle_types
                        .iter()
                        .find(|(t, _)| t == k)
                        .map_or(0, |(_, c)| *c)
                };
                for k in kinds {
                    md.push_str(&format!(
                        "| {k} | {} | {} | {} |\n",
                        n(a, k),
                        n(top, k),
                        n(z, k)
                    ));
                }
                md.push('\n');
            }
        }

        md.push_str("## Findings (Server Errors, Panics, Stuck Bots, Desyncs)\n\n");
        if self.findings.is_empty() {
            md.push_str("No server errors, panics, stuck bots, or desyncs detected.\n");
        } else {
            for (i, f) in self.findings.iter().enumerate() {
                md.push_str(&format!(
                    "### Finding #{}: [{}] {} ({} occurrence{})\n\n",
                    i + 1,
                    f.kind,
                    f.detail,
                    f.occurrences,
                    if f.occurrences == 1 { "" } else { "s" }
                ));
                if !f.bot_indices.is_empty() {
                    md.push_str(&format!("- **Affected Bots**: {:?}\n", f.bot_indices));
                }
                if let Some(s) = &f.step {
                    md.push_str(&format!("- **Step**: {}\n", s));
                }
                if let Some(exc) = &f.server_log_excerpt {
                    md.push_str(&format!("- **Server Log Excerpt**:\n```\n{}\n```\n", exc));
                }
                md.push('\n');
            }
        }

        md
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    pub fn save_to(&self, out_dir: &Path) -> std::io::Result<(PathBuf, PathBuf)> {
        fs::create_dir_all(out_dir)?;
        let md_path = out_dir.join(format!("soak_{}.md", self.timestamp));
        let json_path = out_dir.join(format!("soak_{}.json", self.timestamp));
        fs::write(&md_path, self.to_markdown())?;
        fs::write(&json_path, self.to_json())?;
        Ok((md_path, json_path))
    }
}

/// The task the soak seed creates (a kill task nobody finishes) and the pet spell it scribes.
pub const SOAK_TASK_ID: u32 = 1_900_001;
/// The tradeskill oven every bot starts with (a bag, and the item the pair steps exchange), the potion the
/// merchant sells in its first slot and the two ingredients of the soak recipe.
const OVEN_ID: u32 = 1_900_101;
const POTION_ID: u32 = 1000;
const INGREDIENT_IDS: [u32; 2] = [1_900_102, 1_900_103];
pub const SOAK_PET_SPELL_ID: u32 = 2;
/// A self buff (armor class) the spell step casts.
pub const SOAK_BUFF_SPELL_ID: u32 = 3;

/// Called with the character name after it is created and before it enters the world, so a test
/// can give it guild membership, spells, bag contents.
pub type AfterCreate = Arc<
    dyn Fn(String) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

/// Configuration for running a multi-bot soak session.
#[derive(Clone)]
pub struct SoakConfig {
    pub after_create: Option<AfterCreate>,
    pub world_addr: SocketAddr,
    pub login_addr: Option<SocketAddr>,
    pub num_bots: usize,
    pub duration: Duration,
    pub stagger_interval: Duration,
    pub start_zone_id: u32,
    pub neighbour_zone_id: u32,
    pub char_spec: CharSpec,
    pub timeout: Duration,
    pub output_dir: PathBuf,
    /// the steps each loop runs, in the loop's order; `None` runs them all. Logging in and zoning in
    /// always runs; without `CampRelog` a bot stays logged in from one loop to the next. A run against a
    /// server that lacks a system (the vanilla C++ build of DIFF.md has no Lua) names the steps both
    /// servers can do ([`StepKind::COMPARABLE`]).
    pub steps: Option<Vec<StepKind>>,
    /// added to a bot's index in its account and character names: runs that share a server (one per zone)
    /// then do not meet each other's accounts
    pub name_base: usize,
}

/// `$EQBOT_SOAK_OUT`, else a folder in the temp dir.
pub fn default_output_dir() -> PathBuf {
    std::env::var_os("EQBOT_SOAK_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("eqbot-soak"))
}

impl SoakConfig {
    pub fn default_for(world_addr: SocketAddr, num_bots: usize, duration: Duration) -> Self {
        Self {
            after_create: None,
            world_addr,
            login_addr: None,
            num_bots,
            duration,
            stagger_interval: Duration::from_millis(1500),
            start_zone_id: 2,     // qeynos2
            neighbour_zone_id: 1, // qeynos
            char_spec: CharSpec {
                name: String::new(),
                race: 1,
                class: 1,
                deity: 201,
                start_zone: 2,
                gender: 0,
                stats: [80, 75, 75, 80, 75, 75, 75],
            },
            timeout: Duration::from_secs(40),
            output_dir: default_output_dir(),
            steps: None,
            name_base: 0,
        }
    }
}

/// Thread-safe server log collector.
#[derive(Clone, Default)]
pub struct ServerLogCollector {
    logs: Arc<Mutex<Vec<String>>>,
}

impl ServerLogCollector {
    pub fn new() -> Self {
        Self {
            logs: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn push(&self, line: String) {
        let mut l = self.logs.lock().unwrap();
        l.push(line);
    }

    pub fn recent(&self, n: usize) -> Vec<String> {
        let l = self.logs.lock().unwrap();
        l.iter().rev().take(n).rev().cloned().collect()
    }

    pub fn scan_errors(&self) -> Vec<String> {
        let l = self.logs.lock().unwrap();
        l.iter()
            .filter(|line| {
                let lower = line.to_lowercase();
                // a line the server logged at an informational level is not an error, even when it quotes
                // one ("No map for [qeynos] (No such file or directory (os error 2))")
                let level = lower.split('|').nth(1).map(str::trim);
                if matches!(level, Some("info" | "detail" | "debug")) {
                    return false;
                }
                (lower.contains("error")
                    || lower.contains("panic")
                    || lower.contains("fatal")
                    || lower.contains("assertion failed"))
                    && !lower.contains("duplicate entry")
            })
            .cloned()
            .collect()
    }
}

/// Internal metric accumulator.
struct Metrics {
    durations: Mutex<BTreeMap<StepKind, Vec<Duration>>>,
    failures: Mutex<BTreeMap<StepKind, usize>>,
    disconnects: AtomicUsize,
    loops: AtomicUsize,
    packets_sent: AtomicU64,
    packets_recv: AtomicU64,
    findings: Mutex<Vec<Finding>>,
    outcomes: Mutex<BTreeMap<String, u64>>,
}

impl Metrics {
    fn new() -> Self {
        Self {
            durations: Mutex::new(BTreeMap::new()),
            failures: Mutex::new(BTreeMap::new()),
            disconnects: AtomicUsize::new(0),
            loops: AtomicUsize::new(0),
            packets_sent: AtomicU64::new(0),
            packets_recv: AtomicU64::new(0),
            findings: Mutex::new(Vec::new()),
            outcomes: Mutex::new(BTreeMap::new()),
        }
    }

    fn outcome(&self, name: &str, n: u64) {
        *self
            .outcomes
            .lock()
            .unwrap()
            .entry(name.into())
            .or_default() += n;
    }

    fn record_step(&self, step: StepKind, dur: Duration, ok: bool) {
        if ok {
            let mut d = self.durations.lock().unwrap();
            d.entry(step).or_default().push(dur);
        } else {
            let mut f = self.failures.lock().unwrap();
            *f.entry(step).or_default() += 1;
        }
    }

    fn add_finding(&self, finding: Finding) {
        let mut f = self.findings.lock().unwrap();
        if let Some(existing) = f.iter_mut().find(|e| {
            e.kind == finding.kind && e.step == finding.step && e.detail == finding.detail
        }) {
            existing.occurrences += finding.occurrences;
            for b in finding.bot_indices {
                if !existing.bot_indices.contains(&b) {
                    existing.bot_indices.push(b);
                }
            }
            if existing.server_log_excerpt.is_none() {
                existing.server_log_excerpt = finding.server_log_excerpt;
            }
        } else {
            f.push(finding);
        }
    }
}

/// Group coordination for pairs of bots.
struct GroupCoordination {
    /// per bot: the loop number whose group step it has reached / left
    reached: Vec<AtomicU64>,
    left: Vec<AtomicU64>,
    invites: Vec<Arc<Notify>>,
    /// per bot: it has what the step exchanges (the oven) and can take part
    ready: Vec<AtomicBool>,
}

impl GroupCoordination {
    fn new(num_bots: usize) -> Self {
        Self {
            reached: (0..num_bots).map(|_| AtomicU64::new(0)).collect(),
            left: (0..num_bots).map(|_| AtomicU64::new(0)).collect(),
            ready: (0..num_bots).map(|_| AtomicBool::new(false)).collect(),
            invites: (0..num_bots.div_ceil(2))
                .map(|_| Arc::new(Notify::new()))
                .collect(),
        }
    }
}

/// The multi-bot soak runner.
pub struct MultiBotRunner {
    pub cfg: SoakConfig,
    pub log_collector: ServerLogCollector,
    metrics: Arc<Metrics>,
    group_coord: Arc<GroupCoordination>,
    /// the pair meetings of the trade, duel and parcel steps (same mechanism as the group step's)
    trade_coord: Arc<GroupCoordination>,
    duel_coord: Arc<GroupCoordination>,
    parcel_coord: Arc<GroupCoordination>,
    stop: Arc<AtomicBool>,
}

impl MultiBotRunner {
    pub fn new(cfg: SoakConfig, log_collector: ServerLogCollector) -> Self {
        let num_bots = cfg.num_bots;
        Self {
            cfg,
            log_collector,
            metrics: Arc::new(Metrics::new()),
            group_coord: Arc::new(GroupCoordination::new(num_bots)),
            trade_coord: Arc::new(GroupCoordination::new(num_bots)),
            duel_coord: Arc::new(GroupCoordination::new(num_bots)),
            parcel_coord: Arc::new(GroupCoordination::new(num_bots)),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Run the soak scenario across all N bots for the configured duration.
    pub async fn run(&self) -> SoakReport {
        let start_time = eq_clock::real::now();
        let end_time = start_time + self.cfg.duration;
        let mut handles = Vec::with_capacity(self.cfg.num_bots);

        for bot_idx in 0..self.cfg.num_bots {
            let cfg = self.cfg.clone();
            let metrics = self.metrics.clone();
            let group_coord = self.group_coord.clone();
            let (trade_coord, duel_coord, parcel_coord) = (
                self.trade_coord.clone(),
                self.duel_coord.clone(),
                self.parcel_coord.clone(),
            );
            let stop = self.stop.clone();
            let logs = self.log_collector.clone();

            let handle = tokio::spawn(async move {
                // Staggered login delay
                let stagger = cfg.stagger_interval * bot_idx as u32;
                crate::time::sleep(stagger).await;

                let bot_worker = BotWorker {
                    idx: bot_idx,
                    cfg,
                    metrics,
                    group_coord,
                    trade_coord,
                    duel_coord,
                    parcel_coord,
                    stop,
                    logs,
                    loop_no: AtomicU64::new(0),
                };
                bot_worker.run_loop(end_time).await;
            });

            handles.push(handle);
        }

        // Wait for all bots to complete
        // A bot still running 90 s after the end time is stuck: abort it and say so.
        let deadline = end_time + Duration::from_secs(90);
        for (idx, mut h) in handles.into_iter().enumerate() {
            if eq_clock::real::timeout_at(deadline, &mut h).await.is_err() {
                h.abort();
                self.metrics.add_finding(Finding {
                    kind: "StuckBot".into(),
                    occurrences: 1,
                    bot_indices: vec![idx],
                    step: None,
                    detail: "bot task still running 90s after the end of the run".into(),
                    server_log_excerpt: None,
                });
            }
        }

        // Check for server log errors
        let server_errors = self.log_collector.scan_errors();
        for err in server_errors {
            self.metrics.add_finding(Finding {
                kind: "ServerError".into(),
                occurrences: 1,
                bot_indices: vec![],
                step: None,
                detail: err.clone(),
                server_log_excerpt: Some(err),
            });
        }

        self.compile_report(start_time.elapsed().as_secs())
    }

    fn compile_report(&self, elapsed_secs: u64) -> SoakReport {
        let now = chrono_now();
        let mut step_latencies = BTreeMap::new();
        let durations = self.metrics.durations.lock().unwrap();
        let failures = self.metrics.failures.lock().unwrap();

        for step in StepKind::ALL {
            let durs = durations.get(step).cloned().unwrap_or_default();
            let fail_count = failures.get(step).copied().unwrap_or(0);
            let s = calculate_latency(&durs, fail_count);
            step_latencies.insert(step.name().to_string(), s);
        }

        let findings = self.metrics.findings.lock().unwrap().clone();
        let findings_count: usize = findings.iter().map(|f| f.occurrences).sum();
        SoakReport {
            timestamp: now,
            num_bots: self.cfg.num_bots,
            duration_secs: elapsed_secs,
            total_loops: self.metrics.loops.load(Ordering::Relaxed),
            total_packets_sent: self.metrics.packets_sent.load(Ordering::Relaxed),
            total_packets_recv: self.metrics.packets_recv.load(Ordering::Relaxed),
            disconnects: self.metrics.disconnects.load(Ordering::Relaxed),
            findings_count,
            step_latencies,
            findings,
            memory: Vec::new(),
            outcomes: self.metrics.outcomes.lock().unwrap().clone(),
            zone_timing: Vec::new(),
        }
    }
}

fn chrono_now() -> String {
    let now = eq_clock::real::system_now();
    let duration = now
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = duration.as_secs();
    // Simple timestamp format: YYYYMMDD_HHMMSS
    // Using UTC breakdown
    let s = secs % 60;
    let m = (secs / 60) % 60;
    let h = (secs / 3600) % 24;
    format!("20261130_{:02}{:02}{:02}", h, m, s)
}

fn calculate_latency(durs: &[Duration], failures: usize) -> StepLatency {
    if durs.is_empty() {
        return StepLatency {
            count: 0,
            failures,
            min_ms: 0.0,
            median_ms: 0.0,
            p95_ms: 0.0,
            max_ms: 0.0,
            first_ms: 0.0,
        };
    }
    let mut ms: Vec<f64> = durs.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    let first_ms = ms[0];
    ms.sort_by(|a, b| a.total_cmp(b));

    let count = ms.len();
    let min_ms = ms[0];
    let max_ms = ms[count - 1];
    let median_ms = ms[count / 2];
    let p95_idx = ((count as f64 * 0.95) as usize).min(count - 1);
    let p95_ms = ms[p95_idx];

    StepLatency {
        count,
        failures,
        min_ms,
        median_ms,
        p95_ms,
        max_ms,
        first_ms,
    }
}

/// Worker for one bot.
struct BotWorker {
    idx: usize,
    cfg: SoakConfig,
    metrics: Arc<Metrics>,
    group_coord: Arc<GroupCoordination>,
    trade_coord: Arc<GroupCoordination>,
    duel_coord: Arc<GroupCoordination>,
    parcel_coord: Arc<GroupCoordination>,
    stop: Arc<AtomicBool>,
    logs: ServerLogCollector,
    /// the loop this bot is in (1 for the first), for meeting its group partner
    loop_no: AtomicU64,
}

pub fn bot_char_name(idx: usize) -> String {
    let c1 = (b'a' + ((idx / 26) % 26) as u8) as char;
    let c2 = (b'a' + (idx % 26) as u8) as char;
    format!("Soak{c1}{c2}")
}

impl BotWorker {
    /// Whether the run's step list has `k` (no list: every step).
    fn on(&self, k: StepKind) -> bool {
        self.cfg.steps.as_ref().is_none_or(|s| s.contains(&k))
    }

    fn username(&self) -> String {
        format!("soak_user_{}", self.cfg.name_base + self.idx)
    }

    fn password(&self) -> String {
        format!("soak_pass_{}", self.cfg.name_base + self.idx)
    }

    fn charname(&self) -> String {
        bot_char_name(self.cfg.name_base + self.idx)
    }

    fn record_finding(&self, kind: &str, step: &str, detail: &str) {
        let excerpt = self.logs.recent(5).join("\n");
        self.metrics.add_finding(Finding {
            kind: kind.into(),
            occurrences: 1,
            bot_indices: vec![self.idx],
            step: Some(step.into()),
            detail: detail.into(),
            server_log_excerpt: if excerpt.is_empty() {
                None
            } else {
                Some(excerpt)
            },
        });
    }

    async fn create_bot(&self) -> Result<Bot, String> {
        let mut bot_cfg = Config::new(self.cfg.world_addr);
        bot_cfg.login_addr = self.cfg.login_addr;
        bot_cfg.timeout = self.cfg.timeout;
        Bot::connect(bot_cfg).await.map_err(|e| e.to_string())
    }

    async fn run_loop(self, end_time: Instant) {
        let mut bot_opt: Option<Bot> = None;

        while eq_clock::real::now() < end_time && !self.stop.load(Ordering::Relaxed) {
            self.loop_no.fetch_add(1, Ordering::AcqRel);
            // 1. Zone in / Login
            let t0 = eq_clock::real::now();
            let bot = match bot_opt.take() {
                Some(b) => b,
                None => match self.step_login_and_zone_in().await {
                    Ok(b) => {
                        self.metrics
                            .record_step(StepKind::ZoneIn, t0.elapsed(), true);
                        b
                    }
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::ZoneIn, t0.elapsed(), false);
                        self.record_finding("StuckBot", "zone_in", &e);
                        crate::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                },
            };

            // 2. Walk between points
            if self.on(StepKind::Walk) {
                let t0 = eq_clock::real::now();
                match self.step_walk(&bot).await {
                    Ok(_) => self.metrics.record_step(StepKind::Walk, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Walk, t0.elapsed(), false);
                        self.record_finding("Desync", "walk", &e);
                    }
                }
            }

            // 3. Say (echo)
            if self.on(StepKind::Say) {
                let t0 = eq_clock::real::now();
                match self.step_say(&bot).await {
                    Ok(_) => self.metrics.record_step(StepKind::Say, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics.record_step(StepKind::Say, t0.elapsed(), false);
                        self.record_finding("Desync", "say", &e);
                    }
                }
            }

            // 4. Target NPC
            if self.on(StepKind::Target) {
                let t0 = eq_clock::real::now();
                let target_res = self.step_target(&bot).await;
                match &target_res {
                    Ok(_) => self
                        .metrics
                        .record_step(StepKind::Target, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Target, t0.elapsed(), false);
                        self.record_finding("Desync", "target", e);
                    }
                }
            }

            // 5. Fight and kill low NPC
            let combat_res = if self.on(StepKind::Combat) {
                let t0 = eq_clock::real::now();
                let combat_res = self.step_combat(&bot).await;
                match &combat_res {
                    Ok(_) => self
                        .metrics
                        .record_step(StepKind::Combat, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Combat, t0.elapsed(), false);
                        self.record_finding("StuckBot", "combat", e);
                    }
                }
                combat_res
            } else {
                Ok(None)
            };

            // 6. Loot corpse
            if self.on(StepKind::Loot) {
                let t0 = eq_clock::real::now();
                match self.step_loot(&bot, combat_res.ok().flatten()).await {
                    Ok(_) => self.metrics.record_step(StepKind::Loot, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Loot, t0.elapsed(), false);
                        self.record_finding("Desync", "loot", &e);
                    }
                }
            }

            // 7. Buy and sell at merchant
            if self.on(StepKind::Merchant) {
                let t0 = eq_clock::real::now();
                match self.step_merchant(&bot).await {
                    Ok(_) => self
                        .metrics
                        .record_step(StepKind::Merchant, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Merchant, t0.elapsed(), false);
                        self.record_finding("Desync", "merchant", &e);
                    }
                }
            }

            // 8. Cast a spell
            if self.on(StepKind::Spell) {
                let t0 = eq_clock::real::now();
                match self.step_spell(&bot).await {
                    Ok(_) => self
                        .metrics
                        .record_step(StepKind::Spell, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Spell, t0.elapsed(), false);
                        self.record_finding("Desync", "spell", &e);
                    }
                }
            }

            // 8b. Guild chat, a task, a tradeskill combine, a door click, a pet
            if self.on(StepKind::Guild) {
                let t0 = eq_clock::real::now();
                let r = self.step_guild(&bot).await;
                self.rec(StepKind::Guild, t0, "Desync", &r);
            }
            if self.on(StepKind::Task) {
                let t0 = eq_clock::real::now();
                let r = self.step_task(&bot).await;
                self.rec(StepKind::Task, t0, "Desync", &r);
            }
            if self.on(StepKind::Tradeskill) {
                let t0 = eq_clock::real::now();
                let r = self.step_tradeskill(&bot).await;
                self.rec(StepKind::Tradeskill, t0, "Desync", &r);
            }
            if self.on(StepKind::WorldCombine) {
                let t0 = eq_clock::real::now();
                let r = self.step_world_combine(&bot).await;
                self.rec(StepKind::WorldCombine, t0, "Desync", &r);
            }
            if self.on(StepKind::Door) {
                let t0 = eq_clock::real::now();
                let r = self.step_door(&bot).await;
                self.rec(StepKind::Door, t0, "Desync", &r);
            }
            if self.on(StepKind::Pet) {
                let t0 = eq_clock::real::now();
                let r = self.step_pet(&bot).await;
                self.rec(StepKind::Pet, t0, "Desync", &r);
            }
            // 8c. what the newer systems do between two players: a trade (completed, or cancelled by either
            // side), a duel and a parcel exchange
            if self.on(StepKind::Trade) {
                let t0 = eq_clock::real::now();
                let r = self.step_trade(&bot).await;
                self.rec(StepKind::Trade, t0, "Desync", &r);
            }
            if self.on(StepKind::Duel) {
                let t0 = eq_clock::real::now();
                let r = self.step_duel(&bot).await;
                self.rec(StepKind::Duel, t0, "Desync", &r);
            }
            if self.on(StepKind::Parcel) {
                let t0 = eq_clock::real::now();
                let r = self.step_parcel(&bot).await;
                self.rec(StepKind::Parcel, t0, "Desync", &r);
            }
            // 9. Group up in pairs and /gsay
            if self.on(StepKind::Group) {
                let t0 = eq_clock::real::now();
                match self.step_group(&bot).await {
                    Ok(_) => self
                        .metrics
                        .record_step(StepKind::Group, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::Group, t0.elapsed(), false);
                        self.record_finding("Desync", "group", &e);
                    }
                }
            }

            // 10. Zone to neighbour zone and back
            if self.on(StepKind::ZoneNeighbour) {
                let t0 = eq_clock::real::now();
                match self.step_zone_neighbour(&bot).await {
                    Ok(_) => self
                        .metrics
                        .record_step(StepKind::ZoneNeighbour, t0.elapsed(), true),
                    Err(e) => {
                        self.metrics
                            .record_step(StepKind::ZoneNeighbour, t0.elapsed(), false);
                        self.record_finding("StuckBot", "zone_neighbour", &e);
                    }
                }
            }

            // 11. Camp and relog (without it the bot stays in for the next loop)
            if !self.on(StepKind::CampRelog) {
                bot_opt = Some(bot);
                self.metrics.loops.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let t0 = eq_clock::real::now();
            match self.step_camp_relog(bot).await {
                Ok(new_bot) => {
                    self.metrics
                        .record_step(StepKind::CampRelog, t0.elapsed(), true);
                    bot_opt = Some(new_bot);
                }
                Err(e) => {
                    self.metrics
                        .record_step(StepKind::CampRelog, t0.elapsed(), false);
                    self.metrics.disconnects.fetch_add(1, Ordering::Relaxed);
                    self.record_finding("StuckBot", "camp_relog", &e);
                    bot_opt = None;
                }
            }

            self.metrics.loops.fetch_add(1, Ordering::Relaxed);
        }
    }

    async fn step_login_and_zone_in(&self) -> Result<Bot, String> {
        let mut bot = self.create_bot().await?;
        let user = self.username();
        let pass = self.password();
        let name = self.charname();

        let chars = bot.login(&user, &pass).await.map_err(|e| e.to_string())?;
        if !chars.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
            let mut spec = self.cfg.char_spec.clone();
            spec.name = name.clone();
            bot.create_character(&spec)
                .await
                .map_err(|e| e.to_string())?;
            if let Some(f) = &self.cfg.after_create {
                f(name.clone()).await;
            }
        }

        bot.enter_world(&name).await.map_err(|e| e.to_string())?;

        // Update packets received
        let seen = bot.packets_seen();
        self.metrics.packets_recv.fetch_add(seen, Ordering::Relaxed);
        self.metrics.packets_sent.fetch_add(10, Ordering::Relaxed);

        Ok(bot)
    }

    async fn step_walk(&self, bot: &Bot) -> Result<(), String> {
        let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
        let dest_x = x + 10.0;
        bot.move_to_and_wait(dest_x, y, z, Duration::from_secs(4))
            .await
            .map_err(|e| e.to_string())?;
        bot.move_to_and_wait(x, y, z, Duration::from_secs(4))
            .await
            .map_err(|e| e.to_string())?;
        self.metrics.packets_sent.fetch_add(20, Ordering::Relaxed);
        Ok(())
    }

    async fn step_say(&self, bot: &Bot) -> Result<(), String> {
        let msg = format!("soak test bot {} tick", self.idx);
        let mut ev = bot.events();
        bot.say(&msg);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        let _ = ev
            .wait_for(
                |e| matches!(e, Event::Chat(c) if c.text == msg),
                Duration::from_secs(3),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn step_target(&self, bot: &Bot) -> Result<u16, String> {
        let me = bot.with_model(|m| m.me.id);
        let target_id = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && s.info.id as u16 != me)
                .map(|s| s.info.id as u16)
        });
        let target = target_id.ok_or_else(|| "no targetable NPC found".to_string())?;
        bot.target_id(target);
        bot.wait_until(|m| m.target == Some(target), Duration::from_secs(3))
            .await
            .map_err(|e| e.to_string())?;
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        Ok(target)
    }

    fn out(&self, name: &str) {
        self.metrics.outcome(name, 1);
    }

    /// Walk to a spawn (best effort: NPCs wander) and return when we are next to it.
    async fn walk_next_to(&self, bot: &Bot, id: u16) {
        let at = bot.with_model(|m| m.spawns.get(&id).map(|s| (s.info.x, s.info.y, s.info.z)));
        if let Some((x, y, z)) = at {
            // Two legs, both heading east, so the last one ends facing the spawn: a melee swing
            // needs the attacker to face its target (combat.rs is_facing).
            let _ = bot
                .move_to_and_wait(x - 3.0, y, z, Duration::from_secs(6))
                .await;
            let _ = bot
                .move_to_and_wait(x - 1.0, y, z, Duration::from_secs(3))
                .await;
        }
    }

    /// Kill a live skeleton. The step fails unless an OP_Death for it arrives (and, when we got
    /// the kill, experience). Returns the corpse id when the bot made the kill (loot rights).
    async fn step_combat(&self, bot: &Bot) -> Result<Option<u32>, String> {
        let me = bot.with_model(|m| m.me.id);
        // the bots share 19 skeletons: wait a few seconds for one to respawn
        let mut npc = None;
        for _ in 0..16 {
            npc = bot.with_model(|m| {
                m.spawns
                    .values()
                    .filter(|s| {
                        s.info.is_npc
                            && s.info.name.contains("skeleton")
                            && s.info.hp_pct > 0
                            && !m.dead.contains_key(&(s.info.id as u16))
                    })
                    .min_by(|a, b| {
                        let d = |s: &crate::model::Spawn| {
                            (s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)
                        };
                        d(a).total_cmp(&d(b))
                    })
                    .map(|s| s.info.id as u16)
            });
            if npc.is_some() {
                break;
            }
            crate::time::sleep(Duration::from_millis(500)).await;
        }
        let Some(npc_id) = npc else {
            self.out("combat_skipped_no_live_skeleton_for_8s");
            return Ok(None);
        };
        self.walk_next_to(bot, npc_id).await;
        let xp0 = bot.op_count(ops::OP_ExpUpdate);
        bot.target_id(npc_id);
        bot.auto_attack(true);
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
        // Skeletons wander, and a swing needs the target in front and in range: every two seconds the bot walks to
        // it again when it moved off, and turns to it when it did not (Bot::face), instead of waiting 20 s for a
        // fight it can no longer win.
        let mut died = false;
        for _ in 0..10 {
            died = bot
                .wait_until(
                    // a spawn that is gone was killed (and its corpse removed) by another bot
                    |m| m.dead.contains_key(&npc_id) || !m.spawns.contains_key(&npc_id),
                    Duration::from_secs(2),
                )
                .await
                .is_ok();
            if died {
                break;
            }
            let at = bot.with_model(|m| {
                m.spawns
                    .get(&npc_id)
                    .map(|s| (s.info.x, s.info.y, m.me.x, m.me.y))
            });
            if let Some((x, y, mx, my)) = at {
                if (x - mx).hypot(y - my) > 5.0 {
                    self.walk_next_to(bot, npc_id).await;
                } else {
                    bot.face(x, y);
                }
            }
        }
        bot.auto_attack(false);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if !died {
            let (dist, hp) = bot.with_model(|m| {
                m.spawns.get(&npc_id).map_or((-1.0, -1), |s| {
                    let d = ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt();
                    (d, i32::from(s.info.hp_pct))
                })
            });
            return Err(format!(
                "npc {npc_id} did not die in 20s (no OP_Death): distance {dist:.1}, hp {hp}%, damage packets {}",
                bot.op_count(ops::OP_Damage)
            ));
        }
        let killer = bot.with_model(|m| m.dead.get(&npc_id).copied());
        if killer.is_none() {
            self.out("npc_vanished_killed_by_another_bot");
            return Ok(None);
        }
        self.out("npc_deaths_seen");
        if killer != Some(u32::from(me)) {
            self.out("kills_by_others");
            return Ok(None);
        }
        self.out("kills_by_bot");
        if !bot
            .wait_op(ops::OP_ExpUpdate, xp0, Duration::from_secs(4))
            .await
        {
            // the experience goes to whoever did the most damage, not the last hit: with many
            // bots on one skeleton that is not always the killer
            self.out("kills_without_xp");
            return Ok(Some(u32::from(npc_id)));
        }
        self.out("xp_updates");
        Ok(Some(u32::from(npc_id)))
    }

    /// Open the corpse, see the coin and the item, take the item to the cursor, destroy it.
    async fn step_loot(&self, bot: &Bot, corpse: Option<u32>) -> Result<(), String> {
        let Some(corpse) = corpse else {
            self.out("loot_skipped_not_the_killer");
            return Ok(());
        };
        let money0 = bot.op_count(ops::OP_MoneyOnCorpse);
        let coin0 = bot.with_model(|m| m.corpse_coin_packets);
        let item0 = bot.op_count(ops::OP_ItemPacket);
        bot.loot_request(corpse);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if !bot
            .wait_op(ops::OP_MoneyOnCorpse, money0, Duration::from_secs(2))
            .await
        {
            return Err("loot request: no OP_MoneyOnCorpse answer".into());
        }
        // the first answer is the normal one (1); a LootAll (6) follows
        let new = (bot.op_count(ops::OP_MoneyOnCorpse) - money0) as usize;
        let responses: Vec<u8> =
            bot.with_model(|m| m.loot_responses.iter().rev().take(new).copied().collect());
        if !responses.contains(&1) {
            return Err(format!("loot request refused: responses {responses:?}"));
        }
        self.out("corpses_opened");
        if bot.with_model(|m| m.corpse_coin_packets) > coin0 {
            self.out("coin_looted");
        }
        if !bot
            .wait_op(ops::OP_ItemPacket, item0, Duration::from_secs(1))
            .await
        {
            return Err("corpse listed no item".into());
        }
        let took0 = bot.op_count(ops::OP_LootItem);
        let cursor0 = bot.op_count(ops::OP_ItemPacket);
        bot.loot_item(corpse, 23);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if !bot
            .wait_op(ops::OP_LootItem, took0, Duration::from_secs(2))
            .await
        {
            return Err("loot item: no OP_LootItem echo".into());
        }
        if !bot
            .wait_op(ops::OP_ItemPacket, cursor0, Duration::from_secs(1))
            .await
        {
            return Err("loot item: nothing arrived on the cursor".into());
        }
        self.out("items_looted");
        bot.end_loot(corpse);
        bot.destroy_cursor();
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
        Ok(())
    }

    /// Open the merchant's window. A merchant serves one customer at a time (MERCHANT_BUSY,
    /// string 1003), so with many bots wait and ask again.
    async fn open_merchant(&self, bot: &Bot, mid: u32) -> Result<(), String> {
        for attempt in 0..14u64 {
            let open0 = bot.op_count(ops::OP_ShopRequest);
            let n0 = bot.with_model(|m| m.messages.len());
            bot.open_shop(mid);
            self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
            if bot
                .wait_op(ops::OP_ShopRequest, open0, Duration::from_millis(1500))
                .await
            {
                self.out("shops_opened");
                return Ok(());
            }
            let busy = bot.with_model(|m| m.messages[n0..].contains(&1003));
            self.out(if busy {
                "merchant_busy_retries"
            } else {
                "merchant_open_unanswered_retries"
            });
            crate::time::sleep(Duration::from_millis(300 + 150 * attempt)).await;
        }
        Err("merchant never opened in 14 tries".into())
    }

    /// Buy the merchant's potion (it lands in general slot 2, slot 24) and sell it back.
    async fn step_merchant(&self, bot: &Bot) -> Result<(), String> {
        let merchant = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && s.info.name.contains("Merchant"))
                .map(|s| s.info.id)
        });
        let Some(mid) = merchant else {
            return Err("no merchant in the zone".into());
        };
        self.walk_next_to(bot, mid as u16).await;
        bot.target_id(mid as u16);
        self.open_merchant(bot, mid).await?;
        let items0 = bot.op_count(ops::OP_ItemPacket);
        let buy0 = bot.op_count(ops::OP_ShopPlayerBuy);
        bot.buy_item(mid, 1);
        if !bot
            .wait_op(ops::OP_ShopPlayerBuy, buy0, Duration::from_secs(2))
            .await
        {
            bot.close_shop(); // never leave the merchant held
            return Err("buy: no OP_ShopPlayerBuy answer".into());
        }
        self.out("items_bought");
        // it lands in the first free slot, which the bot reads from the item packet of the purchase
        if !bot
            .wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(3))
            .await
        {
            bot.close_shop();
            return Err("buy: the potion never showed in the inventory".into());
        }
        // every potion it carries (one a failed sale left too)
        let mut sold_all = true;
        while let Some(slot) = bot.item_slot(POTION_ID) {
            let sell0 = bot.op_count(ops::OP_ShopPlayerSell);
            bot.sell_item(mid, slot as u32);
            let sold = bot
                .wait_op(ops::OP_ShopPlayerSell, sell0, Duration::from_secs(2))
                .await;
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            if !sold {
                sold_all = false;
                break;
            }
            bot.forget_slot(slot);
        }
        bot.close_shop();
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
        if !sold_all {
            return Err("sell: no OP_ShopPlayerSell answer".into());
        }
        self.out("items_sold");
        Ok(())
    }

    /// Cast the self buff (gem 2) until an OP_Buff arrives; fizzles are counted.
    async fn step_spell(&self, bot: &Bot) -> Result<(), String> {
        let me = bot.with_model(|m| m.me.id as u32);
        let buff0 = bot.op_count(ops::OP_Buff);
        let fizzle0 = bot.with_model(fizzles);
        let mut landed = false;
        for _ in 0..8 {
            bot.cast_spell(SOAK_BUFF_SPELL_ID, me, 2);
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            // the answer to this cast (the buff, or the interrupt of a fizzle), not a fixed 900 ms: on a loaded
            // zone the buff lands later, and a second cast then cancelled the first one in flight
            let before = bot.with_model(fizzles);
            let answered = bot
                .wait_until(
                    |m| {
                        m.op_counts.get(&ops::OP_Buff.0).copied().unwrap_or(0) > buff0
                            || fizzles(m) > before
                    },
                    Duration::from_secs(6),
                )
                .await
                .is_ok();
            if answered && bot.op_count(ops::OP_Buff) > buff0 {
                landed = true;
                break;
            }
        }
        self.metrics.outcome(
            "spell_interrupts_or_fizzles",
            (bot.with_model(fizzles) - fizzle0) as u64,
        );
        if !landed {
            return Err("self buff never landed in 8 casts".into());
        }
        self.out("spells_landed");
        Ok(())
    }

    fn rec(&self, kind: StepKind, t0: Instant, finding: &str, r: &Result<(), String>) {
        self.metrics.record_step(kind, t0.elapsed(), r.is_ok());
        if let Err(e) = r {
            self.record_finding(finding, kind.name(), e);
        }
    }

    /// /gu: the world sends the line back to every guild member, the sender included.
    async fn step_guild(&self, bot: &Bot) -> Result<(), String> {
        let msg = format!("soak guild {} tick", self.idx);
        let mut ev = bot.events();
        bot.guild_say(&msg);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        let echoed = |e: &Event| matches!(e, Event::Chat(c) if c.channel == 0 && c.text == msg);
        if ev.wait_for(echoed, Duration::from_secs(3)).await.is_ok() {
            self.out("guild_chat_echoed");
            return Ok(());
        }
        // not in 3 s: a stall or a loss? Wait longer for this line (a late one is counted, not a failure) and
        // send a second one (a loss of the first does not repeat)
        bot.guild_say(&format!("{msg} again"));
        if ev.wait_for(echoed, Duration::from_secs(8)).await.is_ok() {
            self.out("guild_chat_echoed_late");
            return Ok(());
        }
        let again = format!("{msg} again");
        let second = ev
            .wait_for(
                |e| matches!(e, Event::Chat(c) if c.channel == 0 && c.text == again),
                Duration::from_secs(2),
            )
            .await
            .is_ok();
        Err(format!(
            "guild chat not echoed in 11 s (the second line {})",
            if second { "was" } else { "was not either" }
        ))
    }

    /// Say 'soaktask' (the soak's global player script assigns the task), wait for its description, cancel it so the next loop can
    /// accept it again.
    async fn step_task(&self, bot: &Bot) -> Result<(), String> {
        let mut cancel = 0u32.to_le_bytes().to_vec();
        cancel.extend(0u32.to_le_bytes());
        // A task left active (a description that came after the wait of an earlier loop, so the loop never
        // cancelled it) makes the zone refuse the next one ("You are already working on a task"), and the task
        // is saved with the character: every later loop would fail. The zone answers a cancel of an empty slot
        // too, so a clean slate costs one packet.
        let mut ev = bot.events();
        bot.send_raw(ops::OP_CancelTask, cancel.clone());
        let _ = ev
            .wait_for(
                |e| matches!(e, Event::Other(o) if *o == ops::OP_CancelTask.0),
                Duration::from_secs(5),
            )
            .await;
        let (n0, t0) = bot.with_model(|m| (m.messages.len(), m.texts.len()));
        let mut ev = bot.events();
        bot.say("soaktask");
        if let Err(e) = ev
            .wait_for(
                |e| matches!(e, Event::Other(o) if *o == ops::OP_TaskDescription.0),
                Duration::from_secs(6),
            )
            .await
        {
            // leave nothing behind for the next loop, and say what the zone said
            bot.send_raw(ops::OP_CancelTask, cancel);
            let (msgs, texts) =
                bot.with_model(|m| (m.messages[n0..].to_vec(), m.texts[t0..].to_vec()));
            return Err(format!(
                "no task description after the script assigned the task: {e}, messages {msgs:?}, texts {texts:?}"
            ));
        }
        self.out("tasks_accepted");
        bot.send_raw(ops::OP_CancelTask, cancel);
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
        ev.wait_for(
            |e| matches!(e, Event::Other(o) if *o == ops::OP_CancelTask.0),
            Duration::from_secs(5),
        )
        .await
        .map_err(|e| format!("no cancel reply: {e}"))?;
        self.out("tasks_cancelled");
        Ok(())
    }

    /// Buy flour and water from the merchant, put them in the oven in general slot 1 (23) and
    /// combine. The step fails unless the server says the combine happened (succeeded or failed
    /// its roll), not "missing components".
    async fn step_tradeskill(&self, bot: &Bot) -> Result<(), String> {
        const RESULTS: [u32; 5] = [339, 336, 338, 334, 3456];
        let merchant = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && s.info.name.contains("Merchant"))
                .map(|s| s.info.id)
        });
        let Some(mid) = merchant else {
            return Err("no merchant to buy ingredients from".into());
        };
        // the oven is wherever the bot's inventory has it (a trade or a parcel put it back in the first free slot)
        let Some(oven) = bot.item_slot(OVEN_ID) else {
            self.out("tradeskill_skipped_no_oven");
            return Ok(());
        };
        self.walk_next_to(bot, mid as u16).await;
        bot.target_id(mid as u16);
        self.open_merchant(bot, mid).await?;
        for (n, (merchant_slot, bag_sub)) in [(2u32, 0i16), (3, 1)].into_iter().enumerate() {
            let ingredient = INGREDIENT_IDS[n];
            let slot = self
                .buy_ingredient(bot, mid, merchant_slot, ingredient)
                .await?;
            bot.move_item_to_bag(slot, oven, bag_sub);
            crate::time::sleep(Duration::from_millis(150)).await;
        }
        bot.close_shop();
        self.out("ingredients_bought");
        let n0 = bot.with_model(|m| m.messages.len());
        bot.combine(oven);
        self.metrics.packets_sent.fetch_add(8, Ordering::Relaxed);
        bot.wait_until(
            |m| m.messages[n0..].iter().any(|i| RESULTS.contains(i)),
            Duration::from_secs(3),
        )
        .await
        .map_err(|e| format!("no combine result message: {e}"))?;
        let ids = bot.with_model(|m| m.messages[n0..].to_vec());
        if ids.contains(&339) {
            self.out("combines_succeeded");
        } else if ids.contains(&336) {
            self.out("combines_failed_roll");
        } else {
            return Err(format!("combine did not happen, messages {ids:?}"));
        }
        // the product (or the failure item) is on the cursor
        bot.destroy_cursor();
        Ok(())
    }

    /// Buy one ingredient from the merchant (whose window is open) and return the slot it landed in. A
    /// stackable ingredient merges into the stack the bot already holds: what shows a purchase is the item
    /// packet that comes with it, not one more slot. The shop is closed on a failure.
    async fn buy_ingredient(
        &self,
        bot: &Bot,
        mid: u32,
        merchant_slot: u32,
        ingredient: u32,
    ) -> Result<i16, String> {
        let items0 = bot.op_count(ops::OP_ItemPacket);
        let buy0 = bot.op_count(ops::OP_ShopPlayerBuy);
        bot.buy_item(mid, merchant_slot);
        if !bot
            .wait_op(ops::OP_ShopPlayerBuy, buy0, Duration::from_secs(2))
            .await
        {
            bot.close_shop();
            return Err(format!("ingredient {merchant_slot} not sold"));
        }
        // it lands in the first free slot
        if !bot
            .wait_op(ops::OP_ItemPacket, items0, Duration::from_secs(3))
            .await
        {
            bot.close_shop();
            return Err(format!(
                "ingredient {merchant_slot} never showed in the inventory"
            ));
        }
        bot.item_slot(ingredient).ok_or_else(|| {
            bot.close_shop();
            format!("ingredient {merchant_slot} not in the inventory")
        })
    }

    /// The combine in a world container: buy the two ingredients, walk to the nearest forge, click it
    /// (OP_ClickObject), put them into its slots through the cursor (OP_MoveItem to 4000 and 4001), combine
    /// there (OP_TradeSkillCombine, slot 1000) and close it again. One forge serves one customer: a busy one
    /// is skipped.
    async fn step_world_combine(&self, bot: &Bot) -> Result<(), String> {
        let forge = bot.with_model(|m| {
            let d = |o: &&crate::wire::ObjectInfo| (o.x - m.me.x).powi(2) + (o.y - m.me.y).powi(2);
            m.objects
                .values()
                .filter(|o| o.kind == 17)
                .min_by(|a, b| d(a).total_cmp(&d(b)))
                .map(|o| (o.drop_id, o.x, o.y, o.z))
        });
        let Some((forge, fx, fy, fz)) = forge else {
            self.out("world_combine_no_forge");
            return Ok(());
        };
        let merchant = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && s.info.name.contains("Merchant"))
                .map(|s| s.info.id)
        });
        let Some(mid) = merchant else {
            return Err("no merchant to buy ingredients from".into());
        };
        self.walk_next_to(bot, mid as u16).await;
        bot.target_id(mid as u16);
        self.open_merchant(bot, mid).await?;
        let mut slots = [0i16; 2];
        for (n, merchant_slot) in [2u32, 3].into_iter().enumerate() {
            slots[n] = self
                .buy_ingredient(bot, mid, merchant_slot, INGREDIENT_IDS[n])
                .await?;
        }
        bot.close_shop();
        self.out("world_ingredients_bought");
        let _ = bot
            .move_to_and_wait(fx, fy, fz, Duration::from_secs(10))
            .await;
        let (act0, t0) = (
            bot.op_count(ops::OP_ClickObjectAction),
            bot.with_model(|m| m.texts.len()),
        );
        bot.click_object(forge);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if !bot
            .wait_op(ops::OP_ClickObjectAction, act0, Duration::from_secs(3))
            .await
        {
            return Err("the forge click was not answered".into());
        }
        crate::time::sleep(Duration::from_millis(250)).await;
        if bot.with_model(|m| {
            m.texts[t0..]
                .iter()
                .any(|t| t.contains("Someone else is using that"))
        }) {
            // the ingredients stay in the bag; the next loop merges into them
            self.out("world_combine_busy");
            return Ok(());
        }
        let r = self.world_combine_in_open_forge(bot, slots).await;
        // the client's close: an empty OP_ClickObjectAction; what is left in the container comes back
        bot.send_raw(ops::OP_ClickObjectAction, vec![]);
        r
    }

    async fn world_combine_in_open_forge(&self, bot: &Bot, slots: [i16; 2]) -> Result<(), String> {
        const RESULTS: [u32; 5] = [339, 336, 338, 334, 3456];
        for (n, slot) in slots.into_iter().enumerate() {
            bot.move_item_slot(slot as u32, 33, 0);
            bot.move_item_slot(33, 4000 + n as u32, 0);
            crate::time::sleep(Duration::from_millis(150)).await;
        }
        let n0 = bot.with_model(|m| m.messages.len());
        bot.combine_world();
        self.metrics.packets_sent.fetch_add(5, Ordering::Relaxed);
        bot.wait_until(
            |m| m.messages[n0..].iter().any(|i| RESULTS.contains(i)),
            Duration::from_secs(3),
        )
        .await
        .map_err(|e| format!("no world combine result message: {e}"))?;
        let ids = bot.with_model(|m| m.messages[n0..].to_vec());
        if ids.contains(&339) {
            self.out("world_combines_succeeded");
        } else if ids.contains(&336) {
            self.out("world_combines_failed_roll");
        } else {
            return Err(format!("world combine did not happen, messages {ids:?}"));
        }
        // the product (or the failure item) is on the cursor
        bot.destroy_cursor();
        Ok(())
    }

    /// Click the nearest door; it must move.
    async fn step_door(&self, bot: &Bot) -> Result<(), String> {
        let door = bot.with_model(|m| {
            m.doors
                .values()
                .min_by(|a, b| {
                    let d =
                        |x: &crate::wire::DoorInfo| (x.x - m.me.x).powi(2) + (x.y - m.me.y).powi(2);
                    d(a).total_cmp(&d(b))
                })
                .map(|d| d.id)
        });
        let Some(door) = door else {
            return Err("no doors in the zone".into());
        };
        let mut ev = bot.events();
        let moved0 = bot.op_count(ops::OP_MoveDoor);
        bot.click_door(door);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if ev
            .wait_for(
                |e| matches!(e, Event::DoorMoved { id, .. } if *id == door),
                Duration::from_millis(2000),
            )
            .await
            .is_ok()
        {
            self.out("doors_moved");
            return Ok(());
        }
        // The 50 bots click the same nearest door: one that is still open from another bot's click does not move
        // again (a timer door). A move of any door in the window says the zone is answering; none is a finding.
        if bot.op_count(ops::OP_MoveDoor) > moved0 {
            self.out("door_busy_moved_by_another_bot");
            return Ok(());
        }
        Err(format!(
            "door {door} did not move after the click and nothing else moved either"
        ))
    }

    /// Dismiss a pet left from an earlier loop (/pet get lost), then summon one and see it spawn.
    async fn step_pet(&self, bot: &Bot) -> Result<(), String> {
        let own = format!("{}`s_pet", self.charname());
        let has_pet = |m: &crate::model::Model| {
            m.spawns
                .values()
                .any(|s| s.info.is_npc && s.info.name.starts_with(&own))
        };
        if bot.with_model(has_pet) {
            let n0 = bot.with_model(|m| m.messages.len());
            bot.pet_command(29, 0); // PET_GETLOST
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            // (the model also lists the previous session's pet after a relog until its delete arrives; a zone stall
            // of several seconds delays that, so the wait is long)
            if bot
                .wait_until(|m| !has_pet(m), Duration::from_secs(20))
                .await
                .is_err()
            {
                let (pets, msgs) = bot.with_model(|m| {
                    (
                        m.spawns
                            .values()
                            .filter(|s| s.info.name.starts_with(&own))
                            .map(|s| format!("{}:{}", s.info.id, s.info.name))
                            .collect::<Vec<_>>(),
                        m.messages[n0..].to_vec(),
                    )
                });
                return Err(format!(
                    "pet stayed after /pet get lost: {pets:?}, messages {msgs:?}"
                ));
            }
            self.out("pets_dismissed");
        }
        let me = bot.with_model(|m| m.me.id as u32);
        // A level 1 caster fizzles most casts (the SPELL_FIZZLE line + OP_ManaChange): try again.
        for _ in 0..8 {
            bot.cast_spell(SOAK_PET_SPELL_ID, me, 1);
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            // the pet, or the interrupt of a fizzle: not a fixed 900 ms (a cast that lands after it was
            // cancelled by the next one made a second summon)
            let before = bot.with_model(fizzles);
            if bot
                .wait_until(
                    |m| has_pet(m) || fizzles(m) > before,
                    Duration::from_secs(6),
                )
                .await
                .is_ok()
                && bot.with_model(has_pet)
            {
                self.out("pets_summoned");
                // the pet kinds' commands: report health, follow, guard here, sit, stand up (the zone answers
                // with a message or nothing; a panic or a stuck pet shows in the server log)
                for command in [0u32, 4, 5, 6, 8] {
                    bot.pet_command(command, 0);
                    self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
                    crate::time::sleep(Duration::from_millis(60)).await;
                }
                self.out("pet_commands_sent");
                return Ok(());
            }
        }
        Err("pet did not spawn in 8 casts".into())
    }

    /// Wait until the partner has reached the same loop's step (`slots[partner] == loop_no`);
    /// false if it did not in `secs` or has already gone past it.
    async fn partner_at(slots: &[AtomicU64], partner: usize, loop_no: u64, secs: u64) -> bool {
        let end = eq_clock::real::now() + Duration::from_secs(secs);
        loop {
            let at = slots[partner].load(Ordering::Acquire);
            if at >= loop_no {
                return at == loop_no;
            }
            if eq_clock::real::now() >= end {
                return false;
            }
            crate::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Pairs: the even bot invites its partner, the partner accepts; both must see a group
    /// packet. The pair meets per loop number (not on a shared barrier: a barrier pairs the wrong
    /// loops once one side skips a step).
    async fn step_group(&self, bot: &Bot) -> Result<(), String> {
        let inviter = self.idx.is_multiple_of(2);
        let partner = if inviter { self.idx + 1 } else { self.idx - 1 };
        if partner >= self.cfg.num_bots {
            return Ok(());
        }
        let coord = &self.group_coord;
        let loop_no = self.loop_no.load(Ordering::Acquire);
        let invite_notify = &coord.invites[self.idx / 2];
        // RoF2 sends the roster as OP_GroupUpdateB; the inviter also gets OP_GroupFollow
        let group_total = |m: &crate::model::Model| {
            [
                ops::OP_GroupUpdate,
                ops::OP_GroupUpdateB,
                ops::OP_GroupFollow,
            ]
            .iter()
            .map(|o| m.op_counts.get(&o.0).copied().unwrap_or(0))
            .sum::<u64>()
        };
        let g0 = bot.with_model(group_total);
        let n0 = bot.with_model(|m| m.messages.len());
        let t0 = bot.with_model(|m| m.texts.len());
        // taken before the meeting: the invite can arrive as soon as both sides are through it
        let inv0 = bot.op_count(ops::OP_GroupInvite);

        coord.reached[self.idx].store(loop_no, Ordering::Release);
        // a partner that already left this loop's step gave up waiting for us
        if !Self::partner_at(&coord.reached, partner, loop_no, 3).await
            || coord.left[partner].load(Ordering::Acquire) >= loop_no
        {
            coord.left[self.idx].store(loop_no, Ordering::Release);
            self.out("group_skipped_partner_not_at_the_step");
            return Ok(());
        }

        let result = if inviter {
            bot.group_invite(&bot_char_name(partner));
            invite_notify.notify_one();
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            let formed = bot
                .wait_until(|m| group_total(m) > g0, Duration::from_secs(3))
                .await
                .is_ok();
            if formed {
                bot.group_say("soak group chat");
                crate::time::sleep(Duration::from_millis(200)).await;
            }
            // leave in any case: a group formed late must not block the next invite
            bot.group_disband();
            self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
            if formed {
                self.out("groups_formed");
                Ok(())
            } else {
                let (msgs, texts, chat, same_zone) = bot.with_model(|m| {
                    (
                        m.messages[n0..].to_vec(),
                        m.texts[t0..].to_vec(),
                        m.chat.len(),
                        m.spawns
                            .values()
                            .any(|s| s.info.name == bot_char_name(partner)),
                    )
                });
                Err(format!(
                    "group not formed: no group packet for the inviter, messages {msgs:?}, texts {texts:?}, chat lines {chat}, partner in my zone {same_zone}, zone {}",
                    bot.with_model(|m| m.me.zone_id)
                ))
            }
        } else {
            let _ = eq_clock::real::timeout(Duration::from_secs(2), invite_notify.notified()).await;
            // accept only an invite that arrived; one that did not is the server's, not ours
            if bot
                .wait_op(ops::OP_GroupInvite, inv0, Duration::from_secs(3))
                .await
            {
                bot.group_accept(&bot_char_name(partner));
                self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
                let joined = bot
                    .wait_until(|m| group_total(m) > g0, Duration::from_secs(3))
                    .await
                    .is_ok();
                bot.group_disband();
                if joined {
                    self.out("group_joins");
                    Ok(())
                } else {
                    Err("group not formed: no group packet for the invitee".into())
                }
            } else {
                let same_zone = bot.with_model(|m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name == bot_char_name(partner))
                });
                Err(format!(
                    "group: the invite never reached the invitee (partner in my zone {same_zone}, zone {})",
                    bot.with_model(|m| m.me.zone_id)
                ))
            }
        };
        coord.left[self.idx].store(loop_no, Ordering::Release);
        let _ = Self::partner_at(&coord.left, partner, loop_no, 5).await;
        result
    }

    /// The pair of this bot and the loop number, once both are at the step (None: no partner, or it did not
    /// come in time). `true` for the one that starts it (the even bot).
    async fn pair_meet(&self, coord: &GroupCoordination) -> Option<(bool, usize, u64)> {
        let inviter = self.idx.is_multiple_of(2);
        let partner = if inviter { self.idx + 1 } else { self.idx - 1 };
        if partner >= self.cfg.num_bots {
            return None;
        }
        let loop_no = self.loop_no.load(Ordering::Acquire);
        coord.reached[self.idx].store(loop_no, Ordering::Release);
        if !Self::partner_at(&coord.reached, partner, loop_no, 3).await
            || coord.left[partner].load(Ordering::Acquire) >= loop_no
        {
            coord.left[self.idx].store(loop_no, Ordering::Release);
            self.out("pair_skipped_partner_not_at_the_step");
            return None;
        }
        Some((inviter, partner, loop_no))
    }

    /// Leave the meeting and wait for the partner to leave too.
    async fn pair_leave(&self, coord: &GroupCoordination, partner: usize, loop_no: u64) {
        coord.left[self.idx].store(loop_no, Ordering::Release);
        let _ = Self::partner_at(&coord.left, partner, loop_no, 8).await;
    }

    fn partner_spawn_id(bot: &Bot, partner: usize) -> Option<u32> {
        let name = bot_char_name(partner);
        bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name == name)
                .map(|s| s.info.id)
        })
    }

    /// Pairs trade the tradeskill oven (slot 23) for each other's: every third loop completes, then the
    /// even bot cancels, then the odd one (the RoF2 client answers a forwarded cancel with its own). Both
    /// put the same slot in the window, so each is back to an oven in slot 23 whatever the way it ends.
    async fn step_trade(&self, bot: &Bot) -> Result<(), String> {
        let coord = self.trade_coord.clone();
        let has_oven = bot.item_slot(OVEN_ID).is_some();
        coord.ready[self.idx].store(has_oven, Ordering::Release);
        let Some((inviter, partner, loop_no)) = self.pair_meet(&coord).await else {
            return Ok(());
        };
        // a pair trades ovens only when both have one (else the one that has it would give it away for nothing)
        if !(has_oven && coord.ready[partner].load(Ordering::Acquire)) {
            self.out("trade_skipped_no_oven");
            self.pair_leave(&coord, partner, loop_no).await;
            return Ok(());
        }
        let r = self
            .trade_with(bot, inviter, partner, (loop_no % 3) as u8)
            .await;
        if r.is_err()
            && let Some(pid) = Self::partner_spawn_id(bot, partner)
        {
            // a trade the other side opened late, or one that did not finish, keeps the oven in the window:
            // close it, or the next buy lands in slot 23 and the parcel step sends the potion
            bot.trade_cancel(pid);
            crate::time::sleep(Duration::from_millis(800)).await;
        }
        self.pair_leave(&coord, partner, loop_no).await;
        r
    }

    async fn trade_with(
        &self,
        bot: &Bot,
        inviter: bool,
        partner: usize,
        variant: u8,
    ) -> Result<(), String> {
        let Some(pid) = Self::partner_spawn_id(bot, partner) else {
            self.out("trade_skipped_partner_not_in_my_zone");
            return Ok(());
        };
        let wait = Duration::from_secs(12);
        let req0 = bot.op_count(ops::OP_TradeRequest);
        let ack0 = bot.op_count(ops::OP_TradeRequestAck);
        let fin0 = bot.op_count(ops::OP_FinishTrade);
        let can0 = bot.op_count(ops::OP_CancelTrade);
        let acc0 = bot.op_count(ops::OP_TradeAcceptClick);
        // the meeting is over: wait until the other side is ready to see the request
        crate::time::sleep(Duration::from_millis(300)).await;
        if inviter {
            bot.trade_request(pid);
            if !bot.wait_op(ops::OP_TradeRequestAck, ack0, wait).await {
                return Err("trade: the request was not answered".into());
            }
        } else {
            if !bot.wait_op(ops::OP_TradeRequest, req0, wait).await {
                return Err("trade: no request arrived".into());
            }
            bot.trade_request_ack(pid);
        }
        self.metrics.packets_sent.fetch_add(4, Ordering::Relaxed);
        // the oven goes through the cursor into the window
        let Some(oven) = bot.item_slot(OVEN_ID) else {
            return Err("trade: no oven to put in the window".into());
        };
        bot.move_item_slot(oven as u32, 33, 0);
        bot.move_item_slot(33, 3000, 0);
        crate::time::sleep(Duration::from_millis(700)).await;
        match variant {
            0 => {
                // both accept: the odd one first, the even one when it sees it (an add resets an accept)
                if inviter {
                    if !bot.wait_op(ops::OP_TradeAcceptClick, acc0, wait).await {
                        return Err("trade: the partner's accept never showed".into());
                    }
                    bot.trade_accept(pid);
                } else {
                    bot.trade_accept(pid);
                }
                if !bot.wait_op(ops::OP_FinishTrade, fin0, wait).await {
                    return Err("trade: not finished after both accepted".into());
                }
                if inviter {
                    self.out("trades_completed");
                }
            }
            1 | 2 => {
                // the even bot cancels in variant 1, the odd one in variant 2
                let canceller = inviter == (variant == 1);
                if canceller {
                    bot.trade_cancel(pid);
                    // the window is closed with the answer of the forwarded cancel
                    crate::time::sleep(Duration::from_millis(500)).await;
                } else {
                    if !bot.wait_op(ops::OP_CancelTrade, can0, wait).await {
                        return Err("trade: the partner's cancel never arrived".into());
                    }
                    // what the RoF2 client does: its own cancel in answer
                    bot.trade_cancel(pid);
                }
                if inviter {
                    self.out(if variant == 1 {
                        "trades_cancelled_by_the_asker"
                    } else {
                        "trades_cancelled_by_the_tradee"
                    });
                }
            }
            _ => {}
        }
        self.metrics.packets_sent.fetch_add(4, Ordering::Relaxed);
        // everything is settled before the next step uses the oven
        crate::time::sleep(Duration::from_millis(400)).await;
        Ok(())
    }

    /// Pairs: a duel asked for and accepted (OP_RequestDuel, OP_DuelAccept); it ends when the pair hops zones
    /// (a duelist who leaves loses).
    async fn step_duel(&self, bot: &Bot) -> Result<(), String> {
        let coord = self.duel_coord.clone();
        let Some((inviter, partner, loop_no)) = self.pair_meet(&coord).await else {
            return Ok(());
        };
        let r = async {
            let Some(pid) = Self::partner_spawn_id(bot, partner) else {
                self.out("duel_skipped_partner_not_in_my_zone");
                return Ok(());
            };
            let me = bot.with_model(|m| m.me.id as u32);
            let le = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
            let wait = Duration::from_secs(4);
            let req0 = bot.op_count(ops::OP_RequestDuel);
            let acc0 = bot.op_count(ops::OP_DuelAccept);
            crate::time::sleep(Duration::from_millis(300)).await;
            if inviter {
                bot.send_raw(ops::OP_RequestDuel, le(&[pid, me]));
            } else {
                if !bot.wait_op(ops::OP_RequestDuel, req0, wait).await {
                    return Err("duel: no challenge arrived".into());
                }
                bot.send_raw(ops::OP_DuelAccept, le(&[pid, me]));
            }
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            if !bot.wait_op(ops::OP_DuelAccept, acc0, wait).await {
                return Err("duel: not told that the duel began".into());
            }
            if inviter {
                self.out("duels_started");
            }
            Ok(())
        }
        .await;
        self.pair_leave(&coord, partner, loop_no).await;
        r
    }

    /// Pairs exchange ovens by parcel: each sends its oven (slot 23) to the other through the merchant,
    /// waits for the parcel of the other and retrieves it (it lands in the freed slot 23).
    async fn step_parcel(&self, bot: &Bot) -> Result<(), String> {
        let coord = self.parcel_coord.clone();
        let has_oven = bot.item_slot(OVEN_ID).is_some();
        coord.ready[self.idx].store(has_oven, Ordering::Release);
        let Some((_, partner, loop_no)) = self.pair_meet(&coord).await else {
            return Ok(());
        };
        if !(has_oven && coord.ready[partner].load(Ordering::Acquire)) {
            self.out("parcel_skipped_no_oven");
            self.pair_leave(&coord, partner, loop_no).await;
            return Ok(());
        }
        let r = self.parcel_with(bot, partner).await;
        if r.is_err() {
            // a send the zone answered late, or a parcel that came later than the wait: the oven is in a
            // mailbox and slot 23 is free for the next purchase. Ask for it from every slot a mailbox fills
            // (a retrieve that finds nothing there is refused and harmless).
            let mid = bot.with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.is_npc && s.info.name.contains("Merchant"))
                    .map(|s| s.info.id)
            });
            let me = bot.with_model(|m| m.me.id as u32);
            if let Some(mid) = mid {
                crate::time::sleep(Duration::from_secs(3)).await;
                for slot in 1..=4u32 {
                    let mut retrieve = Vec::new();
                    for v in [mid, me, slot, 1_900_101u32] {
                        retrieve.extend(v.to_le_bytes());
                    }
                    bot.send_raw(ops::OP_ShopRetrieveParcel, retrieve);
                    crate::time::sleep(Duration::from_millis(300)).await;
                }
            }
        }
        self.pair_leave(&coord, partner, loop_no).await;
        r
    }

    async fn parcel_with(&self, bot: &Bot, partner: usize) -> Result<(), String> {
        let merchant = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && s.info.name.contains("Merchant"))
                .map(|s| s.info.id)
        });
        let Some(mid) = merchant else {
            return Err("parcel: no merchant in the zone".into());
        };
        let me = bot.with_model(|m| m.me.id as u32);
        let wait = Duration::from_secs(20);
        let sent0 = bot.op_count(ops::OP_ShopSendParcel);
        let ret0 = bot.op_count(ops::OP_ShopRetrieveParcel);
        let del0 = bot.op_count(ops::OP_ShopDeleteParcel);
        let (n0, t0) = bot.with_model(|m| (m.messages.len(), m.texts.len()));
        let mut p: eq_rof2::structs::rof2::Parcel_Struct = eq_rof2::pod::zeroed();
        p.npc_id = mid;
        let Some(oven) = bot.item_slot(OVEN_ID) else {
            return Err("parcel: no oven to send".into());
        };
        p.inventory_slot = eq_rof2::slots::server_to_rof2_typeless_slot(
            oven as u32,
            eq_rof2::consts::eq::invtype::typePossessions,
        );
        p.quantity = 1;
        p.money_flag = 0;
        let mut to = p.send_to;
        for (i, c) in bot_char_name(partner).bytes().enumerate() {
            to[i] = c as i8;
        }
        p.send_to = to;
        // both are through the meeting; the first one's parcel may arrive before the second sends: fine
        bot.send_raw(ops::OP_ShopSendParcel, eq_rof2::pod::bytes(&p).to_vec());
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if !bot.wait_op(ops::OP_ShopSendParcel, sent0, wait).await {
            return Err("parcel: the send was not answered".into());
        }
        // the oven is in the partner's mailbox now
        bot.forget_slot(oven);
        // the parcel of the partner: "You have received a new parcel delivery" (string 6465) when the world
        // delivers it (the icon packets also come with the bot's own send, so they say nothing)
        if bot
            .wait_until(|m| m.messages[n0..].contains(&6465), wait)
            .await
            .is_err()
        {
            return Err("parcel: the partner's parcel never arrived".into());
        }
        // the first parcel of an empty mailbox is slot 1
        let mut retrieve = Vec::new();
        for v in [mid, me, 1, 1_900_101u32] {
            retrieve.extend(v.to_le_bytes());
        }
        bot.send_raw(ops::OP_ShopRetrieveParcel, retrieve);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        if !bot.wait_op(ops::OP_ShopRetrieveParcel, ret0, wait).await {
            return Err("parcel: the retrieve was not answered".into());
        }
        // a retrieve the zone refuses is answered too: the parcel is only gone from the window when it worked
        if !bot
            .wait_op(ops::OP_ShopDeleteParcel, del0, Duration::from_secs(2))
            .await
        {
            let (msgs, texts) =
                bot.with_model(|m| (m.messages[n0..].to_vec(), m.texts[t0..].to_vec()));
            return Err(format!(
                "parcel: the retrieve was refused, messages {msgs:?}, texts {texts:?}"
            ));
        }
        // and the partner's oven is in the inventory
        if bot
            .wait_until(
                |m| m.inv.values().any(|&i| i == OVEN_ID),
                Duration::from_secs(3),
            )
            .await
            .is_err()
        {
            return Err("parcel: the retrieved oven never showed in the inventory".into());
        }
        self.out("parcels_exchanged");
        crate::time::sleep(Duration::from_millis(400)).await;
        Ok(())
    }

    /// Hop to the neighbour zone and back; the bot must be in the start zone again afterwards
    /// (the NPC steps need its NPCs).
    async fn step_zone_neighbour(&self, bot: &Bot) -> Result<(), String> {
        let neighbour = self.cfg.neighbour_zone_id as u16;
        let start = self.cfg.start_zone_id as u16;
        for target in [neighbour, start] {
            let mut ok = false;
            for _ in 0..2 {
                if bot.with_model(|m| m.me.zone_id) == target {
                    ok = true;
                    break;
                }
                let mut ev = bot.events();
                bot.zone_to(target, 0);
                self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
                let _ = ev
                    .wait_for(|e| matches!(e, Event::ZonedIn), Duration::from_secs(12))
                    .await;
                ok = bot.with_model(|m| m.me.zone_id) == target;
                if ok {
                    break;
                }
            }
            if !ok {
                let at = bot.with_model(|m| m.me.zone_id);
                return Err(format!("zone hop to {target} failed, still in zone {at}"));
            }
            self.out("zone_hops");
            // Do not come straight back: the zone keeps the old session until its stream is
            // closed, and admitting the same account again kicks that session, whose
            // destruction then removes the new admission (upstream Client::~Client RemoveAuth by
            // name and lskey): "failed zone auth check". A player takes longer than this.
            crate::time::sleep(Duration::from_millis(2500)).await;
        }
        Ok(())
    }

    async fn step_camp_relog(&self, bot: Bot) -> Result<Bot, String> {
        // Camp, and wait for the server to finish with the session before logging in again: a
        // new zone entry while the old client is still in the zone makes the zone "ghost" it
        // (upstream client_packet.cpp: the same line and the same Save + Disconnect).
        let t_camp = eq_clock::real::now();
        bot.camp(Duration::from_millis(500))
            .await
            .map_err(|e| format!("camp did not finish: {e}"))?;
        if t_camp.elapsed() > Duration::from_secs(10) {
            self.out("camps_slower_than_10s");
        }
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
        self.out("camps_finished");

        drop(bot);
        crate::time::sleep(Duration::from_millis(2000)).await;

        // Relog (with retry)
        match self.step_login_and_zone_in().await {
            Ok(b) => Ok(b),
            Err(_) => {
                crate::time::sleep(Duration::from_millis(1500)).await;
                self.step_login_and_zone_in().await
            }
        }
    }
}

/// How many fizzle lines (SPELL_FIZZLE, string 173) the zone has sent: upstream reports a fizzle with that message
/// and an OP_ManaChange, not an OP_InterruptCast.
fn fizzles(m: &crate::Model) -> usize {
    m.messages.iter().filter(|id| **id == 173).count()
}

#[cfg(test)]
mod log_scan_tests {
    use super::ServerLogCollector;

    /// A zone without map files logs "No map for [qeynos] (... os error 2)" at Info; the scan counted it as a
    /// server error. Before, every comparison run reported one error per zone with no map.
    #[test]
    fn info_lines_quoting_an_error_are_not_errors() {
        let c = ServerLogCollector::new();
        c.push("[zone2]   Zone |    Info    | rust_zone::zone_npcs No map for [qeynos] (No such file or directory (os error 2))".into());
        c.push("[zone2]   Zone |    Error   | rust_zone::db query failed".into());
        c.push("thread 'main' panicked at src/main.rs:1".into());
        let e = c.scan_errors();
        assert_eq!(e.len(), 2, "{e:?}");
        assert!(e[0].contains("query failed"));
    }
}
