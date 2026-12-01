//! The world's optional metrics (nothing in the C++ corresponds to this; see `eq-metrics`). Off
//! unless `server.metrics.port` is set: `World::metrics` stays `None` and nothing listens. World
//! serves on that port itself; the zones take the ports above it (see the zone's metrics.rs).

use eq_metrics::{Counter, Gauge, Registry};
use std::sync::Arc;

pub struct WorldMetrics {
    pub registry: Arc<Registry>,
    players: Arc<Gauge>,
    zones_up: Arc<Gauge>,
    zones_booting: Arc<Gauge>,
    login_link_up: Arc<Gauge>,
    /// characters that went online (CLE status Offline -> Online)
    pub logins: Arc<Counter>,
}

impl WorldMetrics {
    pub fn new() -> Arc<WorldMetrics> {
        let r = Registry::new();
        let g = |n, h| r.gauge(n, h, &[]);
        Arc::new(WorldMetrics {
            players: g(
                "world_players_online",
                "Characters online (ClientList numplayers).",
            ),
            zones_up: g("world_zones_up", "Zone servers connected and booted."),
            zones_booting: g(
                "world_zones_booting",
                "Zone servers connected and still booting.",
            ),
            login_link_up: g("world_login_link_up", "1 when a login server link is up."),
            logins: r.counter(
                "world_character_logins_total",
                "Characters that came online (use rate() for logins per minute).",
                &[],
            ),
            registry: r,
        })
    }

    /// Once per world tick.
    pub fn update(&self, w: &crate::world::World) {
        let booting = w.zs.iter().filter(|z| z.is_booting_up).count();
        self.players.set(w.numplayers as i64);
        self.zones_booting.set(booting as i64);
        self.zones_up.set((w.zs.len() - booting) as i64);
        self.login_link_up.set(w.ls_connected_any() as i64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_the_world_series() {
        let m = WorldMetrics::new();
        m.logins.inc();
        let t = m.registry.render();
        assert!(
            t.contains(
                "world_character_logins_total 1
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "world_players_online 0
"
            ),
            "{t}"
        );
        assert!(
            t.contains(
                "world_login_link_up 0
"
            ),
            "{t}"
        );
    }
}
