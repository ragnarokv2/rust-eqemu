//! The zone threads of the host: started, counted, restarted.
//!
//! `eqlaunch` keeps a fixed number of zone processes; here a zone is a thread and the number follows the
//! load. The host keeps `spare_zones` zones asleep so that world always finds one to boot. When world
//! boots a zone in one of them another is started, and a zone that shuts down ends its thread (a hosted
//! zone never goes back to sleep, see `rust_zone::serve`), so the threads are the booted zones plus the
//! spares. Zones named in `static_zones` are always up and are started again when they end.
//!
//! A zone thread that panics takes nothing else with it: its world connection closes, its clients drop
//! as with a crashed zone process, and the next pass starts a replacement. Starts that fail at once are
//! slowed down (`Holdoff`), so a zone that cannot start does not spin.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rust_zone::host::{ContentCache, Handoffs, Hosted, State, Status, WorldLink};
use tokio::sync::{Notify, watch};

/// The stack of a zone thread: the zone loop's futures are large (`rust-zone`'s `main` uses the same).
pub const ZONE_STACK: usize = 32 << 20;

/// How often the zones are looked at when nothing wakes the supervisor earlier.
const PASS: Duration = Duration::from_millis(250);

/// A zone loop that has not finished a pass for this long is reported (once, until it moves again).
const STUCK: Duration = Duration::from_secs(10);

/// Static zones that are starting or loading their zone at once. A zone thread has a database pool of its own and opens about
/// a dozen connections while it loads: 32 static zones started together passed MariaDB's default
/// `max_connections` (151) and failed queries with error 1040. The rest start as these finish.
const MAX_STARTING: usize = 6;

/// A static zone that is not booted this long after its thread started no longer holds back the next ones
/// (a zone that cannot boot must not keep the others down).
const LOADING: Duration = Duration::from_secs(20);

/// A zone that ends this soon after its start did not start properly.
const QUICK: Duration = Duration::from_secs(10);

/// The `server.host` section of eqemu_config.json.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostConfig {
    /// sleeping zones kept ready for world to boot a zone in
    pub spare_zones: u32,
    /// the most zone threads at a time, statics and spares included
    pub max_zones: u32,
    /// zones that are always up: `shortname` or `shortname:port`
    pub static_zones: Vec<String>,
    /// run the loginserver in this process; `None` (not set): when the server folder has a login.json
    pub login: Option<bool>,
    /// run the chat server (ucs) in this process
    pub ucs: bool,
    /// run QueryServ in this process
    pub queryserv: bool,
}

impl Default for HostConfig {
    fn default() -> Self {
        HostConfig {
            spare_zones: 2,
            max_zones: 1000,
            static_zones: Vec::new(),
            login: None,
            ucs: true,
            queryserv: true,
        }
    }
}

