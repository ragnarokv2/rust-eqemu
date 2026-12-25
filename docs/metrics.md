# Metrics

Not in the C++: a Prometheus page for the running servers, and `#perf` in game for a GM. It is **off by
default**: with no port configured nothing listens, nothing is timed and nothing extra is sent. It is set in
the server config file, not as a rule (the rule table mirrors upstream's):

```json
{ "server": { "metrics": { "port": 9100 } } }
```

| Program | Page |
|---|---|
| `rust-world` | `http://127.0.0.1:9100/metrics` (the port itself) |
| `rust-zone` | `http://127.0.0.1:<port + 1 + (the zone's UDP port - server.zones.ports.low)>/metrics`, so the first zone world boots is on 9101, the next on 9102 |

Pages are bound to 127.0.0.1 only and have no authentication; put a reverse proxy in front if they must
leave the machine. A port that cannot be bound is logged as a warning and the server runs on without metrics.

Series (histograms use buckets of 100 us, 500 us, 1 ms, 5 ms, 10 ms, 32 ms, 100 ms and 1 s):

- zone tick: `zone_tick_seconds{kind="wall"|"cpu"}`, `zone_tick_lag_seconds`, `zone_phase_seconds{phase}`
- zone health: `zone_tick_worst_microseconds{zone,instance}` (longest tick of the last 60 seconds, only while a
  zone is booted), and `host_zone_panics_total`, `host_zone_restarts_total` (`rust-server`'s counts, restarts being static zones started again; the same on
  every zone's page; 0 for a `rust-zone` process)
- zone state: `zone_clients`, `zone_npcs`, `zone_corpses`, `zone_entity_ids_used`, `zone_groups`, `zone_raids`,
  `zone_world_link_up`, `zone_queryserv_link_up`, `zone_db_queue`, `zone_db_write_seconds`
- saves, with `scope="zone"` (queued by this zone) and `scope="all"` (its whole queue): `zone_db_jobs_waiting`,
  `zone_db_oldest_waiting_milliseconds`, `zone_db_characters_unsaved` (their last save failed),
  `zone_db_writes_total` (`rate()` of it is writes per second), `zone_db_writes_failed_total`,
  `zone_db_write_retries_total`; write times `zone_db_write_seconds` (zone) and `zone_db_write_all_seconds`. The log
  warns once when the oldest waiting save is over 30 s old ("Saves are falling behind") and once when it has
  caught up
- packets: `zone_opcodes_in_total{op}`, `zone_opcodes_out_total{op}`, `zone_opcodes_unhandled_total{op}`,
  `zone_opcode_seconds{op}` (handler time)
- Lua: `zone_lua_script_seconds{script}`, `zone_lua_event_seconds{event}`, `zone_lua_errors_total{script}`
- world: `world_players_online`, `world_zones_up`, `world_zones_booting`, `world_login_link_up`,
  `world_character_logins_total` (use `rate(...[1m])` for logins per minute)

`#perf` (status 100, only with metrics on; it is not in `command_settings` otherwise) prints the last
minute of tick times (p50, p95, p99, max), clients, NPCs, the database queue and the five slowest opcodes and Lua
scripts since boot. A sample scrape config:

```yaml
scrape_configs:
  - job_name: rust-eqemu
    static_configs:
      - targets: ['127.0.0.1:9100', '127.0.0.1:9101', '127.0.0.1:9102']
```

The code is `crates/eq-metrics` (atomics and fixed buckets; the page uses axum, already a dependency of the
loginserver). `SOAK_METRICS=1` runs the eq-bot soak with the zones' metrics on.
