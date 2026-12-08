# Server comparison under the same bot load

- **When:** 20261130_214916
- **Load:** 10 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **C++:** upstream EQEmu, the build in /home/user/cpp-build/bin

| Metric | C++ | Better |
|---|---:|---|
| Stack ready (ms) | 3747 | lower |
| Loops completed | 60 | higher |
| Step failures | 30 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 1 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 295 | lower |
| Memory, mean, all processes (MB) | 250 | lower |
| CPU time (s) | 30.7 | lower |
| CPU time per loop (ms) | 512 | lower |
| zone_in: median (ms) | 783 | lower |
| zone_in: p95 (ms) | 858 | lower |
| zone_in: first, zone booting (ms) | 858 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 762 | lower |
| walk: p95 (ms) | 807 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 23.1 | lower |
| say: p95 (ms) | 52.0 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.2 | lower |
| target: p95 (ms) | 21.9 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 33256 | lower |
| combat: p95 (ms) | 36340 | lower |
| combat: failures | 30 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 43.6 | lower |
| loot: failures | 0 | lower |
| group: median (ms) | 315 | lower |
| group: p95 (ms) | 2833 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5821 | lower |
| zone_neighbour: p95 (ms) | 6738 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3246 | lower |
| camp_relog: p95 (ms) | 5088 | lower |
| camp_relog: failures | 0 | lower |

## C++ processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 33.8 | 18.1 | 5.4 |  |
| world | 30.6 | 30.6 | 2.5 |  |
| zone1 | 77.3 | 77.0 | 16.9 |  |
| zone2 | 76.8 | 71.3 | 3.5 | yes |
| zone3 | 76.2 | 52.8 | 2.5 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
