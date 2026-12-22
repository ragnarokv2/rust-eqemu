# Content audit

`eq-devtools content-audit` reads a server's database, and its map files, and lists content the server
cannot use, so that it can be fixed before a player meets it. It only reads (`SELECT`, in a read-only
session).

```
cargo build --release -p eq-devtools
cd <server folder>                      # where eqemu_config.json is
<path>/eq-devtools content-audit
```

| Option | Meaning |
| --- | --- |
| `-c <file>` | the config; default `eqemu_config.json`. `content_database` is used when it has one, else `database` |
| `-m <dir>` | the maps folder (it holds `base/*.map`, and `water/*.wtr` if you have them); default: `maps` or `Maps` beside the config |
| `-f text\|csv\|json` | output; default `text`. With `csv` and `json` the summary goes to stderr |
| `-s error\|warning\|none` | the lowest severity that makes the exit code 1; default `error` |

Exit code: 0 nothing at or above `-s`; 1 something is; 2 the audit is not complete (no connection, a table
or column a check needs is missing, a value it cannot read such as a NULL coordinate, a map that does not
load). Extra tables and columns are fine.

A text line is `severity check table id zone why`; `id` is the row's key (`a/b` for two columns), `zone` is
`-` for rows of no zone. CSV has the same six columns. JSON is `{"findings": [...], "summary": {check:
count}, "skipped": [...]}`.

## Checks

`error`: a player misses something. `warning`: a row does nothing.

| Check | Finds |
| --- | --- |
| `npc-loottable`, `npc-spell-list`, `npc-spell-effects`, `npc-merchant` | an NPC type names a row that is not there |
| `loot-lootdrop`, `loot-item` | a loot table names a missing lootdrop, or a lootdrop a missing item. A warning if no NPC or enabled `global_loot` row rolls it |
| `loot-never` | a chance that cannot drop: table `probability` or `multiplier` 0, item `chance` 0, item `multiplier` 0 where the table gives no `droplimit` or `mindrop`, `npc_min_level` above `npc_max_level`. Chance 0 with `disabled_chance` set is a drop you switched off and is left out |
| `loot-empty`, `loot-orphan` | a lootdrop without items; rows of a loot table or lootdrop that is not there |
| `merchant-item`, `tradeskill-item`, `task-item`, `other-item` | a missing item sold, used in a recipe, rewarded or asked for by a task, or in ground spawns, forage, fishing, starting items |
| `tradeskill-orphan`, `task-ref` | recipe entries without recipe; task rows without task, tasks without activities |
| `door-ref` | a teleport door to a zone that is not there, a missing key item or trigger door |
| `spawn-group` | a spawn point whose group is missing, has no entry, or only entries with chance 0 |
| `spawn-npc` | a spawn entry with a missing NPC. An error only when a spawn point uses the group and no other NPC of it can spawn |
| `spawn-zone`, `spawn-unused` | a spawn point of an unknown zone; a group no spawn point uses, an entry of no group |
| `grid-missing`, `grid-points` | a path grid that is not there, a grid without points, points without grid |
| `zonepoint-zone` | a zone point to a zone id that is not there (target 0, a teleport inside the zone, is left out) |
| `npc-spell`, `npc-spell-orphan` | NPC spell lists with spells not in `spells_new` or a missing parent list; entries of no list |
| `item-spell` | an item's click, proc, worn, focus, scroll or bard effect is not in `spells_new`. One line per column and spell, with the number of items; the id is the first of them |

## Geometry checks

For zones with a map file, spawn points, grid points, zone lines, arrival points and the doors a player
has to use (teleport, locked or keyed) are tested against the map of their zone version (the version 0 row's
when the version has none; a grid takes the version of the spawn points that walk it):

- `geo-under`: nothing below (10 units of slack), something above.
- `geo-void`: nothing below or above.
- `geo-high`: more than 100 above the floor, and nothing else of the zone at that height within 200.
  Flyers, swimmers and boats are left out, as is anything in water when there is a water map.
- `geo-map`: 20 % or more (at least 20 points) of a zone are under or outside the map. The map is then the
  finding, and the zone's points are not listed. Stock maps of a few zones are like this.

A grid gets one line per check, with the number of points.

These are warnings, and hints more than proof: the server's maps are not the client's zone, so platforms,
ships and water without a `.wtr` file can show up. Go and look (`#zone`, `#goto`) before you move a row.

## What it does not know

- Expansion and content flags are not applied: a broken row of a disabled expansion is listed too.
- Quest scripts are not read: what only a script uses (a spawn, a reward) is not seen.
- Tables a fork adds are not checked.
