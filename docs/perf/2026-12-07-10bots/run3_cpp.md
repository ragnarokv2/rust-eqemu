# Server comparison under the same bot load

- **When:** 20261130_221907
- **Load:** 10 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **C++:** upstream EQEmu, the build in /home/user/cpp-build/bin

| Metric | C++ | Better |
|---|---:|---|
| Stack ready (ms) | 4203 | lower |
| Loops completed | 60 | higher |
| Step failures | 14 | lower |
| Disconnects | 0 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 267 | lower |
| Memory, mean, all processes (MB) | 246 | lower |
| CPU time (s) | 31.6 | lower |
| CPU time per loop (ms) | 526 | lower |
| zone_in: median (ms) | 773 | lower |
| zone_in: p95 (ms) | 880 | lower |
| zone_in: first, zone booting (ms) | 880 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 763 | lower |
| walk: p95 (ms) | 794 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 24.7 | lower |
| say: p95 (ms) | 46.0 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.2 | lower |
| target: p95 (ms) | 21.9 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 35755 | lower |
| combat: p95 (ms) | 54189 | lower |
| combat: failures | 10 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 4 | lower |
| group: median (ms) | 321 | lower |
| group: p95 (ms) | 3025 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5903 | lower |
| zone_neighbour: p95 (ms) | 6972 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3271 | lower |
| camp_relog: p95 (ms) | 5086 | lower |
| camp_relog: failures | 0 | lower |

## C++ processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 34 | 18.0 | 5.5 |  |
| world | 30.6 | 30.6 | 2.5 |  |
| zone1 | 78.3 | 74.0 | 5.7 |  |
| zone2 | 46.2 | 46.2 | 1.2 |  |
| zone3 | 78.2 | 77.1 | 16.7 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
