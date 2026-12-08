# Server comparison under the same bot load

- **When:** 20261130_222611
- **Load:** 10 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **Rust:** rust-eqemu bfe98076, release build (/home/user/cmp-target/release)

| Metric | Rust | Better |
|---|---:|---|
| Stack ready (ms) | 1846 | lower |
| Loops completed | 60 | higher |
| Step failures | 21 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 390 | lower |
| Memory, mean, all processes (MB) | 362 | lower |
| CPU time (s) | 41.8 | lower |
| CPU time per loop (ms) | 697 | lower |
| zone_in: median (ms) | 614 | lower |
| zone_in: p95 (ms) | 766 | lower |
| zone_in: first, zone booting (ms) | 766 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 732 | lower |
| walk: p95 (ms) | 809 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 26.2 | lower |
| say: p95 (ms) | 38.0 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.0 | lower |
| target: p95 (ms) | 21.9 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31097 | lower |
| combat: p95 (ms) | 33563 | lower |
| combat: failures | 20 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 43.9 | lower |
| loot: failures | 1 | lower |
| group: median (ms) | 322 | lower |
| group: p95 (ms) | 1848 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5832 | lower |
| zone_neighbour: p95 (ms) | 5911 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3096 | lower |
| camp_relog: p95 (ms) | 4732 | lower |
| camp_relog: failures | 0 | lower |

## Rust processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 136 | 111 | 5.4 |  |
| world | 14.2 | 14.1 | 4.4 |  |
| zone1 | 85.1 | 84.5 | 20.3 |  |
| zone2 | 84.4 | 82.3 | 9.6 |  |
| zone3 | 70.3 | 70.3 | 2.1 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
