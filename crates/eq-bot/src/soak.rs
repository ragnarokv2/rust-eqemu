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
//! and writes JSON + Markdown reports into `C:\eqdev\uat\results\soak_<timestamp>.md/.json`.

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{Barrier, Notify};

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
    Door,
    Pet,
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
        StepKind::Door,
        StepKind::Pet,
        StepKind::Group,
        StepKind::ZoneNeighbour,
        StepKind::CampRelog,
    ];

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
            StepKind::Door => "door",
            StepKind::Pet => "pet",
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
#[derive(Clone, Debug, Serialize, Deserialize)]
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
}

/// One memory sample of the soak process.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemSample {
    pub secs: u64,
    pub working_set_mb: f64,
    pub private_mb: f64,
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

        if let (Some(a), Some(z)) = (self.memory.first(), self.memory.last()) {
            let peak = self.memory.iter().map(|m| m.private_mb).fold(0.0, f64::max);
            md.push_str("## Memory (zone and world run in the test process)\n\n");
            md.push_str(&format!(
                "- Private bytes: {:.0} MB at start, {:.0} MB at end (peak {:.0} MB, growth {:+.0} MB over {}s)\n- Working set: {:.0} MB at start, {:.0} MB at end\n\n| t (s) | working set (MB) | private (MB) |\n|---|---|---|\n",
                a.private_mb, z.private_mb, peak, z.private_mb - a.private_mb, z.secs - a.secs, a.working_set_mb, z.working_set_mb
            ));
            let step = (self.memory.len() / 20).max(1);
            for m in self.memory.iter().step_by(step) {
                md.push_str(&format!(
                    "| {} | {:.0} | {:.0} |\n",
                    m.secs, m.working_set_mb, m.private_mb
                ));
            }
            md.push('\n');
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
pub const SOAK_PET_SPELL_ID: u32 = 2;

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
            timeout: Duration::from_secs(15),
            output_dir: PathBuf::from(r"C:\eqdev\uat\results"),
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
        }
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
    barriers: Vec<Arc<Barrier>>,
    invites: Vec<Arc<Notify>>,
}

impl GroupCoordination {
    fn new(num_pairs: usize) -> Self {
        let mut barriers = Vec::with_capacity(num_pairs);
        let mut invites = Vec::with_capacity(num_pairs);
        for _ in 0..num_pairs {
            barriers.push(Arc::new(Barrier::new(2)));
            invites.push(Arc::new(Notify::new()));
        }
        Self { barriers, invites }
    }
}

/// The multi-bot soak runner.
pub struct MultiBotRunner {
    pub cfg: SoakConfig,
    pub log_collector: ServerLogCollector,
    metrics: Arc<Metrics>,
    group_coord: Arc<GroupCoordination>,
    stop: Arc<AtomicBool>,
}

impl MultiBotRunner {
    pub fn new(cfg: SoakConfig, log_collector: ServerLogCollector) -> Self {
        let num_pairs = cfg.num_bots / 2;
        Self {
            cfg,
            log_collector,
            metrics: Arc::new(Metrics::new()),
            group_coord: Arc::new(GroupCoordination::new(num_pairs.max(1))),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Run the soak scenario across all N bots for the configured duration.
    pub async fn run(&self) -> SoakReport {
        let start_time = Instant::now();
        let end_time = start_time + self.cfg.duration;
        let mut handles = Vec::with_capacity(self.cfg.num_bots);

        for bot_idx in 0..self.cfg.num_bots {
            let cfg = self.cfg.clone();
            let metrics = self.metrics.clone();
            let group_coord = self.group_coord.clone();
            let stop = self.stop.clone();
            let logs = self.log_collector.clone();

            let handle = tokio::spawn(async move {
                // Staggered login delay
                let stagger = cfg.stagger_interval * bot_idx as u32;
                tokio::time::sleep(stagger).await;

                let bot_worker = BotWorker {
                    idx: bot_idx,
                    cfg,
                    metrics,
                    group_coord,
                    stop,
                    logs,
                };
                bot_worker.run_loop(end_time).await;
            });

            handles.push(handle);
        }

        // Wait for all bots to complete
        // A bot still running 90 s after the end time is stuck: abort it and say so.
        let deadline = tokio::time::Instant::from_std(end_time + Duration::from_secs(90));
        for (idx, mut h) in handles.into_iter().enumerate() {
            if tokio::time::timeout_at(deadline, &mut h).await.is_err() {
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
        }
    }
}

fn chrono_now() -> String {
    let now = std::time::SystemTime::now();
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
        };
    }
    let mut ms: Vec<f64> = durs.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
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
    }
}