/// A config value that may be written as a number or as a string (eqemu_config.json has both).
fn uint(v: &serde_json::Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// A switch that may be written as true/false, 1/0 or the same as strings.
fn switch(v: &serde_json::Value) -> Option<bool> {
    match v {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

impl HostConfig {
    /// `dir` is the server folder (eqemu_config.json inside it) or the file itself.
    pub fn load(dir: &std::path::Path) -> Result<HostConfig, String> {
        let file = if dir.is_dir() {
            dir.join("eqemu_config.json")
        } else {
            dir.to_path_buf()
        };
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let j: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(Self::from_json(&j))
    }

    /// `server.host.spare_zones` (default 2), `server.host.max_zones` (default: one per port of
    /// `server.zones.ports`, the ports world hands out), `server.host.static_zones`, and the switches
    /// `server.host.login` (default: on when there is a login.json), `ucs` and `queryserv` (default on).
    pub fn from_json(j: &serde_json::Value) -> HostConfig {
        let s = &j["server"];
        let h = &s["host"];
        let ports = &s["zones"]["ports"];
        let (low, high) = (
            uint(&ports["low"]).unwrap_or(7000),
            uint(&ports["high"]).unwrap_or(7999),
        );
        let range = high.saturating_sub(low).saturating_add(1).max(1);
        let static_zones: Vec<String> = h["static_zones"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let spare_zones = uint(&h["spare_zones"]).unwrap_or(2).min(range) as u32;
        // a zone without a port never opens its network: never more zones than world has ports
        let max_zones = uint(&h["max_zones"]).unwrap_or(range).clamp(1, range) as u32;
        HostConfig {
            spare_zones,
            max_zones,
            static_zones,
            login: switch(&h["login"]),
            ucs: switch(&h["ucs"]).unwrap_or(true),
            queryserv: switch(&h["queryserv"]).unwrap_or(true),
        }
    }
}

/// What a zone thread is started with.
pub struct ZoneStart {
    /// `rust-zone`'s arguments: `dynamic_<n>` for a zone that sleeps until world boots one in it, or a
    /// static zone's `shortname[:port]`
    pub args: Vec<String>,
    pub hosted: Hosted,
}

/// Runs one zone on the calling thread until it ends and returns its exit code. The host's is
/// `rust_zone::run_hosted` on a current-thread runtime; tests pass their own.
pub type ZoneMain = Arc<dyn Fn(ZoneStart) -> i32 + Send + Sync>;

struct Slot {
    n: u32,
    name: String,
    is_static: bool,
    status: Arc<Status>,
    thread: Option<JoinHandle<i32>>,
    started: Instant,
    /// the loop passes seen last and when they last moved (the stuck check)
    passes: u64,
    moved: Instant,
    stuck_logged: bool,
}

/// One zone thread as the host sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneInfo {
    pub n: u32,
    pub name: String,
    pub is_static: bool,
    pub state: State,
    pub zone_id: u32,
    pub instance_id: u32,
    pub clients: u32,
    pub port: u16,
}

/// The wait before the next start after starts that failed: 250 ms, doubling, at most 30 s.
#[derive(Default)]
struct Holdoff {
    failures: u32,
    until: Option<Instant>,
}

impl Holdoff {
    fn failed(&mut self, now: Instant) -> Duration {
        self.failures = self.failures.saturating_add(1);
        let wait = Duration::from_millis(250)
            .saturating_mul(1u32 << (self.failures - 1).min(7))
            .min(Duration::from_secs(30));
        self.until = Some(now + wait);
        wait
    }

    fn worked(&mut self) {
        self.failures = 0;
        self.until = None;
    }

    fn holding(&self, now: Instant) -> bool {
        self.until.is_some_and(|t| now < t)
    }
}

/// Wakes the supervisor when a zone thread ends, however it ends.
struct WakeOnDrop(Arc<Notify>);

impl Drop for WakeOnDrop {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".into())
}

pub struct Supervisor {
    cfg: HostConfig,
    zone_main: ZoneMain,
    world_link: Option<WorldLink>,
    /// what the zones read once between them (`rust_zone::host::ContentCache`)
    content: Arc<ContentCache>,
    /// the save queue the zones share (`saves::Saves`); `None`: every zone has its own
    saves: Option<rust_zone::writer::DbWriter>,
    /// the characters on their way from one zone to another
    handoffs: Arc<Handoffs>,
    stop: watch::Sender<bool>,
    wake: Arc<Notify>,
    slots: Vec<Slot>,
    next_n: u32,
    holdoff: Holdoff,
    /// the static zones that have had a thread: another one for them is a restart
    statics_started: std::collections::HashSet<String>,
    /// zone threads that ended in a panic, since the start
    pub panics: u32,
}

impl Supervisor {
    /// `world_link` `None`: the zones connect to world over TCP, as `rust-zone` does.
    pub fn new(cfg: HostConfig, zone_main: ZoneMain, world_link: Option<WorldLink>) -> Supervisor {
        Supervisor {
            cfg,
            zone_main,
            world_link,
            content: ContentCache::new(),
            saves: None,
            handoffs: Handoffs::new(),
            stop: watch::channel(false).0,
            wake: Arc::new(Notify::new()),
            slots: Vec::new(),
            next_n: 1,
            holdoff: Holdoff::default(),
            statics_started: Default::default(),
            panics: 0,
        }
    }

    /// The zones queue their saves on `saves` (the host's, which outlives them) and not on their own.
    pub fn share_saves(&mut self, saves: rust_zone::writer::DbWriter) {
        self.saves = Some(saves);
    }

    pub fn zones(&self) -> Vec<ZoneInfo> {
        self.slots
            .iter()
            .map(|s| {
                let (zone_id, instance_id) = s.status.zone();
                ZoneInfo {
                    n: s.n,
                    name: s.name.clone(),
                    is_static: s.is_static,
                    state: s.status.state(),
                    zone_id,
                    instance_id,
                    clients: s.status.clients(),
                    port: s.status.port(),
                }
            })
            .collect()
    }

    fn stopping(&self) -> bool {
        *self.stop.borrow()
    }

    fn start(&mut self, name: String, is_static: bool) {
        let n = self.next_n;
        self.next_n += 1;
        let wake = self.wake.clone();
        let status = Status::new(move || wake.notify_one());
        let start = ZoneStart {
            args: vec![name.clone()],
            hosted: Hosted {
                shutdown: self.stop.subscribe(),
                world_link: self.world_link.clone(),
                status: status.clone(),
                content: Some(self.content.clone()),
                saves: self.saves.clone(),
                handoffs: Some(self.handoffs.clone()),
            },
        };
        let (main, ended) = (self.zone_main.clone(), WakeOnDrop(self.wake.clone()));
        let thread = std::thread::Builder::new()
            .name(format!("zone-{n}"))
            .stack_size(ZONE_STACK)
            .spawn(move || {
                let _ended = ended;
                main(start)
            });
        let now = eq_clock::real::now();
        match thread {
            Ok(t) => {
                eq_log::info!("[host] Started zone thread [{n}] as [{name}]");
                if is_static && !self.statics_started.insert(name.clone()) {
                    eq_metrics::HOST_ZONE_RESTARTS.inc();
                }
                self.slots.push(Slot {
                    n,
                    name,
                    is_static,
                    status,
                    thread: Some(t),
                    started: now,
                    passes: 0,
                    moved: now,
                    stuck_logged: false,
                });
            }
            Err(e) => {
                let wait = self.holdoff.failed(now);
                eq_log::error!(
                    "[host] Unable to start a zone thread for [{name}] ({e}); next try in {wait:?}"
                );
            }
        }
    }

    /// Takes the zone threads that ended off the list.
    fn reap(&mut self) {
        let now = eq_clock::real::now();
        let mut i = 0;
        while i < self.slots.len() {
            if !self.slots[i]
                .thread
                .as_ref()
                .is_some_and(|t| t.is_finished())
            {
                i += 1;
                continue;
            }
            let mut slot = self.slots.remove(i);
            let lived = now.saturating_duration_since(slot.started);
            let (zone_id, instance_id) = slot.status.zone();
            let result = slot.thread.take().map(|t| t.join());
            let clean = match result {
                Some(Ok(0)) => {
                    eq_log::info!("[host] Zone thread [{}] ([{}]) ended", slot.n, slot.name);
                    // a zone that never reached its loop did not start, whatever it returned
                    slot.status.state() == State::Stopped
                }
                Some(Ok(code)) => {
                    eq_log::error!(
                        "[host] Zone thread [{}] ([{}]) ended with code [{code}]",
                        slot.n,
                        slot.name
                    );
                    false
                }
                Some(Err(p)) => {
                    self.panics += 1;
                    eq_metrics::HOST_ZONE_PANICS.inc();
                    eq_log::log!(
                        General,
                        Crash,
                        "[host] Zone thread [{}] ([{}], zone id [{zone_id}] instance [{instance_id}], [{}] clients) panicked after {lived:?}: {}",
                        slot.n,
                        slot.name,
                        slot.status.clients(),
                        panic_text(p.as_ref())
                    );
                    if let Some(saves) = &self.saves {
                        eq_log::info!(
                            "[host] The saves that zone had queued are written by the shared queue ([{}] job(s) queued in all)",
                            saves.queued()
                        );
                    }
                    false
                }
                None => true,
            };
            if clean || lived >= QUICK {
                self.holdoff.worked();
            } else if !self.stopping() {
                let wait = self.holdoff.failed(now);
                eq_log::warn!(
                    "[host] Zone thread [{}] did not last {QUICK:?}; next zone start in {wait:?}",
                    slot.n
                );
            }
        }
    }

    /// Starts what is missing: the static zones, then sleeping zones up to `spare_zones`.
    fn top_up(&mut self) {
        if self.stopping() || self.holdoff.holding(eq_clock::real::now()) {
            return;
        }
        let max = self.cfg.max_zones as usize;
        let mut starting = self
            .slots
            .iter()
            .filter(|s| {
                s.is_static && s.status.state() != State::Booted && s.started.elapsed() < LOADING
            })
            .count();
        for name in self.cfg.static_zones.clone() {
            if self.slots.len() >= max || starting >= MAX_STARTING {
                break;
            }
            if !self.slots.iter().any(|s| s.is_static && s.name == name) {
                self.start(name, true);
                starting += 1;
            }
        }
        let mut ready = self
            .slots
            .iter()
            .filter(|s| {
                !s.is_static && matches!(s.status.state(), State::Starting | State::Sleeping)
            })
            .count();
        while ready < self.cfg.spare_zones as usize && self.slots.len() < max {
            let before = self.slots.len();
            self.start(format!("dynamic_{:02}", self.next_n), false);
            if self.slots.len() == before {
                // the start failed and set the holdoff
                break;
            }
            ready += 1;
        }
    }

    /// Reports a zone loop that stopped making passes (a handler or a script that does not return).
    /// A thread cannot be ended from outside: the report is what the operator gets.
    fn watch(&mut self) {
        let now = eq_clock::real::now();
        for s in &mut self.slots {
            let passes = s.status.passes();
            let in_loop = matches!(s.status.state(), State::Sleeping | State::Booted);
            if passes != s.passes || !in_loop {
                if s.stuck_logged {
                    eq_log::info!(
                        "[host] Zone thread [{}] ([{}]) is running again",
                        s.n,
                        s.name
                    );
                }
                (s.passes, s.moved, s.stuck_logged) = (passes, now, false);
            } else if !s.stuck_logged && now.saturating_duration_since(s.moved) >= STUCK {
                s.stuck_logged = true;
                let (zone_id, instance_id) = s.status.zone();
                eq_log::warn!(
                    "[host] Zone thread [{}] ([{}], zone id [{zone_id}] instance [{instance_id}]) has not finished a loop pass for {STUCK:?}",
                    s.n,
                    s.name
                );
            }
        }
    }

    /// One look at the zones: ended threads off the list, missing zones started, stuck loops reported.
    pub fn pass(&mut self) {
        self.reap();
        self.top_up();
        self.watch();
    }

    /// Passes until `until` resolves; woken at once when a zone changes state or ends.
    pub async fn run(&mut self, until: impl Future<Output = ()>) {
        tokio::pin!(until);
        let wake = self.wake.clone();
        loop {
            self.pass();
            tokio::select! {
                _ = &mut until => return,
                _ = wake.notified() => {}
                _ = eq_clock::real::sleep(PASS) => {}
            }
        }
    }

    /// Tells every zone to shut down (clients saved and kicked, the write-behind queue flushed) and waits
    /// up to `wait` for the threads. True when all of them ended.
    pub async fn stop_all(&mut self, wait: Duration) -> bool {
        let _ = self.stop.send(true);
        let end = eq_clock::real::now() + wait;
        loop {
            self.reap();
            if self.slots.is_empty() {
                return true;
            }
            if eq_clock::real::now() >= end {
                for s in &self.slots {
                    eq_log::error!(
                        "[host] Zone thread [{}] ([{}]) did not end in {wait:?}",
                        s.n,
                        s.name
                    );
                }
                return false;
            }
            let wake = self.wake.clone();
            tokio::select! {
                _ = wake.notified() => {}
                _ = eq_clock::real::sleep(Duration::from_millis(50)) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_section_with_its_defaults() {
        let j = serde_json::json!({"server": {"zones": {"ports": {"low": "7000", "high": 7009}}}});
        assert_eq!(
            HostConfig::from_json(&j),
            HostConfig {
                spare_zones: 2,
                max_zones: 10,
                static_zones: vec![],
                login: None,
                ucs: true,
                queryserv: true,
            }
        );
        let j = serde_json::json!({"server": {
            "zones": {"ports": {"low": 7000, "high": 7004}},
            "host": {"spare_zones": "9", "max_zones": 50, "static_zones": ["qeynos2", " poknowledge:7001 ", ""],
                "login": "false", "ucs": 0, "queryserv": true}}});
        assert_eq!(
            HostConfig::from_json(&j),
            HostConfig {
                // never more than world has ports for
                spare_zones: 5,
                max_zones: 5,
                static_zones: vec!["qeynos2".into(), "poknowledge:7001".into()],
                login: Some(false),
                ucs: false,
                queryserv: true,
            }
        );
        // no port section: world's defaults (7000-7999)
        assert_eq!(
            HostConfig::from_json(&serde_json::json!({})).max_zones,
            1000
        );
    }

    #[test]
    fn failed_starts_wait_longer_each_time_up_to_a_cap() {
        let mut h = Holdoff::default();
        let t = eq_clock::real::now();
        assert!(!h.holding(t));
        assert_eq!(h.failed(t), Duration::from_millis(250));
        assert!(h.holding(t) && !h.holding(t + Duration::from_millis(250)));
        assert_eq!(h.failed(t), Duration::from_millis(500));
        for _ in 0..20 {
            h.failed(t);
        }
        assert_eq!(h.failed(t), Duration::from_secs(30));
        h.worked();
        assert!(!h.holding(t));
        assert_eq!(h.failed(t), Duration::from_millis(250));
    }

    /// The process-wide counts the zones' metrics show. Before, nothing outside the host's log had them.
    #[test]
    fn a_panic_and_a_restart_are_counted_for_metrics() {
        let (p0, r0) = (
            eq_metrics::HOST_ZONE_PANICS.get(),
            eq_metrics::HOST_ZONE_RESTARTS.get(),
        );
        let main: ZoneMain = Arc::new(|_| panic!("the zone crashed"));
        let cfg = HostConfig {
            static_zones: vec!["z".into()],
            spare_zones: 0,
            ..Default::default()
        };
        let mut sup = Supervisor::new(cfg, main, None);
        for _ in 0..2 {
            sup.start("z".into(), true);
            while !sup.slots.is_empty() {
                eq_clock::real::thread_sleep(Duration::from_millis(5));
                sup.reap();
            }
        }
        assert!(eq_metrics::HOST_ZONE_PANICS.get() > p0);
        // the first thread is a start, the second a restart
        assert_eq!(eq_metrics::HOST_ZONE_RESTARTS.get(), r0 + 1);
    }

    /// 32 static zones are not all loading at once: the next ones start as the first ones are up.
    #[test]
    fn static_zones_start_a_few_at_a_time() {
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};
        let seen = Arc::new(Mutex::new(Vec::<Arc<Status>>::new()));
        let done = Arc::new(AtomicBool::new(false));
        let (s2, d2) = (seen.clone(), done.clone());
        let main: ZoneMain = Arc::new(move |z: ZoneStart| {
            s2.lock().unwrap().push(z.hosted.status.clone());
            while !d2.load(Ordering::Relaxed) {
                eq_clock::real::thread_sleep(Duration::from_millis(5));
            }
            0
        });
        let cfg = HostConfig {
            static_zones: (0..MAX_STARTING * 2).map(|i| format!("z{i}")).collect(),
            spare_zones: 0,
            max_zones: 100,
            ..Default::default()
        };
        let mut sup = Supervisor::new(cfg, main, None);
        sup.pass();
        sup.pass();
        assert_eq!(sup.zones().len(), MAX_STARTING);
        while seen.lock().unwrap().len() < MAX_STARTING {
            eq_clock::real::thread_sleep(Duration::from_millis(5));
        }
        for st in seen.lock().unwrap().iter() {
            st.set_state(State::Booted);
        }
        sup.pass();
        assert_eq!(sup.zones().len(), MAX_STARTING * 2);
        done.store(true, Ordering::Relaxed);
    }
}
