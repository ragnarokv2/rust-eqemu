//! The zone's optional metrics (nothing in the C++ corresponds to this; see `eq-metrics`). Off
//! unless `server.metrics.port` is set in the config: `Server::metrics` stays `None`, nothing
//! listens and no timing is taken.

use eq_metrics::{Counter, Gauge, Histogram, Registry};
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `Server::process` phases that get a `zone_phase_seconds` series: the `loop_stats` phase name
/// and the label. Names not listed here (the per-client ones inside `process_clients`) are not
/// recorded: they run once per client per tick.
const PHASES: [(&str, &str); 9] = [
    ("phase: net open and identify", "net_identify"),
    ("phase: frame time and spawn queue", "spawn_queue"),
    ("phase: client spells", "spells"),
    ("phase: process_clients", "process_clients"),
    ("phase: npc_process_all", "process_npcs"),
    (
        "phase: spell ticks, doors, corpses",
        "spell_ticks_doors_corpses",
    ),
    ("phase: quests", "quests"),
    ("phase: zone_process", "zone_process"),
    (
        "phase: pump_all (decode and handle client packets) and flush",
        "pump_flush",
    ),
];

/// How long `#perf` remembers ticks.
const WINDOW: Duration = Duration::from_secs(60);

/// A gauge and the function that reads its value from the zone.
type StateGauge = (Arc<Gauge>, fn(&crate::Server) -> i64);

/// Handler time and error count of one Lua script.
type ScriptSeries = (Arc<Histogram>, Arc<Counter>);

/// The series of one client opcode, created on its first use.
struct OpSeries {
    inbound: Arc<Counter>,
    outbound: Arc<Counter>,
    unhandled: Arc<Counter>,
    handler: Arc<Histogram>,
}

pub struct ZoneMetrics {
    pub registry: Arc<Registry>,
    /// one `Server::process` tick: wall and CPU time of the zone thread
    pub tick_wall: Arc<Histogram>,
    pub tick_cpu: Arc<Histogram>,
    /// how late the tick started against its 32 ms schedule
    pub tick_lag: Arc<Histogram>,
    /// one queued database job, including its retries
    pub db_write: Arc<Histogram>,
    gauges: [StateGauge; 9],
    phases: HashMap<&'static str, Arc<Histogram>>,
    ops: Mutex<HashMap<&'static str, Arc<OpSeries>>>,
    /// per Lua script (package name): handler time and errors
    scripts: Mutex<HashMap<String, ScriptSeries>>,
    /// per Lua event function name
    lua_events: Mutex<HashMap<String, Arc<Histogram>>>,
    /// wall time (us) of the ticks of the last minute, for `#perf`
    window: Mutex<VecDeque<(Instant, u32)>>,
}

impl ZoneMetrics {
    pub fn new() -> Arc<ZoneMetrics> {
        let registry = Registry::new();
        let tick = |kind| {
            registry.histogram(
                "zone_tick_seconds",
                "Time of one 32 ms zone tick (kind=wall|cpu).",
                &[("kind", kind)],
            )
        };
        let phases = PHASES
            .iter()
            .map(|(name, label)| {
                let h = registry.histogram(
                    "zone_phase_seconds",
                    "Wall time of one phase of the zone tick.",
                    &[("phase", label)],
                );
                (*name, h)
            })
            .collect();
        let g = |name, help| registry.gauge(name, help, &[]);
        let gauges: [StateGauge; 9] = [
            (g("zone_clients", "Clients in the zone."), |s| {
                s.entity.clients.len() as i64
            }),
            (g("zone_npcs", "NPCs in the zone."), |s| {
                s.entity.npcs.len() as i64
            }),
            (g("zone_corpses", "NPC corpses in the zone."), |s| {
                s.entity.corpses.len() as i64
            }),
            (
                g(
                    "zone_entity_ids_used",
                    "Entity ids in use (clients, NPCs, corpses, doors, objects).",
                ),
                |s| {
                    let e = &s.entity;
                    (e.clients.len()
                        + e.npcs.len()
                        + e.corpses.len()
                        + e.doors.len()
                        + e.objects.len()) as i64
                },
            ),
            (g("zone_groups", "Groups with a member in the zone."), |s| {
                s.groups.groups.len() as i64
            }),
            (g("zone_raids", "Raids with a member in the zone."), |s| {
                s.raids.raids.len() as i64
            }),
            (
                g("zone_world_link_up", "1 when the link to world is up."),
                |s| s.world.connected() as i64,
            ),
            (
                g(
                    "zone_queryserv_link_up",
                    "1 when the link to queryserv is up.",
                ),
                |s| s.qs.connected() as i64,
            ),
            (
                g(
                    "zone_db_queue",
                    "Write-behind database jobs not finished yet.",
                ),
                |s| s.writer.queued() as i64,
            ),
        ];
        Arc::new(ZoneMetrics {
            db_write: registry.histogram(
                "zone_db_write_seconds",
                "Time of one write-behind database job, retries included.",
                &[],
            ),
            gauges,
            tick_wall: tick("wall"),
            tick_cpu: tick("cpu"),
            tick_lag: registry.histogram(
                "zone_tick_lag_seconds",
                "How late a tick started against its schedule.",
                &[],
            ),
            phases,
            ops: Mutex::default(),
            scripts: Mutex::default(),
            lua_events: Mutex::default(),
            window: Mutex::default(),
            registry,
        })
    }

