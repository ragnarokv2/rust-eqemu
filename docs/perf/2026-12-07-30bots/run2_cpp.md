# Server comparison under the same bot load

- **When:** 20261130_230418
- **Load:** 30 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **C++:** upstream EQEmu, the build in /home/user/cpp-build/bin

| Metric | C++ | Better |
|---|---:|---|
| Stack ready (ms) | 4066 | lower |
| Loops completed | 103 | higher |
| Step failures | 205 | lower |
| Disconnects | 30 | lower |
| Server processes that ended (crashes) | 2 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 301 | lower |
| Memory, mean, all processes (MB) | 260 | lower |
| CPU time (s) | 39.2 | lower |
| CPU time per loop (ms) | 381 | lower |
| zone_in: median (ms) | 770 | lower |
| zone_in: p95 (ms) | 912 | lower |
| zone_in: first, zone booting (ms) | 906 | lower |
| zone_in: failures | 1 | lower |
| walk: median (ms) | 763 | lower |
| walk: p95 (ms) | 809 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 24.9 | lower |
| say: p95 (ms) | 46.4 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.2 | lower |
| target: p95 (ms) | 22.0 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31095 | lower |
| combat: p95 (ms) | 55604 | lower |
| combat: failures | 72 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 4 | lower |
| group: median (ms) | 319 | lower |
| group: p95 (ms) | 3030 | lower |
| group: failures | 42 | lower |
| zone_neighbour: median (ms) | 5845 | lower |
| zone_neighbour: p95 (ms) | 5970 | lower |
| zone_neighbour: failures | 56 | lower |
| camp_relog: median (ms) | 3235 | lower |
| camp_relog: p95 (ms) | 5022 | lower |
| camp_relog: failures | 30 | lower |

## C++ processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 34.1 | 18.4 | 8.9 |  |
| world | 30.6 | 30.6 | 3.1 |  |
| zone1 | 80.2 | 62.0 | 15.3 | yes |
| zone2 | 79.5 | 76.6 | 5.8 | yes |
| zone3 | 76.3 | 72.8 | 6.2 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
