# Server comparison under the same bot load

- **When:** 20261130_225450
- **Load:** 30 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **Rust:** rust-eqemu bfe98076, release build (/home/user/cmp-target/release)

| Metric | Rust | Better |
|---|---:|---|
| Stack ready (ms) | 1837 | lower |
| Loops completed | 173 | higher |
| Step failures | 62 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 427 | lower |
| Memory, mean, all processes (MB) | 345 | lower |
| CPU time (s) | 75.4 | lower |
| CPU time per loop (ms) | 436 | lower |
| zone_in: median (ms) | 624 | lower |
| zone_in: p95 (ms) | 711 | lower |
| zone_in: first, zone booting (ms) | 776 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 767 | lower |
| walk: p95 (ms) | 809 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 26.1 | lower |
| say: p95 (ms) | 45.7 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.0 | lower |
| target: p95 (ms) | 24.8 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31059 | lower |
| combat: p95 (ms) | 42123 | lower |
| combat: failures | 60 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 2 | lower |
| group: median (ms) | 322 | lower |
| group: p95 (ms) | 3010 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5901 | lower |
| zone_neighbour: p95 (ms) | 6363 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3127 | lower |
| camp_relog: p95 (ms) | 4702 | lower |
| camp_relog: failures | 0 | lower |

## Rust processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 168 | 92.0 | 10.1 |  |
| world | 14.0 | 13.9 | 6.3 |  |
| zone1 | 88.5 | 86.7 | 43.9 |  |
| zone2 | 87.6 | 83.5 | 13.2 |  |
| zone3 | 68.8 | 68.8 | 1.9 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
