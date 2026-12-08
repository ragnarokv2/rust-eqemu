# Server comparison under the same bot load

- **When:** 20261130_232039
- **Load:** 30 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **C++:** upstream EQEmu, the build in /home/user/cpp-build/bin

| Metric | C++ | Better |
|---|---:|---|
| Stack ready (ms) | 3958 | lower |
| Loops completed | 114 | higher |
| Step failures | 125 | lower |
| Disconnects | 31 | lower |
| Server processes that ended (crashes) | 2 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 301 | lower |
| Memory, mean, all processes (MB) | 261 | lower |
| CPU time (s) | 35.4 | lower |
| CPU time per loop (ms) | 311 | lower |
| zone_in: median (ms) | 786 | lower |
| zone_in: p95 (ms) | 1291 | lower |
| zone_in: first, zone booting (ms) | 806 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 759 | lower |
| walk: p95 (ms) | 802 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 27.7 | lower |
| say: p95 (ms) | 57.9 | lower |
| say: failures | 2 | lower |
| target: median (ms) | 21.3 | lower |
| target: p95 (ms) | 22.0 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31107 | lower |
| combat: p95 (ms) | 42132 | lower |
| combat: failures | 30 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 4 | lower |
| group: median (ms) | 358 | lower |
| group: p95 (ms) | 3024 | lower |
| group: failures | 28 | lower |
| zone_neighbour: median (ms) | 5900 | lower |
| zone_neighbour: p95 (ms) | 6997 | lower |
| zone_neighbour: failures | 30 | lower |
| camp_relog: median (ms) | 3326 | lower |
| camp_relog: p95 (ms) | 4934 | lower |
| camp_relog: failures | 31 | lower |

## C++ processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 33.9 | 18.1 | 7.7 |  |
| world | 30.7 | 30.7 | 2.7 |  |
| zone1 | 74.4 | 57.0 | 2.6 | yes |
| zone2 | 80.8 | 78.4 | 16.1 | yes |
| zone3 | 80.8 | 76.5 | 6.2 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
