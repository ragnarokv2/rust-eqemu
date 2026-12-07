# Server comparison under the same bot load

- **When:** 20261130_215628
- **Load:** 10 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **Rust:** rust-eqemu bfe98076, release build (/home/user/cmp-target/release)

| Metric | Rust | Better |
|---|---:|---|
| Stack ready (ms) | 1834 | lower |
| Loops completed | 70 | higher |
| Step failures | 13 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 390 | lower |
| Memory, mean, all processes (MB) | 343 | lower |
| CPU time (s) | 45.6 | lower |
| CPU time per loop (ms) | 652 | lower |
| zone_in: median (ms) | 603 | lower |
| zone_in: p95 (ms) | 802 | lower |
| zone_in: first, zone booting (ms) | 802 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 739 | lower |
| walk: p95 (ms) | 813 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 25.4 | lower |
| say: p95 (ms) | 42.3 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 20.9 | lower |
| target: p95 (ms) | 21.8 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 32928 | lower |
| combat: p95 (ms) | 46166 | lower |
| combat: failures | 10 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 3 | lower |
| group: median (ms) | 310 | lower |
| group: p95 (ms) | 3024 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5817 | lower |
| zone_neighbour: p95 (ms) | 5898 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3070 | lower |
| camp_relog: p95 (ms) | 4623 | lower |
| camp_relog: failures | 0 | lower |

## Rust processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 136 | 91.6 | 5.8 |  |
| world | 14.1 | 14.1 | 4.6 |  |
| zone1 | 70.3 | 70.2 | 2.1 |  |
| zone2 | 84.6 | 82.4 | 10.9 |  |
| zone3 | 85.9 | 85.0 | 22.2 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
