# Server comparison under the same bot load

- **When:** 20261130_220443
- **Load:** 10 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **C++:** upstream EQEmu, the build in /home/user/cpp-build/bin

| Metric | C++ | Better |
|---|---:|---|
| Stack ready (ms) | 3854 | lower |
| Loops completed | 46 | higher |
| Step failures | 60 | lower |
| Disconnects | 16 | lower |
| Server processes that ended (crashes) | 2 | lower |
| Server log errors | 10 | lower |
| Memory, peak, all processes (MB) | 296 | lower |
| Memory, mean, all processes (MB) | 258 | lower |
| CPU time (s) | 23.6 | lower |
| CPU time per loop (ms) | 513 | lower |
| zone_in: median (ms) | 759 | lower |
| zone_in: p95 (ms) | 893 | lower |
| zone_in: first, zone booting (ms) | 801 | lower |
| zone_in: failures | 1 | lower |
| walk: median (ms) | 754 | lower |
| walk: p95 (ms) | 804 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 27.2 | lower |
| say: p95 (ms) | 42.2 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.0 | lower |
| target: p95 (ms) | 21.9 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 33236 | lower |
| combat: p95 (ms) | 37411 | lower |
| combat: failures | 10 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 3 | lower |
| group: median (ms) | 337 | lower |
| group: p95 (ms) | 3025 | lower |
| group: failures | 10 | lower |
| zone_neighbour: median (ms) | 5819 | lower |
| zone_neighbour: p95 (ms) | 6780 | lower |
| zone_neighbour: failures | 20 | lower |
| camp_relog: median (ms) | 3281 | lower |
| camp_relog: p95 (ms) | 4897 | lower |
| camp_relog: failures | 16 | lower |

## C++ processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 34.1 | 18.1 | 4.7 |  |
| world | 30.7 | 30.7 | 2.5 |  |
| zone1 | 76.6 | 71.8 | 3.6 | yes |
| zone2 | 77.4 | 60.9 | 6.4 |  |
| zone3 | 76.9 | 76.1 | 6.4 | yes |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
