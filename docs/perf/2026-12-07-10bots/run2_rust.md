# Server comparison under the same bot load

- **When:** 20261130_221126
- **Load:** 10 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **Rust:** rust-eqemu bfe98076, release build (/home/user/cmp-target/release)

| Metric | Rust | Better |
|---|---:|---|
| Stack ready (ms) | 1736 | lower |
| Loops completed | 60 | higher |
| Step failures | 21 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 406 | lower |
| Memory, mean, all processes (MB) | 376 | lower |
| CPU time (s) | 42.1 | lower |
| CPU time per loop (ms) | 702 | lower |
| zone_in: median (ms) | 601 | lower |
| zone_in: p95 (ms) | 799 | lower |
| zone_in: first, zone booting (ms) | 799 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 736 | lower |
| walk: p95 (ms) | 803 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 29.7 | lower |
| say: p95 (ms) | 45.3 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.0 | lower |
| target: p95 (ms) | 22.0 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31100 | lower |
| combat: p95 (ms) | 33590 | lower |
| combat: failures | 20 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 63.7 | lower |
| loot: failures | 1 | lower |
| group: median (ms) | 303 | lower |
| group: p95 (ms) | 2174 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5853 | lower |
| zone_neighbour: p95 (ms) | 5993 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3084 | lower |
| camp_relog: p95 (ms) | 3193 | lower |
| camp_relog: failures | 0 | lower |

## Rust processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 152 | 125 | 5.1 |  |
| world | 14.0 | 14.0 | 4.6 |  |
| zone1 | 70.3 | 70.3 | 2.2 |  |
| zone2 | 84.7 | 82.1 | 9.6 |  |
| zone3 | 85.4 | 84.6 | 20.7 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
