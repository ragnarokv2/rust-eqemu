# Performance reports: C++ upstream against the Rust port

`2026-12-07-10bots/` and `2026-12-07-30bots/`: `crates/eq-bot/scripts/compare_rounds.sh` (see `crates/eq-bot/COMPARE.md`)
on one 4 CPU cloud container shared with other work (x86_64): upstream EQEmu/Server 1d9cb5c7 (RelWithDebInfo, `-O2 -g`,
built by `crates/eq-bot/diff/build-linux.sh`, Perl and Lua off) against the Rust release build of the branch
`ccr-compare-cpp`, a local MariaDB 10.11 with the PEQ dump of db.eqemu.dev (7 Dec 2026), 300 s per run, a 30 s discarded
warm-up of each stack, then three interleaved rounds C++, Rust, C++, Rust, C++, Rust. Server programs pinned to CPUs 2-3
(`EQBOT_COMPARE_SERVER_CPUS`), bots and the database on CPUs 0-1; the run waited for a 1 minute load under 0.5 before
each start. `summary.md` is the median and min-max table with the load before and after every run (`loads.tsv`);
`runN_<stack>.md/.json` are the single reports (their date stamp is the container's clock).