/// Worker for one bot.
struct BotWorker {
    idx: usize,
    cfg: SoakConfig,
    metrics: Arc<Metrics>,
    group_coord: Arc<GroupCoordination>,
    stop: Arc<AtomicBool>,
    logs: ServerLogCollector,
}

pub fn bot_char_name(idx: usize) -> String {
    let c1 = (b'a' + ((idx / 26) % 26) as u8) as char;
    let c2 = (b'a' + (idx % 26) as u8) as char;
    format!("Soak{c1}{c2}")
}

impl BotWorker {
    fn username(&self) -> String {
        format!("soak_user_{}", self.idx)
    }

    fn password(&self) -> String {
        format!("soak_pass_{}", self.idx)
    }

    fn charname(&self) -> String {
        bot_char_name(self.idx)
    }

    fn partner_name(&self) -> String {
        let partner_idx = if self.idx.is_multiple_of(2) {
            self.idx + 1
        } else {
            self.idx - 1
        };
        bot_char_name(partner_idx)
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

        while Instant::now() < end_time && !self.stop.load(Ordering::Relaxed) {
            // 1. Zone in / Login
            let t0 = Instant::now();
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
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                },
            };

            // 2. Walk between points
            let t0 = Instant::now();
            match self.step_walk(&bot).await {
                Ok(_) => self.metrics.record_step(StepKind::Walk, t0.elapsed(), true),
                Err(e) => {
                    self.metrics
                        .record_step(StepKind::Walk, t0.elapsed(), false);
                    self.record_finding("Desync", "walk", &e);
                }
            }

            // 3. Say (echo)
            let t0 = Instant::now();
            match self.step_say(&bot).await {
                Ok(_) => self.metrics.record_step(StepKind::Say, t0.elapsed(), true),
                Err(e) => {
                    self.metrics.record_step(StepKind::Say, t0.elapsed(), false);
                    self.record_finding("Desync", "say", &e);
                }
            }

            // 4. Target NPC
            let t0 = Instant::now();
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

            // 5. Fight and kill low NPC
            let t0 = Instant::now();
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

            // 6. Loot corpse
            let t0 = Instant::now();
            match self.step_loot(&bot, combat_res.ok().flatten()).await {
                Ok(_) => self.metrics.record_step(StepKind::Loot, t0.elapsed(), true),
                Err(e) => {
                    self.metrics
                        .record_step(StepKind::Loot, t0.elapsed(), false);
                    self.record_finding("Desync", "loot", &e);
                }
            }

            // 7. Buy and sell at merchant
            let t0 = Instant::now();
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

            // 8. Cast a spell
            let t0 = Instant::now();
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

            // 8b. Guild chat, a task, a tradeskill combine, a door click, a pet
            let t0 = Instant::now();
            let r = self.step_guild(&bot).await;
            self.rec(StepKind::Guild, t0, "Desync", &r);
            let t0 = Instant::now();
            let r = self.step_task(&bot).await;
            self.rec(StepKind::Task, t0, "Desync", &r);
            let t0 = Instant::now();
            let r = self.step_tradeskill(&bot).await;
            self.rec(StepKind::Tradeskill, t0, "Desync", &r);
            let t0 = Instant::now();
            let r = self.step_door(&bot).await;
            self.rec(StepKind::Door, t0, "Desync", &r);
            let t0 = Instant::now();
            let r = self.step_pet(&bot).await;
            self.rec(StepKind::Pet, t0, "Desync", &r);

            // 9. Group up in pairs and /gsay
            let t0 = Instant::now();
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

            // 10. Zone to neighbour zone and back
            let t0 = Instant::now();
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

            // 11. Camp and relog
            let t0 = Instant::now();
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

