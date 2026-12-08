# Server comparison under the same bot load

- **When:** 20261130_232722
- **Load:** 30 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **Rust:** rust-eqemu bfe98076, release build (/home/user/cmp-target/release)

| Metric | Rust | Better |
|---|---:|---|
| Stack ready (ms) | 1852 | lower |
| Loops completed | 173 | higher |
| Step failures | 64 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 361 | lower |
| Memory, mean, all processes (MB) | 336 | lower |
| CPU time (s) | 74.4 | lower |
| CPU time per loop (ms) | 430 | lower |
| zone_in: median (ms) | 615 | lower |
| zone_in: p95 (ms) | 764 | lower |
| zone_in: first, zone booting (ms) | 764 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 737 | lower |
| walk: p95 (ms) | 808 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 30.5 | lower |
| say: p95 (ms) | 49.4 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.1 | lower |
| target: p95 (ms) | 26.2 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31075 | lower |
| combat: p95 (ms) | 42099 | lower |
| combat: failures | 60 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 4 | lower |
| group: median (ms) | 322 | lower |
| group: p95 (ms) | 3020 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5904 | lower |
| zone_neighbour: p95 (ms) | 6154 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3126 | lower |
| camp_relog: p95 (ms) | 3398 | lower |
| camp_relog: failures | 0 | lower |

## Rust processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 104 | 83.3 | 9.6 |  |
| world | 13.9 | 13.8 | 6.2 |  |
| zone1 | 88.0 | 86.6 | 43.8 |  |
| zone2 | 69.2 | 69.1 | 1.9 |  |
| zone3 | 86.4 | 83.3 | 12.8 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
