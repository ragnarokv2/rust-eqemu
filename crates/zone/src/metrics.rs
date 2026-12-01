//! The zone's optional metrics (nothing in the C++ corresponds to this; see `eq-metrics`). Off
//! unless `server.metrics.port` is set in the config: `Server::metrics` stays `None`, nothing
//! listens and no timing is taken.

use eq_metrics::{Gauge, Histogram, Registry};
use std::collections::HashMap;
use std::sync::Arc;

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

/// A gauge and the function that reads its value from the zone.
type StateGauge = (Arc<Gauge>, fn(&crate::Server) -> i64);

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
            registry,
        })
    }

    /// Once per tick: copy the zone's state into the gauges.
    pub fn update(&self, s: &crate::Server) {
        for (g, f) in &self.gauges {
            g.set(f(s));
        }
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