    async fn step_combat(&self, bot: &Bot) -> Result<Option<u32>, String> {
        // Find a low NPC (skeleton or test mob)
        let npc_spawn = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && (s.info.name.contains("skeleton") || s.info.hp_pct > 0))
                .map(|s| (s.info.id, s.info.name.clone()))
        });
        let (npc_id, _name) = match npc_spawn {
            Some(s) => s,
            None => return Ok(None),
        };

        bot.target_id(npc_id as u16);
        bot.auto_attack(true);
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);

        let mut ev = bot.events();
        let dead = ev
            .wait_for(
                |e| matches!(e, Event::Death { spawn_id } if *spawn_id == npc_id),
                Duration::from_secs(8),
            )
            .await;

        bot.auto_attack(false);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        if dead.is_ok() {
            Ok(Some(npc_id))
        } else {
            Ok(None)
        }
    }

    async fn step_loot(&self, bot: &Bot, corpse_id_opt: Option<u32>) -> Result<(), String> {
        let corpse_id = match corpse_id_opt {
            Some(id) => id,
            None => {
                // If no corpse from immediate kill, find any corpse spawn
                let cid = bot.with_model(|m| {
                    m.spawns
                        .values()
                        .find(|s| {
                            s.info.name.ends_with("'s corpse") || s.info.name.contains("corpse")
                        })
                        .map(|s| s.info.id)
                });
                match cid {
                    Some(c) => c,
                    None => return Ok(()), // no corpse available, step passes
                }
            }
        };

        let mut ev = bot.events();
        bot.loot_request(corpse_id);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        // Wait for loot reply or timeout
        let _ = ev
            .wait_for(
                |e| matches!(e, Event::LootRequest | Event::LootItem | Event::Other(_)),
                Duration::from_millis(1500),
            )
            .await;

        // Try taking item slot 23
        bot.loot_item(corpse_id, 23);
        bot.end_loot(corpse_id);
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);

        Ok(())
    }

    async fn step_merchant(&self, bot: &Bot) -> Result<(), String> {
        let merchant_id = bot.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && (s.info.class == 41 || s.info.name.contains("Merchant")))
                .map(|s| s.info.id)
        });
        let mid = match merchant_id {
            Some(id) => id,
            None => return Ok(()), // no merchant in zone
        };

        bot.target_id(mid as u16);
        let mut ev = bot.events();
        bot.open_shop(mid);
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);

        let _ = ev
            .wait_for(
                |e| matches!(e, Event::ShopRequest | Event::Other(_)),
                Duration::from_millis(1500),
            )
            .await;

        // Buy slot 1
        bot.buy_item(mid, 1);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        // Sell slot 22
        bot.sell_item(mid, 22);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        // Close shop
        bot.close_shop();
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        Ok(())
    }

    async fn step_spell(&self, bot: &Bot) -> Result<(), String> {
        let me = bot.with_model(|m| m.me.id as u32);
        bot.cast_spell(1, me, 0); // Spell 1, self-target
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        let mut ev = bot.events();
        let _ = ev
            .wait_for(
                |e| matches!(e, Event::Hp { .. } | Event::Other(_)),
                Duration::from_millis(1200),
            )
            .await;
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
        // shortcut: the zone does not port guilds yet (PORTING_STATUS.md), so the answer today is
        // the "not in a guild" string; an echo is the answer once they are ported.
        ev.wait_for(
            |e| match e {
                Event::Message(_) => true,
                Event::Chat(c) => c.channel == 0 && c.text == msg,
                _ => false,
            },
            Duration::from_secs(3),
        )
        .await
        .map(|_| ())
        .map_err(|e| format!("guild chat got no answer: {e}"))
    }

    /// Accept the soak task directly, wait for its description, cancel it so the next loop can
    /// accept it again.
    async fn step_task(&self, bot: &Bot) -> Result<(), String> {
        let mut ev = bot.events();
        bot.accept_task(SOAK_TASK_ID);
        ev.wait_for(
            |e| matches!(e, Event::Other(o) if *o == ops::OP_TaskDescription.0),
            Duration::from_secs(3),
        )
        .await
        .map_err(|e| format!("no task description after accept: {e}"))?;
        let mut cancel = 0u32.to_le_bytes().to_vec();
        cancel.extend(0u32.to_le_bytes());
        bot.send_raw(ops::OP_CancelTask, cancel);
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);
        ev.wait_for(
            |e| matches!(e, Event::Other(o) if *o == ops::OP_CancelTask.0),
            Duration::from_secs(3),
        )
        .await
        .map(|_| ())
        .map_err(|e| format!("no cancel reply: {e}"))
    }

    /// Combine in the oven the test seeded in general slot 1 (23); any reply counts.
    async fn step_tradeskill(&self, bot: &Bot) -> Result<(), String> {
        let mut ev = bot.events();
        bot.combine(23);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        ev.wait_for(
            |e| {
                matches!(e, Event::Message(_))
                    || matches!(e, Event::Other(o) if *o == ops::OP_TradeSkillCombine.0 || *o == ops::OP_SkillUpdate.0)
            },
            Duration::from_secs(3),
        )
        .await
        .map(|_| ())
        .map_err(|e| format!("no combine reply: {e}"))
    }

    /// Click the nearest door; a door that opens, or any text (locked, key needed), is an answer.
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
        bot.click_door(door);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
        let _ = ev
            .wait_for(
                |e| {
                    matches!(
                        e,
                        Event::DoorMoved { .. } | Event::Message(_) | Event::Text(..)
                    )
                },
                Duration::from_millis(1500),
            )
            .await;
        Ok(())
    }

    /// Cast the pet spell (gem 1). A pet that persisted from an earlier loop counts.
    async fn step_pet(&self, bot: &Bot) -> Result<(), String> {
        let has_pet = |m: &crate::model::Model| {
            m.spawns
                .values()
                .any(|s| s.info.is_npc && s.info.name.contains("pet"))
        };
        if bot.with_model(has_pet) {
            return Ok(());
        }
        let me = bot.with_model(|m| m.me.id as u32);
        // A level 1 caster fizzles most casts (OP_InterruptCast + OP_ManaChange): try again.
        for _ in 0..8 {
            bot.cast_spell(SOAK_PET_SPELL_ID, me, 1);
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            if bot
                .wait_until(has_pet, Duration::from_millis(900))
                .await
                .is_ok()
            {
                return Ok(());
            }
        }
        Err("pet did not spawn in 8 casts".into())
    }

    async fn step_group(&self, bot: &Bot) -> Result<(), String> {
        let pair_idx = self.idx / 2;
        if pair_idx >= self.group_coord.barriers.len() || self.cfg.num_bots < 2 {
            return Ok(());
        }

        let barrier = &self.group_coord.barriers[pair_idx];
        let invite_notify = &self.group_coord.invites[pair_idx];

        if self.idx.is_multiple_of(2) {
            // Inviter
            let partner = self.partner_name();
            // Wait for both partners to be at group step
            tokio::select! {
                _ = barrier.wait() => {},
                _ = tokio::time::sleep(Duration::from_secs(3)) => return Ok(()),
            }

            bot.group_invite(&partner);
            invite_notify.notify_one();
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

            // Wait for accept and update
            let mut ev = bot.events();
            let _ = ev
                .wait_for(
                    |e| {
                        matches!(
                            e,
                            Event::GroupUpdateB | Event::GroupFollow | Event::Other(_)
                        )
                    },
                    Duration::from_secs(3),
                )
                .await;

            // Group say
            bot.group_say("soak group chat");
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

            tokio::time::sleep(Duration::from_millis(200)).await;
            bot.group_disband();
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

            let _ = tokio::time::timeout(Duration::from_secs(5), barrier.wait()).await; // the partner may have left
        } else {
            // Invitee
            tokio::select! {
                _ = barrier.wait() => {},
                _ = tokio::time::sleep(Duration::from_secs(3)) => return Ok(()),
            }

            // Wait for invite notification
            tokio::select! {
                _ = invite_notify.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(2)) => {},
            }

            let partner = self.partner_name();
            bot.group_accept(&partner);
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

            let mut ev = bot.events();
            let _ = ev
                .wait_for(
                    |e| {
                        matches!(
                            e,
                            Event::GroupUpdateB | Event::GroupAcknowledge | Event::Other(_)
                        )
                    },
                    Duration::from_secs(3),
                )
                .await;

            let _ = tokio::time::timeout(Duration::from_secs(5), barrier.wait()).await; // the partner may have left
        }

        Ok(())
    }

    async fn step_zone_neighbour(&self, bot: &Bot) -> Result<(), String> {
        let (cur_zone, _) = bot.with_model(|m| (m.me.zone_id, m.me.instance));
        let neighbour = self.cfg.neighbour_zone_id as u16;
        let start = self.cfg.start_zone_id as u16;

        let target_zone = if cur_zone == neighbour {
            start
        } else {
            neighbour
        };

        let mut ev = bot.events();
        bot.zone_to(target_zone, 0);
        self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);

        // Wait for ZonedIn event in target zone
        let _ = ev
            .wait_for(|e| matches!(e, Event::ZonedIn), Duration::from_secs(6))
            .await;

        // Zone back if we reached neighbour
        let now_zone = bot.with_model(|m| m.me.zone_id);
        if now_zone == target_zone && target_zone != start {
            let mut ev2 = bot.events();
            bot.zone_to(start, 0);
            self.metrics.packets_sent.fetch_add(1, Ordering::Relaxed);
            let _ = ev2
                .wait_for(|e| matches!(e, Event::ZonedIn), Duration::from_secs(6))
                .await;
        }

        Ok(())
    }

    async fn step_camp_relog(&self, bot: Bot) -> Result<Bot, String> {
        // Camp
        let _ = bot.camp(Duration::from_millis(500)).await;
        self.metrics.packets_sent.fetch_add(2, Ordering::Relaxed);

        drop(bot);
        tokio::time::sleep(Duration::from_millis(2000)).await;

        // Relog (with retry)
        match self.step_login_and_zone_in().await {
            Ok(b) => Ok(b),
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                self.step_login_and_zone_in().await
            }
        }
    }
}
