# Server comparison under the same bot load

- **When:** 20261130_231132
- **Load:** 30 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **Rust:** rust-eqemu bfe98076, release build (/home/user/cmp-target/release)

| Metric | Rust | Better |
|---|---:|---|
| Stack ready (ms) | 2042 | lower |
| Loops completed | 173 | higher |
| Step failures | 62 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 393 | lower |
| Memory, mean, all processes (MB) | 355 | lower |
| CPU time (s) | 74.6 | lower |
| CPU time per loop (ms) | 431 | lower |
| zone_in: median (ms) | 598 | lower |
| zone_in: p95 (ms) | 848 | lower |
| zone_in: first, zone booting (ms) | 848 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 752 | lower |
| walk: p95 (ms) | 812 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 29.2 | lower |
| say: p95 (ms) | 45.4 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 20.9 | lower |
| target: p95 (ms) | 25.9 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31078 | lower |
| combat: p95 (ms) | 42118 | lower |
| combat: failures | 60 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 2 | lower |
| group: median (ms) | 321 | lower |
| group: p95 (ms) | 3014 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5895 | lower |
| zone_neighbour: p95 (ms) | 6189 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3122 | lower |
| camp_relog: p95 (ms) | 3332 | lower |
| camp_relog: failures | 0 | lower |

## Rust processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 136 | 102 | 9.9 |  |
| world | 13.9 | 13.9 | 6.3 |  |
| zone1 | 86.4 | 83.2 | 12.8 |  |
| zone2 | 87.7 | 86.6 | 43.7 |  |
| zone3 | 69.0 | 68.9 | 2.0 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
