# What the zone loop waits for (22 Dec 2026)

A zone is one loop: a database query that a handler awaits stops every client of the zone. PEQ data of db.eqemu.dev
in a local MariaDB 10.11 (commit per write flushed, local disk) on a cloud container. A production disk and a database
on another host make every row below slower. "SQL" is the statement timed in the database; "handler" is the Rust
handler timed in a release build.

## Fixed

| what | how often | on the loop before | after | how |
|---|---|---|---|---|
| Barter buyer item search (`LIKE` over 136k item names) | each search in the buyer window | handler 44-117 ms; SQL 0.65-1.5 s on a cold cache | under 0.05 ms | read on a task (`off_loop`) |
| Recipe search | each search | handler 60-98 ms right after a table copy, SQL 30-40 ms warm, by name 13 ms | under 0.05 ms | the same |
| Bazaar search, 5000 listings | each search | handler 7-8 ms, grows with the listings | under 0.05 ms | the same |
| Faction hits | each kill, per faction and group member | one commit each, 0.3 ms here | queued | write-behind |
| Combat skill-ups | often in combat | one commit each, 0.3 ms here | queued | write-behind |

That others do not wait is tested with the table locked (`a_slow_*` tests): the handler returns, and a client that left
or closed the window gets nothing.

## Left

| what | cost | why it stays |
|---|---|---|
| Combine: recipe lookup | 10 ms each | not cached: a recipe enabled or disabled while the zone runs counts at once, as in the C++. A combine moves items, so it is not split. A prefilter on the component ids in the query gave 0.5 ms |
| Items not yet loaded (`load_items`) | 0.6 ms for 20 rows, 100 ms on a cold database cache | first use of an item only |
| Title check on a skill-up or level (`SELECT * FROM titles`) | 0.3 ms | small |
| Merchant open with no temporary items; sale to a merchant | 0.2 ms; 0.3 ms | small; the sale moves items, and a queued delete could be read back before it ran |
| Spell memorize and scribe, timers, auras | one commit, 0.3 ms | small, not frequent |
| Trader and barter purchases, parcels, guild bank, looting, trades | several statements of under 1 ms each, not timed end to end | they move items and coin: not split without claiming ownership first |
| Barter buyer list | one query per buyer, not timed with data | opened rarely |
| GM commands (`#find`, `#show`), `#reload` | 4-600 ms for the name scans | GM only, rare |
| Zone-in (`finish_zone_entry`) | not timed here | the zoning work |
| World messages (group, raid, guild, expedition) | not timed | |

## CPU

`perf_bench` (release, no database): per tick, 200 NPCs and 200 clients take 1.5 ms in `npc_process_all` and
`process_clients` together, 1000 NPCs and 100 clients under 2 ms. The zone state save runs at shutdown only. No CPU pass
needs work at these sizes. Line of sight and pathing on real maps were not timed.