    /// A tick finished: into the histograms and the last-minute window.
    pub fn tick_done(&self, wall: Duration, cpu: Duration) {
        self.tick_wall.observe(wall);
        self.tick_cpu.observe(cpu);
        let now = Instant::now();
        let mut w = self.window.lock().unwrap();
        w.push_back((now, wall.as_micros() as u32));
        while w
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > WINDOW)
        {
            w.pop_front();
        }
    }

    /// (ticks, p50, p95, max) in microseconds over the last minute.
    pub fn tick_window(&self) -> (usize, u32, u32, u32) {
        let mut v: Vec<u32> = self.window.lock().unwrap().iter().map(|e| e.1).collect();
        v.sort_unstable();
        let at = |p: f64| v.get(((v.len() as f64 * p) as usize).min(v.len().saturating_sub(1)));
        (
            v.len(),
            at(0.5).copied().unwrap_or(0),
            at(0.95).copied().unwrap_or(0),
            v.last().copied().unwrap_or(0),
        )
    }

    /// The five series with the most total time: (name, total us, count).
    fn top5<'a>(items: impl Iterator<Item = (&'a str, &'a Histogram)>) -> Vec<(String, u64, u64)> {
        let mut v: Vec<_> = items
            .map(|(n, h)| (n.to_string(), h.sum_us(), h.count()))
            .collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.1));
        v.truncate(5);
        v
    }

    /// The lines of `#perf`.
    pub fn perf_lines(&self, s: &crate::Server) -> Vec<String> {
        let ms = |us: u32| us as f64 / 1000.0;
        let (n, p50, p95, max) = self.tick_window();
        let mut out = vec![
            format!(
                "Tick, last minute ({n} ticks): p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms",
                ms(p50),
                ms(p95),
                ms(max)
            ),
            format!(
                "Clients {}, NPCs {}, DB queue {}",
                s.entity.clients.len(),
                s.entity.npcs.len(),
                s.writer.queued()
            ),
        ];
        let fmt = |label: &str, top: Vec<(String, u64, u64)>| {
            let list: Vec<String> = top
                .into_iter()
                .map(|(n, us, c)| format!("{n} {:.1} ms/{c}", us as f64 / 1000.0))
                .collect();
            format!(
                "{label}: {}",
                if list.is_empty() {
                    "none".into()
                } else {
                    list.join(", ")
                }
            )
        };
        let ops = self.ops.lock().unwrap();
        out.push(fmt(
            "Top opcodes by handler time since boot",
            Self::top5(ops.iter().map(|(n, s)| (*n, &*s.handler))),
        ));
        drop(ops);
        let scripts = self.scripts.lock().unwrap();
        out.push(fmt(
            "Top Lua scripts by time since boot",
            Self::top5(scripts.iter().map(|(n, s)| (n.as_str(), &*s.0))),
        ));
        out
    }

    /// Once per tick: copy the zone's state into the gauges.
    pub fn update(&self, s: &crate::Server) {
        for (g, f) in &self.gauges {
            g.set(f(s));
        }
    }

    fn op(&self, name: &'static str) -> Arc<OpSeries> {
        let mut ops = self.ops.lock().unwrap();
        ops.entry(name)
            .or_insert_with(|| {
                let (r, l) = (&self.registry, &[("op", name)]);
                Arc::new(OpSeries {
                    inbound: r.counter(
                        "zone_opcodes_in_total",
                        "Client packets received, by opcode.",
                        l,
                    ),
                    outbound: r.counter(
                        "zone_opcodes_out_total",
                        "Packets queued to clients, by opcode.",
                        l,
                    ),
                    unhandled: r.counter(
                        "zone_opcodes_unhandled_total",
                        "Client packets with no handler, by opcode.",
                        l,
                    ),
                    handler: r.histogram(
                        "zone_opcode_seconds",
                        "Time of the client packet handler, by opcode.",
                        l,
                    ),
                })
            })
            .clone()
    }

    /// One Lua handler ran (called on the quest thread): by script and by event.
    pub fn lua_event(&self, script: &str, event: &str, elapsed: std::time::Duration, failed: bool) {
        let (hist, errors) = {
            let mut m = self.scripts.lock().unwrap();
            if !m.contains_key(script) {
                let l = &[("script", script)];
                let h = self.registry.histogram(
                    "zone_lua_script_seconds",
                    "Time of Lua quest handlers, by script (npc_<type id>, global_npc, player, ...).",
                    l,
                );
                let e = self.registry.counter(
                    "zone_lua_errors_total",
                    "Lua quest handlers that raised an error, by script.",
                    l,
                );
                m.insert(script.to_string(), (h, e));
            }
            m[script].clone()
        };
        hist.observe(elapsed);
        if failed {
            errors.inc();
        }
        let by_event = {
            let mut m = self.lua_events.lock().unwrap();
            m.entry(event.to_string())
                .or_insert_with(|| {
                    self.registry.histogram(
                        "zone_lua_event_seconds",
                        "Time of Lua quest handlers, by event function.",
                        &[("event", event)],
                    )
                })
                .clone()
        };
        by_event.observe(elapsed);
    }

    /// A client packet was handled in `us` microseconds.
    pub fn opcode_in(&self, op: &'static str, us: u64) {
        let s = self.op(op);
        s.inbound.inc();
        s.handler.observe_us(us);
    }

    pub fn opcode_out(&self, op: &'static str) {
        self.op(op).outbound.inc();
    }

    pub fn opcode_unhandled(&self, op: &'static str) {
        self.op(op).unhandled.inc();
    }

    pub fn phase(&self, name: &str, us: u64) {
        if let Some(h) = self.phases.get(name) {
            h.observe_us(us);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_and_ticks_render() {
        let m = ZoneMetrics::new();
        m.phase("phase: quests", 700);
        m.phase("pc: client_process", 700); // not a listed phase: ignored
        m.tick_wall.observe_us(2_000);
        let t = m.registry.render();
        assert!(
            t.contains("zone_phase_seconds_count{phase=\"quests\"} 1\n"),
            "{t}"
        );
        assert!(
            t.contains("zone_tick_seconds_count{kind=\"wall\"} 1\n"),
            "{t}"
        );
        assert!(!t.contains("client_process"), "{t}");
    }

    #[test]
    fn lua_events_are_timed_by_script_and_event() {
        let m = ZoneMetrics::new();
        let d = std::time::Duration::from_micros(300);
        m.lua_event("npc_12", "event_say", d, false);
        m.lua_event("npc_12", "event_say", d, true);
        let t = m.registry.render();
        assert!(
            t.contains(
                "zone_lua_script_seconds_count{script=\"npc_12\"} 2
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_lua_event_seconds_count{event=\"event_say\"} 2
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_lua_errors_total{script=\"npc_12\"} 1
"
            ),
            "{t}"
        );
    }

    /// No `server.metrics.port` (or metrics not enabled): nothing is created and nothing listens.
    #[tokio::test]
    async fn metrics_off_means_nothing_listens() {
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (mut s, _rx) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.cfg.metrics_port = 0;
        s.enable_metrics_if_configured();
        assert!(s.metrics.is_none() && !s.timed());
        // even with a port in the config, a server without metrics starts no listener
        s.cfg.metrics_port = free - 1;
        s.cfg.zone_port = s.cfg.zone_port_low;
        s.start_metrics_server().await;
        assert!(s.metrics_task.is_none());
        assert!(
            tokio::net::TcpStream::connect(("127.0.0.1", free))
                .await
                .is_err()
        );
        // with a port it is on
        s.enable_metrics_if_configured();
        assert!(s.metrics.is_some() && s.timed());
        s.start_metrics_server().await;
        assert!(s.metrics_task.is_some());
        assert!(
            tokio::net::TcpStream::connect(("127.0.0.1", free))
                .await
                .is_ok()
        );
    }

    #[test]
    fn opcodes_are_counted_by_name() {
        let m = ZoneMetrics::new();
        m.opcode_in("OP_Jump", 40);
        m.opcode_in("OP_Jump", 60);
        m.opcode_out("OP_Jump");
        m.opcode_unhandled("OP_Weird");
        let t = m.registry.render();
        assert!(
            t.contains(
                "zone_opcodes_in_total{op=\"OP_Jump\"} 2
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_opcodes_out_total{op=\"OP_Jump\"} 1
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_opcode_seconds_count{op=\"OP_Jump\"} 2
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_opcodes_unhandled_total{op=\"OP_Weird\"} 1
"
            ),
            "{t}"
        );
    }

    /// A tick through `Server::process` fills the phase histograms; with metrics off nothing is timed.
    #[tokio::test]
    async fn process_records_phases_only_when_on() {
        let (mut s, _rx) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        assert!(!s.timed());
        s.metrics = Some(ZoneMetrics::new());
        assert!(s.timed());
        s.process().await;
        let m = s.metrics.clone().unwrap();
        m.update(&s);
        let t = m.registry.render();
        assert!(
            t.contains(
                "zone_phase_seconds_count{phase=\"pump_flush\"} 1
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_clients 0
"
            ) && t.contains(
                "zone_db_queue 0
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "zone_world_link_up 0
"
            ),
            "{t}"
        );
    }
}
