# C++ vs Rust, 3 interleaved runs each

| Metric | C++ median (min-max) | Rust median (min-max) | Rust / C++ | Reading |
|---|---:|---:|---:|---|
| Stack ready (ms) | 4066 (3958-4468) | 1852 (1837-2042) | 0.46x | Rust lower |
| Loops completed | 114 (103-173) | 173 (173-173) | 1.52x | within noise |
| Step failures | 125 (66-205) | 62 (62-64) | 0.50x | within noise |
| Disconnects | 30 (2-31) | 0 (0-0) | 0.00x | Rust lower |
| Server processes that ended | 2 (0-2) | 0 (0-0) | 0.00x | within noise |
| Memory, peak, all processes (MB) | 301 (272-301) | 393 (361-427) | 1.31x | Rust higher |
| Memory, mean, all processes (MB) | 260 (251-261) | 345 (336-355) | 1.32x | Rust higher |
| CPU time (s) | 39.2 (35.4-68.0) | 74.6 (74.4-75.4) | 1.90x | Rust higher |
| CPU time per loop (ms) | 381 (311-393) | 431 (430-436) | 1.13x | within noise |
| camp_relog: median (ms) | 3317 (3235-3326) | 3126 (3122-3127) | 0.94x | Rust lower |
| camp_relog: p95 (ms) | 5022 (4934-5093) | 3398 (3332-4702) | 0.68x | Rust lower |
| camp_relog: failures | 30 (2-31) | 0 (0-0) | 0.00x | Rust lower |
| combat: median (ms) | 31095 (31073-31107) | 31075 (31059-31078) | 1.00x | within noise |
| combat: p95 (ms) | 42132 (42104-55604) | 42118 (42099-42123) | 1.00x | within noise |
| combat: failures | 60 (30-72) | 60 (60-60) | 1.00x | within noise |
| group: median (ms) | 330 (319-358) | 322 (321-322) | 0.98x | within noise |
| group: p95 (ms) | 3024 (3020-3030) | 3014 (3010-3020) | 1.00x | within noise |
| group: failures | 28 (0-42) | 0 (0-0) | 0.00x | within noise |
| loot: median (ms) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | - | within noise |
| loot: p95 (ms) | 0.0 (0.0-0.0) | 0.0 (0.0-0.0) | - | within noise |
| loot: failures | 4 (4-4) | 2 (2-4) | 0.50x | within noise |
| say: median (ms) | 27.7 (24.9-27.9) | 29.2 (26.1-30.5) | 1.05x | within noise |
| say: p95 (ms) | 57.9 (46.4-64.9) | 45.7 (45.4-49.4) | 0.79x | within noise |
| say: failures | 0 (0-2) | 0 (0-0) | same | within noise |
| target: median (ms) | 21.2 (21.1-21.3) | 21.0 (20.9-21.1) | 0.99x | Rust lower |
| target: p95 (ms) | 22.0 (22.0-22.1) | 25.9 (24.8-26.2) | 1.17x | Rust higher |
| walk: median (ms) | 759 (752-763) | 752 (737-767) | 0.99x | within noise |
| walk: p95 (ms) | 805 (802-809) | 809 (808-812) | 1.00x | within noise |
| zone_in: median (ms) | 786 (770-821) | 615 (598-624) | 0.78x | Rust lower |
| zone_in: p95 (ms) | 960 (912-1291) | 764 (711-848) | 0.80x | within noise |
| zone_in: first, zone booting (ms) | 858 (806-906) | 776 (764-848) | 0.90x | within noise |
| zone_in: failures | 0 (0-1) | 0 (0-0) | same | within noise |
| zone_neighbour: median (ms) | 5900 (5845-5900) | 5901 (5895-5904) | 1.00x | within noise |
| zone_neighbour: p95 (ms) | 6931 (5970-6997) | 6189 (6154-6363) | 0.89x | within noise |
| zone_neighbour: failures | 30 (0-56) | 0 (0-0) | 0.00x | within noise |

Load average (1 minute) before and after each run:

| Run | Stack | Before | After |
|---|---|---:|---:|
| warmup | cpp | 0.01 | 0.86 |
| warmup | rust | 0.16 | 1.94 |
| run1 | cpp | 0.16 | 1.08 |
| run1 | rust | 0.18 | 2.03 |
| run2 | cpp | 0.16 | 0.76 |
| run2 | rust | 0.20 | 1.76 |
| run3 | cpp | 0.17 | 0.23 |
| run3 | rust | 0.08 | 1.45 |
