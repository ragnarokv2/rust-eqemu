# C++ vs Rust, 3 interleaved runs each

| Metric | C++ median (min-max) | Rust median (min-max) | Rust / C++ | Reading |
|---|---:|---:|---:|---|
| Stack ready (ms) | 3854 (3747-4203) | 1834 (1736-1846) | 0.48x | Rust lower |
| Loops completed | 60 (46-60) | 60 (60-70) | 1.00x | within noise |
| Step failures | 30 (14-60) | 21 (13-21) | 0.70x | within noise |
| Disconnects | 0 (0-16) | 0 (0-0) | same | within noise |
| Server processes that ended | 1 (0-2) | 0 (0-0) | 0.00x | within noise |
| Memory, peak, all processes (MB) | 295 (267-296) | 390 (390-406) | 1.32x | Rust higher |
| Memory, mean, all processes (MB) | 250 (246-258) | 362 (343-376) | 1.45x | Rust higher |
| CPU time (s) | 30.7 (23.6-31.6) | 42.1 (41.8-45.6) | 1.37x | Rust higher |
| CPU time per loop (ms) | 513 (512-526) | 697 (652-702) | 1.36x | Rust higher |
| camp_relog: median (ms) | 3271 (3246-3281) | 3084 (3070-3096) | 0.94x | Rust lower |
| camp_relog: p95 (ms) | 5086 (4897-5088) | 4623 (3193-4732) | 0.91x | within noise |
| camp_relog: failures | 0 (0-16) | 0 (0-0) | same | within noise |
| combat: median (ms) | 33256 (33236-35755) | 31100 (31097-32928) | 0.94x | within noise |
| combat: p95 (ms) | 37411 (36340-54189) | 33590 (33563-46166) | 0.90x | within noise |
| combat: failures | 10 (10-30) | 20 (10-20) | 2.00x | within noise |
| group: median (ms) | 321 (315-337) | 310 (303-322) | 0.96x | within noise |
| group: p95 (ms) | 3025 (2833-3025) | 2174 (1848-3024) | 0.72x | within noise |
| group: failures | 0 (0-10) | 0 (0-0) | same | within noise |
| loot: median (ms) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | - | within noise |
| loot: p95 (ms) | 0.0 (0.0-43.6) | 43.9 (0.0-63.7) | - | within noise |
| loot: failures | 3 (0-4) | 1 (1-3) | 0.33x | within noise |
| say: median (ms) | 24.7 (23.1-27.2) | 26.2 (25.4-29.7) | 1.06x | within noise |
| say: p95 (ms) | 46.0 (42.2-52.0) | 42.3 (38.0-45.3) | 0.92x | within noise |
| target: median (ms) | 21.2 (21.0-21.2) | 21.0 (20.9-21.0) | 0.99x | Rust lower |
| target: p95 (ms) | 21.9 (21.9-21.9) | 21.9 (21.8-22.0) | 1.00x | within noise |
| walk: median (ms) | 762 (754-763) | 736 (732-739) | 0.97x | Rust lower |
| walk: p95 (ms) | 804 (794-807) | 809 (803-813) | 1.01x | within noise |
| zone_in: median (ms) | 773 (759-783) | 603 (601-614) | 0.78x | Rust lower |
| zone_in: p95 (ms) | 880 (858-893) | 799 (766-802) | 0.91x | Rust lower |
| zone_in: first, zone booting (ms) | 858 (801-880) | 799 (766-802) | 0.93x | within noise |
| zone_in: failures | 0 (0-1) | 0 (0-0) | same | within noise |
| zone_neighbour: median (ms) | 5821 (5819-5903) | 5832 (5817-5853) | 1.00x | within noise |
| zone_neighbour: p95 (ms) | 6780 (6738-6972) | 5911 (5898-5993) | 0.87x | Rust lower |
| zone_neighbour: failures | 0 (0-20) | 0 (0-0) | same | within noise |

Load average (1 minute) before and after each run:

| Run | Stack | Before | After |
|---|---|---:|---:|
| warmup | cpp | 0.18 | 0.43 |
| warmup | rust | 0.16 | 1.16 |
| run1 | cpp | 0.15 | 0.37 |
| run1 | rust | 0.14 | 0.61 |
| run2 | cpp | 0.16 | 0.13 |
| run2 | rust | 0.05 | 0.93 |
| run3 | cpp | 0.17 | 0.60 |
| run3 | rust | 0.16 | 0.87 |
