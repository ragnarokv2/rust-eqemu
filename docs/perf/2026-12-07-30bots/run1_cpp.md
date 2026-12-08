# Server comparison under the same bot load

- **When:** 20261130_224707
- **Load:** 30 bots for 300 s, each looping through: zone_in, walk, say, target, combat, loot, group, zone_neighbour, camp_relog
- **Machine:** linux x86_64, 2 CPUs
- **C++:** upstream EQEmu, the build in /home/user/cpp-build/bin

| Metric | C++ | Better |
|---|---:|---|
| Stack ready (ms) | 4468 | lower |
| Loops completed | 173 | higher |
| Step failures | 66 | lower |
| Disconnects | 2 | lower |
| Server processes that ended (crashes) | 0 | lower |
| Server log errors | 0 | lower |
| Memory, peak, all processes (MB) | 272 | lower |
| Memory, mean, all processes (MB) | 251 | lower |
| CPU time (s) | 68.0 | lower |
| CPU time per loop (ms) | 393 | lower |
| zone_in: median (ms) | 821 | lower |
| zone_in: p95 (ms) | 960 | lower |
| zone_in: first, zone booting (ms) | 858 | lower |
| zone_in: failures | 0 | lower |
| walk: median (ms) | 752 | lower |
| walk: p95 (ms) | 805 | lower |
| walk: failures | 0 | lower |
| say: median (ms) | 27.9 | lower |
| say: p95 (ms) | 64.9 | lower |
| say: failures | 0 | lower |
| target: median (ms) | 21.1 | lower |
| target: p95 (ms) | 22.1 | lower |
| target: failures | 0 | lower |
| combat: median (ms) | 31073 | lower |
| combat: p95 (ms) | 42104 | lower |
| combat: failures | 60 | lower |
| loot: median (ms) | 0.0 | lower |
| loot: p95 (ms) | 0.0 | lower |
| loot: failures | 4 | lower |
| group: median (ms) | 330 | lower |
| group: p95 (ms) | 3020 | lower |
| group: failures | 0 | lower |
| zone_neighbour: median (ms) | 5900 | lower |
| zone_neighbour: p95 (ms) | 6931 | lower |
| zone_neighbour: failures | 0 | lower |
| camp_relog: median (ms) | 3317 | lower |
| camp_relog: p95 (ms) | 5093 | lower |
| camp_relog: failures | 2 | lower |

## C++ processes

| Process | Peak MB | Mean MB | CPU s | Ended |
|---|---:|---:|---:|---|
| login | 34.1 | 18.7 | 13.0 |  |
| world | 30.8 | 30.7 | 3.6 |  |
| zone1 | 80.6 | 75.8 | 8.6 |  |
| zone2 | 45.6 | 45.6 | 1.1 |  |
| zone3 | 81.0 | 79.9 | 41.7 |  |

One stack only: a baseline of this machine. The latencies are measured by the bots (send to answer), so they include the network stack of the machine.
