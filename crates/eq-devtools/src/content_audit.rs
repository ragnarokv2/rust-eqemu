//! `eq-devtools content-audit` (no upstream tool): content of a server's database, and of its map
//! files, that the server cannot use. It only reads. See `docs/content-audit.md`.

use eq_map::water::WaterMap;
use eq_map::{BEST_Z_INVALID, Map, Vec3};
use mysql_async::prelude::{FromRow, Queryable};
use mysql_async::{Conn, Row, from_row_opt};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// dead content: the server runs, the row does nothing
    Warning,
    /// something a player is meant to get or meet is missing
    Error,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub check: &'static str,
    pub table: &'static str,
    /// the key of the row; the parts of a composite key are joined with `/`
    pub id: String,
    /// zone short name, empty when the row belongs to no zone
    pub zone: String,
    pub why: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// findings per check, 0 included
    pub counts: BTreeMap<&'static str, usize>,
    /// checks (or parts of the geometry check) that did not run, and why
    pub skipped: Vec<String>,
}

impl Report {
    fn add(
        &mut self,
        severity: Severity,
        check: &'static str,
        table: &'static str,
        id: String,
        zone: String,
        why: String,
    ) {
        *self.counts.entry(check).or_default() += 1;
        self.findings.push(Finding {
            severity,
            check,
            table,
            id,
            zone,
            why,
        });
    }
}

struct Check {
    name: &'static str,
    severity: Severity,
    table: &'static str,
    /// selects (id, zone, why)
    sql: &'static str,
}

use Severity::{Error as E, Warning as W};

macro_rules! check {
    ($name:literal, $sev:expr, $table:literal, $($sql:expr),+) => {
        Check { name: $name, severity: $sev, table: $table, sql: concat!($($sql),+) }
    };
}

/// The zone short name of a column that holds a zoneidnumber.
macro_rules! zone_of {
    ($col:literal) => {
        concat!(
            "IFNULL((SELECT z.short_name FROM zone z WHERE z.zoneidnumber = ",
            $col,
            " ORDER BY z.version LIMIT 1), ",
            $col,
            ")"
        )
    };
}

/// A column of `items` that names a spell. 0, -1 and 65535 mean none. One line per missing spell:
/// stock data names a few thousand items' worth of them.
macro_rules! item_spell {
    ($col:literal) => {
        check!(
            "item-spell",
            W,
            "items",
            "SELECT MIN(i.id), '', CONCAT('",
            $col,
            " ', i.",
            $col,
            ", ' is not in spells_new (', COUNT(*), ' items, this is the first)') \
             FROM items i LEFT JOIN spells_new s ON s.id = i.",
            $col,
            " WHERE i.",
            $col,
            " > 0 AND i.",
            $col,
            " <> 65535 AND s.id IS NULL GROUP BY i.",
            $col
        )
    };
}

/// An NPC column that names a row of another table.
macro_rules! npc_ref {
    ($name:literal, $col:literal, $target:literal, $key:literal) => {
        check!(
            $name,
            E,
            "npc_types",
            "SELECT n.id, '', CONCAT('",
            $col,
            " ', n.",
            $col,
            ", ' has no row in ",
            $target,
            " (', n.name, ')') FROM npc_types n LEFT JOIN ",
            $target,
            " t ON t.",
            $key,
            " = n.",
            $col,
            " WHERE n.",
            $col,
            " <> 0 AND t.",
            $key,
            " IS NULL"
        )
    };
}

/// Some NPC or global_loot row rolls the loottable of `e` (a loottable_entries row).
macro_rules! rolled {
    () => {
        "(e.loottable_id IN (SELECT loottable_id FROM npc_types) \
         OR e.loottable_id IN (SELECT loottable_id FROM global_loot WHERE enabled <> 0))"
    };
}

/// An NPC or global_loot rolls the lootdrop of `d` (a lootdrop_entries row).
macro_rules! drop_rolled {
    () => {
        concat!(
            "EXISTS (SELECT 1 FROM loottable_entries e WHERE e.lootdrop_id = d.lootdrop_id AND ",
            rolled!(),
            ")"
        )
    };
}

/// A spawnentry `e` whose NPC is missing; `$where` narrows it, `$note` says what follows from it.
macro_rules! missing_npc {
    ($sev:expr, $note:literal, $($where:expr),+) => {
        check!(
            "spawn-npc",
            $sev,
            "spawnentry",
            "SELECT CONCAT(e.spawngroupID, '/', e.npcID), \
             IFNULL((SELECT MIN(s.zone) FROM spawn2 s WHERE s.spawngroupID = e.spawngroupID), ''), \
             CONCAT('NPC ', e.npcID, ' does not exist; ",
            $note,
            "') FROM spawnentry e JOIN spawngroup g ON g.id = e.spawngroupID \
             LEFT JOIN npc_types n ON n.id = e.npcID WHERE n.id IS NULL AND ",
            $($where),+
        )
    };
}

/// The group of `e` has a spawn point.
macro_rules! placed {
    () => {
        "EXISTS (SELECT 1 FROM spawn2 p WHERE p.spawngroupID = e.spawngroupID)"
    };
}

/// The group of `e` has an NPC that can spawn.
macro_rules! other_spawns {
    () => {
        "EXISTS (SELECT 1 FROM spawnentry o JOIN npc_types m ON m.id = o.npcID \
         WHERE o.spawngroupID = e.spawngroupID AND o.chance > 0)"
    };
}

const CHECKS: &[Check] = &[
    npc_ref!("npc-loottable", "loottable_id", "loottable", "id"),
    npc_ref!("npc-spell-list", "npc_spells_id", "npc_spells", "id"),
    npc_ref!(
        "npc-spell-effects",
        "npc_spells_effects_id",
        "npc_spells_effects",
        "id"
    ),
    check!(
        "npc-merchant",
        E,
        "npc_types",
        "SELECT n.id, '', CONCAT('merchant_id ', n.merchant_id, ' has no rows in merchantlist (', n.name, ')') \
         FROM npc_types n WHERE n.merchant_id <> 0 \
         AND NOT EXISTS (SELECT 1 FROM merchantlist m WHERE m.merchantid = n.merchant_id)"
    ),
    check!(
        "loot-lootdrop",
        E,
        "loottable_entries",
        "SELECT CONCAT(e.loottable_id, '/', e.lootdrop_id), '', CONCAT('lootdrop ', e.lootdrop_id, ' does not exist') \
         FROM loottable_entries e JOIN loottable t ON t.id = e.loottable_id \
         LEFT JOIN lootdrop d ON d.id = e.lootdrop_id WHERE d.id IS NULL AND ",
        rolled!()
    ),
    check!(
        "loot-lootdrop",
        W,
        "loottable_entries",
        "SELECT CONCAT(e.loottable_id, '/', e.lootdrop_id), '', CONCAT('lootdrop ', e.lootdrop_id, ' does not exist (no NPC uses the loottable)') \
         FROM loottable_entries e JOIN loottable t ON t.id = e.loottable_id \
         LEFT JOIN lootdrop d ON d.id = e.lootdrop_id WHERE d.id IS NULL AND NOT ",
        rolled!()
    ),
    check!(
        "loot-orphan",
        W,
        "loottable_entries",
        "SELECT CONCAT(e.loottable_id, '/', e.lootdrop_id), '', CONCAT('loottable ', e.loottable_id, ' does not exist') \
         FROM loottable_entries e LEFT JOIN loottable t ON t.id = e.loottable_id WHERE t.id IS NULL"
    ),
    check!(
        "loot-orphan",
        W,
        "lootdrop_entries",
        "SELECT CONCAT(e.lootdrop_id, '/', e.item_id), '', CONCAT('lootdrop ', e.lootdrop_id, ' does not exist') \
         FROM lootdrop_entries e LEFT JOIN lootdrop d ON d.id = e.lootdrop_id WHERE d.id IS NULL"
    ),
    check!(
        "loot-item",
        E,
        "lootdrop_entries",
        "SELECT CONCAT(d.lootdrop_id, '/', d.item_id), '', CONCAT('item ', d.item_id, ' does not exist') \
         FROM lootdrop_entries d LEFT JOIN items i ON i.id = d.item_id WHERE i.id IS NULL AND ",
        drop_rolled!()
    ),
    check!(
        "loot-item",
        W,
        "lootdrop_entries",
        "SELECT CONCAT(d.lootdrop_id, '/', d.item_id), '', CONCAT('item ', d.item_id, ' does not exist (nothing rolls the lootdrop)') \
         FROM lootdrop_entries d LEFT JOIN items i ON i.id = d.item_id WHERE i.id IS NULL AND NOT ",
        drop_rolled!()
    ),
    check!(
        "loot-empty",
        W,
        "loottable_entries",
        "SELECT CONCAT(e.loottable_id, '/', e.lootdrop_id), '', CONCAT('lootdrop ', e.lootdrop_id, ' has no items') \
         FROM loottable_entries e JOIN loottable t ON t.id = e.loottable_id JOIN lootdrop d ON d.id = e.lootdrop_id \
         WHERE NOT EXISTS (SELECT 1 FROM lootdrop_entries i WHERE i.lootdrop_id = e.lootdrop_id)"
    ),
    // add_loot_table_ex: a table entry drops nothing with multiplier 0 or probability <= 0
    check!(
        "loot-never",
        W,
        "loottable_entries",
        "SELECT CONCAT(loottable_id, '/', lootdrop_id), '', CONCAT('never rolled: probability ', probability, \
         ', multiplier ', multiplier) FROM loottable_entries WHERE probability <= 0 OR multiplier = 0"
    ),
    // chance 0 with disabled_chance set is how the editors switch a drop off: not a finding
    check!(
        "loot-never",
        W,
        "lootdrop_entries",
        "SELECT CONCAT(lootdrop_id, '/', item_id), '', CASE \
         WHEN chance <= 0 THEN CONCAT('never drops: chance ', chance) \
         ELSE CONCAT('never drops: npc_min_level ', npc_min_level, ' is above npc_max_level ', npc_max_level) END \
         FROM lootdrop_entries WHERE (chance <= 0 AND disabled_chance <= 0) \
         OR (npc_max_level > 0 AND npc_min_level > npc_max_level)"
    ),
    // add_loot_drop_table: multiplier 0 matters only where droplimit and mindrop are 0
    check!(
        "loot-never",
        W,
        "lootdrop_entries",
        "SELECT CONCAT(d.lootdrop_id, '/', d.item_id), '', 'never drops: multiplier 0 and no droplimit or mindrop' \
         FROM lootdrop_entries d WHERE d.multiplier = 0 AND d.chance > 0 \
         AND EXISTS (SELECT 1 FROM loottable_entries e WHERE e.lootdrop_id = d.lootdrop_id) \
         AND NOT EXISTS (SELECT 1 FROM loottable_entries e WHERE e.lootdrop_id = d.lootdrop_id \
         AND (e.droplimit <> 0 OR e.mindrop <> 0))"
    ),
    check!(
        "merchant-item",
        E,
        "merchantlist",
        "SELECT CONCAT(m.merchantid, '/', m.slot), '', CONCAT('item ', m.item, ' does not exist') \
         FROM merchantlist m LEFT JOIN items i ON i.id = m.item WHERE i.id IS NULL"
    ),
    // a container entry below 1000 is a world container type (forge, oven), not an item
    check!(
        "tradeskill-item",
        E,
        "tradeskill_recipe_entries",
        "SELECT e.id, '', CONCAT('item ', e.item_id, ' does not exist (recipe ', e.recipe_id, ' ', r.name, ')') \
         FROM tradeskill_recipe_entries e JOIN tradeskill_recipe r ON r.id = e.recipe_id \
         LEFT JOIN items i ON i.id = e.item_id \
         WHERE r.enabled <> 0 AND i.id IS NULL AND NOT (e.iscontainer = 1 AND e.item_id < 1000)"
    ),
    check!(
        "tradeskill-orphan",
        W,
        "tradeskill_recipe_entries",
        "SELECT e.id, '', CONCAT('recipe ', e.recipe_id, ' does not exist') \
         FROM tradeskill_recipe_entries e LEFT JOIN tradeskill_recipe r ON r.id = e.recipe_id WHERE r.id IS NULL"
    ),
    check!(
        "task-ref",
        W,
        "task_activities",
        "SELECT CONCAT(a.taskid, '/', a.activityid), '', CONCAT('task ', a.taskid, ' does not exist') \
         FROM task_activities a LEFT JOIN tasks t ON t.id = a.taskid WHERE t.id IS NULL"
    ),
    check!(
        "task-ref",
        W,
        "tasks",
        "SELECT t.id, '', CONCAT('task has no activities (', t.title, ')') FROM tasks t \
         WHERE NOT EXISTS (SELECT 1 FROM task_activities a WHERE a.taskid = t.id)"
    ),
    check!(
        "task-ref",
        E,
        "tasksets",
        "SELECT CONCAT(s.id, '/', s.taskid), '', CONCAT('task ', s.taskid, ' does not exist') \
         FROM tasksets s LEFT JOIN tasks t ON t.id = s.taskid WHERE t.id IS NULL"
    ),
    // only the door types that move the player (57, 58) read dest_zone
    check!(
        "door-ref",
        E,
        "doors",
        "SELECT d.id, d.zone, CONCAT('teleport door ', d.doorid, ' leads to unknown zone ', d.dest_zone) \
         FROM doors d WHERE d.opentype IN (57, 58) AND d.dest_zone NOT IN ('', 'NONE') \
         AND NOT EXISTS (SELECT 1 FROM zone z WHERE z.short_name = d.dest_zone)"
    ),
    check!(
        "door-ref",
        E,
        "doors",
        "SELECT d.id, d.zone, CONCAT('door ', d.doorid, ' needs key item ', d.keyitem, ', which does not exist') \
         FROM doors d LEFT JOIN items i ON i.id = d.keyitem WHERE d.keyitem > 0 AND i.id IS NULL"
    ),
    check!(
        "door-ref",
        W,
        "doors",
        "SELECT d.id, d.zone, CONCAT('zone ', d.zone, ' does not exist') FROM doors d \
         WHERE NOT EXISTS (SELECT 1 FROM zone z WHERE z.short_name = d.zone)"
    ),
    check!(
        "door-ref",
        W,
        "doors",
        "SELECT d.id, d.zone, CONCAT('door ', d.doorid, ' triggers door ', d.triggerdoor, ', which the zone does not have') \
         FROM doors d WHERE d.triggerdoor > 0 AND NOT EXISTS (SELECT 1 FROM doors o WHERE o.zone = d.zone \
         AND o.doorid = d.triggerdoor AND (o.version = d.version OR o.version = -1 OR d.version = -1))"
    ),
    check!(
        "spawn-group",
        E,
        "spawn2",
        "SELECT s.id, s.zone, CONCAT('spawn group ', s.spawngroupID, ' does not exist') \
         FROM spawn2 s LEFT JOIN spawngroup g ON g.id = s.spawngroupID WHERE g.id IS NULL"
    ),
    check!(
        "spawn-zone",
        E,
        "spawn2",
        "SELECT s.id, s.zone, CONCAT('zone ', IFNULL(s.zone, 'NULL'), ' does not exist') FROM spawn2 s \
         WHERE NOT EXISTS (SELECT 1 FROM zone z WHERE z.short_name = s.zone)"
    ),
    check!(
        "spawn-group",
        E,
        "spawn2",
        "SELECT s.id, s.zone, CONCAT('spawn group ', g.id, ' has no spawnentry rows') \
         FROM spawn2 s JOIN spawngroup g ON g.id = s.spawngroupID \
         WHERE NOT EXISTS (SELECT 1 FROM spawnentry e WHERE e.spawngroupID = g.id)"
    ),
    check!(
        "spawn-group",
        E,
        "spawn2",
        "SELECT s.id, s.zone, CONCAT('spawn group ', s.spawngroupID, ': every entry has chance 0') FROM spawn2 s \
         WHERE EXISTS (SELECT 1 FROM spawnentry e WHERE e.spawngroupID = s.spawngroupID) \
         AND NOT EXISTS (SELECT 1 FROM spawnentry e WHERE e.spawngroupID = s.spawngroupID AND e.chance > 0)"
    ),
    check!(
        "spawn-unused",
        W,
        "spawngroup",
        "SELECT g.id, '', CONCAT(IF(EXISTS (SELECT 1 FROM spawnentry e WHERE e.spawngroupID = g.id), \
         'no spawn2 point uses it', 'no spawnentry rows and no spawn2 point'), ' (', g.name, ')') \
         FROM spawngroup g WHERE NOT EXISTS (SELECT 1 FROM spawn2 s WHERE s.spawngroupID = g.id)"
    ),
    missing_npc!(
        E,
        "the group has no other NPC that can spawn",
        placed!(),
        " AND NOT ",
        other_spawns!()
    ),
    missing_npc!(
        W,
        "the other entries of the group still spawn",
        other_spawns!()
    ),
    missing_npc!(
        W,
        "no spawn2 point uses the group",
        "NOT ",
        placed!(),
        " AND NOT ",
        other_spawns!()
    ),
    check!(
        "spawn-unused",
        W,
        "spawnentry",
        "SELECT CONCAT(e.spawngroupID, '/', e.npcID), '', CONCAT('spawn group ', e.spawngroupID, ' does not exist') \
         FROM spawnentry e LEFT JOIN spawngroup g ON g.id = e.spawngroupID WHERE g.id IS NULL"
    ),
    check!(
        "grid-missing",
        W,
        "spawn2",
        "SELECT s.id, s.zone, CONCAT('pathgrid ', s.pathgrid, ' does not exist in the zone') \
         FROM spawn2 s JOIN zone z ON z.short_name = s.zone AND z.version = 0 \
         WHERE s.pathgrid <> 0 AND NOT EXISTS (SELECT 1 FROM grid g WHERE g.id = s.pathgrid AND g.zoneid = z.zoneidnumber)"
    ),
    check!(
        "grid-points",
        W,
        "grid",
        "SELECT g.id, ",
        zone_of!("g.zoneid"),
        ", 'grid has no points' FROM grid g \
         WHERE NOT EXISTS (SELECT 1 FROM grid_entries e WHERE e.gridid = g.id AND e.zoneid = g.zoneid)"
    ),
    check!(
        "grid-points",
        W,
        "grid_entries",
        "SELECT o.gridid, ",
        zone_of!("o.zoneid"),
        ", CONCAT(o.n, ' points of a grid that has no grid row') FROM \
         (SELECT gridid, zoneid, COUNT(*) AS n FROM grid_entries GROUP BY zoneid, gridid) o \
         WHERE NOT EXISTS (SELECT 1 FROM grid g WHERE g.id = o.gridid AND g.zoneid = o.zoneid)"
    ),
    // target 0 is left out: stock data uses it for teleports inside a zone (vexthal)
    check!(
        "zonepoint-zone",
        E,
        "zone_points",
        "SELECT p.id, p.zone, CONCAT('zone point ', p.number, ' leads to unknown zone id ', p.target_zone_id) \
         FROM zone_points p WHERE p.target_zone_id <> 0 \
         AND NOT EXISTS (SELECT 1 FROM zone z WHERE z.zoneidnumber = p.target_zone_id)"
    ),
    check!(
        "zonepoint-zone",
        W,
        "zone_points",
        "SELECT p.id, p.zone, CONCAT('zone ', IFNULL(p.zone, 'NULL'), ' does not exist') FROM zone_points p \
         WHERE NOT EXISTS (SELECT 1 FROM zone z WHERE z.short_name = p.zone)"
    ),
    check!(
        "npc-spell",
        E,
        "npc_spells_entries",
        "SELECT e.id, '', CONCAT('spell ', e.spellid, ' is not in spells_new (list ', e.npc_spells_id, ')') \
         FROM npc_spells_entries e JOIN npc_spells l ON l.id = e.npc_spells_id \
         LEFT JOIN spells_new s ON s.id = e.spellid WHERE e.spellid <> 0 AND s.id IS NULL"
    ),
    check!(
        "npc-spell",
        E,
        "npc_spells",
        "SELECT l.id, '', CONCAT('a proc spell is not in spells_new: attack ', l.attack_proc, ', range ', \
         l.range_proc, ', defensive ', l.defensive_proc) FROM npc_spells l WHERE \
         (l.attack_proc > 0 AND NOT EXISTS (SELECT 1 FROM spells_new s WHERE s.id = l.attack_proc)) \
         OR (l.range_proc > 0 AND NOT EXISTS (SELECT 1 FROM spells_new s WHERE s.id = l.range_proc)) \
         OR (l.defensive_proc > 0 AND NOT EXISTS (SELECT 1 FROM spells_new s WHERE s.id = l.defensive_proc))"
    ),
    check!(
        "npc-spell",
        E,
        "npc_spells",
        "SELECT l.id, '', CONCAT('parent_list ', l.parent_list, ' does not exist') FROM npc_spells l \
         LEFT JOIN npc_spells p ON p.id = l.parent_list WHERE l.parent_list <> 0 AND p.id IS NULL"
    ),
    check!(
        "npc-spell-orphan",
        W,
        "npc_spells_entries",
        "SELECT e.id, '', CONCAT('spell list ', e.npc_spells_id, ' does not exist') FROM npc_spells_entries e \
         LEFT JOIN npc_spells l ON l.id = e.npc_spells_id WHERE l.id IS NULL"
    ),
    item_spell!("clickeffect"),
    item_spell!("proceffect"),
    item_spell!("worneffect"),
    item_spell!("focuseffect"),
    item_spell!("scrolleffect"),
    item_spell!("bardeffect"),
    check!(
        "other-item",
        E,
        "ground_spawns",
        "SELECT g.id, ",
        zone_of!("g.zoneid"),
        ", CONCAT('item ', g.item, ' does not exist') \
         FROM ground_spawns g LEFT JOIN items i ON i.id = g.item WHERE i.id IS NULL"
    ),
    check!(
        "other-item",
        E,
        "forage",
        "SELECT f.id, ",
        zone_of!("f.zoneid"),
        ", CONCAT('item ', f.Itemid, ' does not exist') \
         FROM forage f LEFT JOIN items i ON i.id = f.Itemid WHERE i.id IS NULL"
    ),
    check!(
        "other-item",
        E,
        "fishing",
        "SELECT f.id, ",
        zone_of!("f.zoneid"),
        ", CONCAT('item ', f.Itemid, ' does not exist') \
         FROM fishing f LEFT JOIN items i ON i.id = f.Itemid WHERE i.id IS NULL"
    ),
    check!(
        "other-item",
        E,
        "starting_items",
        "SELECT s.id, '', CONCAT('item ', s.item_id, ' does not exist') \
         FROM starting_items s LEFT JOIN items i ON i.id = s.item_id WHERE i.id IS NULL"
    ),
];

/// A custom database may hold a NULL or a value of another range where stock data never does:
/// that row is left out and the audit says it is not complete.
async fn rows<T: FromRow>(
    conn: &mut Conn,
    sql: &str,
    what: &str,
    skipped: &mut Vec<String>,
) -> Result<Vec<T>, mysql_async::Error> {
    let mut out = Vec::new();
    let mut bad = 0usize;
    let mut result = conn.query_iter(sql).await?;
    result
        .for_each(|row: Row| match from_row_opt(row) {
            Ok(v) => out.push(v),
            Err(_) => bad += 1,
        })
        .await?;
    if bad > 0 {
        skipped.push(format!(
            "{what}: {bad} rows with a value that cannot be read"
        ));
    }
    Ok(out)
}

async fn run_check(conn: &mut Conn, c: &Check, r: &mut Report) {
    type Row3 = (Option<String>, Option<String>, Option<String>);
    r.counts.entry(c.name).or_default();
    let what = format!("{} on {}", c.name, c.table);
    match rows::<Row3>(conn, c.sql, &what, &mut r.skipped).await {
        Ok(found) => {
            for (id, zone, why) in found {
                r.add(
                    c.severity,
                    c.name,
                    c.table,
                    id.unwrap_or_default(),
                    zone.unwrap_or_default(),
                    why.unwrap_or_default(),
                );
            }
        }
        // a custom database that lacks a table or a column: the other checks still run
        Err(e) => r.skipped.push(format!("{what}: {e}")),
    }
}

/// The ids of a task's `a|b,charges|c` list; entries that are not a number are left out.
fn list_ids(list: &str) -> impl Iterator<Item = i64> {
    list.split('|')
        .filter_map(|e| e.split(',').next()?.trim().parse::<i64>().ok())
        .filter(|&id| id != 0)
}

/// `reward_id_list` and `item_id_list` hold lists, so they are matched here rather than in SQL.
async fn task_items(conn: &mut Conn, r: &mut Report) {
    r.counts.entry("task-item").or_default();
    let skipped = &mut r.skipped;
    let read = async {
        let items: HashSet<i64> = rows(conn, "SELECT id FROM items", "task-item", skipped)
            .await?
            .into_iter()
            .collect();
        // reward_method 2: the quest script gives the reward, the list is not read
        let rewards: Vec<(i64, String)> = rows(
            conn,
            "SELECT id, reward_id_list FROM tasks WHERE reward_method <> 2 AND reward_id_list <> ''",
            "task-item",
            skipped,
        )
        .await?;
        let wanted: Vec<(i64, i64, String)> = rows(
            conn,
            "SELECT taskid, activityid, item_id_list FROM task_activities WHERE item_id_list <> ''",
            "task-item",
            skipped,
        )
        .await?;
        Ok::<_, mysql_async::Error>((items, rewards, wanted))
    };
    let (items, rewards, wanted) = match read.await {
        Ok(v) => v,
        Err(e) => return r.skipped.push(format!("task-item: {e}")),
    };
    for (task, list) in rewards {
        for item in list_ids(&list).filter(|i| !items.contains(i)) {
            let why = format!("reward item {item} does not exist");
            r.add(
                E,
                "task-item",
                "tasks",
                task.to_string(),
                String::new(),
                why,
            );
        }
    }
    for (task, activity, list) in wanted {
        let ids: Vec<i64> = list_ids(&list).collect();
        let missing: Vec<String> = ids
            .iter()
            .filter(|i| !items.contains(i))
            .map(i64::to_string)
            .collect();
        if missing.is_empty() {
            continue;
        }
        // any one item of the list counts, so the activity is stuck only when none exists
        let (sev, note) = if missing.len() == ids.len() {
            (E, "no item of the list exists")
        } else {
            (W, "other items of the list exist")
        };
        let why = format!("item {} does not exist; {note}", missing.join(","));
        let id = format!("{task}/{activity}");
        r.add(sev, "task-item", "task_activities", id, String::new(), why);
    }
}

/// How far a point may be below the floor under it (stock points sit a little inside the ground).
const UNDER_TOLERANCE: f32 = 10.0;
/// How far above the floor a point is "far above it".
const HIGH: f32 = 100.0;
/// zone_points coordinates that mean "keep the player's own".
const KEEP: f32 = 999_999.0;

/// A map with this share of its points outside the geometry (and at least this many) is itself the
/// finding: stock maps of several zones are incomplete or do not match the database.
const BAD_MAP_SHARE: f32 = 0.2;
const BAD_MAP_POINTS: usize = 20;

/// Where a point is, judged by the zone's geometry. `airborne`: what is there may fly or swim.
pub fn judge(map: &Map, x: f32, y: f32, z: f32, airborne: bool) -> Option<(&'static str, String)> {
    let below = map.find_ground(&Vec3::new(x, y, z + UNDER_TOLERANCE), None);
    if below != BEST_Z_INVALID {
        let up = z - below;
        return (up > HIGH && !airborne).then(|| {
            (
                "geo-high",
                format!("{up:.0} above the floor at z {below:.0}"),
            )
        });
    }
    let above = map.find_ceiling(&Vec3::new(x, y, z), None);
    if above != BEST_Z_INVALID {
        Some(("geo-under", format!("under the floor at z {above:.0}")))
    } else {
        Some(("geo-void", "no geometry above or below".to_string()))
    }
}

/// A point high above the floor is on purpose, or on geometry the map lacks (a water surface without
/// a water map, a platform), when something else of the zone stands at that height nearby.
fn supported(p: &Point, others: &[(f32, f32, f32, &'static str, String)]) -> bool {
    let (x, y, z) = p.at;
    let own = p.owner();
    others.iter().any(|(ox, oy, oz, table, owner)| {
        let d2 = (ox - x).powi(2) + (oy - y).powi(2);
        // the same x, y is a stack of placeholders, not a second witness
        (1.0..=200.0 * 200.0).contains(&d2)
            && (oz - z).abs() <= 15.0
            && (*table, owner) != (own.0, &own.1)
    })
}

impl Point {
    /// What the point belongs to: its row, or for a grid point the grid.
    fn owner(&self) -> (&'static str, String) {
        let id = self.id.split('/').next().unwrap_or_default();
        (self.table, id.to_string())
    }
}

struct Point {
    table: &'static str,
    id: String,
    zone: String,
    what: &'static str,
    at: (f32, f32, f32),
    airborne: bool,
}

/// An NPC (`n`) that needs no floor: it flies, floats, levitates, swims or is a boat.
macro_rules! airborne {
    () => {
        "(n.flymode IN (1, 2, 4) OR n.underwater <> 0 OR n.race IN (72, 73, 114, 404, 533, 550, 551, 552))"
    };
}

/// (table, what, SQL selecting id, zone, zone version, x, y, z, airborne)
const POINTS: &[(&str, &str, &str)] = &[
    (
        "spawn2",
        "spawn point",
        concat!(
            "SELECT CAST(s.id AS CHAR), s.zone, s.version, s.x, s.y, s.z, EXISTS (SELECT 1 FROM spawnentry e \
             JOIN npc_types n ON n.id = e.npcID WHERE e.spawngroupID = s.spawngroupID AND ",
            airborne!(),
            ") FROM spawn2 s WHERE NOT (EXISTS (SELECT 1 FROM spawnentry e WHERE e.spawngroupID = s.spawngroupID) \
             AND NOT EXISTS (SELECT 1 FROM spawnentry e JOIN npc_types n ON n.id = e.npcID \
             WHERE e.spawngroupID = s.spawngroupID AND n.race NOT IN (127, 240)))"
        ),
    ),
    // only doors a player has to use: most others are scenery, set into floors and walls on purpose
    (
        "doors",
        "door",
        "SELECT CAST(id AS CHAR), zone, version, pos_x, pos_y, pos_z, 1 FROM doors \
         WHERE keyitem > 0 OR lockpick > 0 OR (opentype IN (57, 58) AND dest_zone NOT IN ('', 'NONE'))",
    ),
    (
        "zone_points",
        "zone line",
        "SELECT CAST(id AS CHAR), zone, version, x, y, z, 0 FROM zone_points WHERE NOT (x = 0 AND y = 0 AND z = 0)",
    ),
    (
        "zone_points",
        "arrival point",
        "SELECT CAST(p.id AS CHAR), z.short_name, 0, p.target_x, p.target_y, p.target_z, 0 FROM zone_points p \
         JOIN zone z ON z.zoneidnumber = p.target_zone_id AND z.version = 0 WHERE p.target_zone_id <> 0",
    ),
    // a grid has no version: that of the spawn points that walk it. The join builds that set once;
    // grid_entries is the biggest table here
    (
        "grid_entries",
        "grid point",
        concat!(
            "SELECT CONCAT(e.gridid, '/', e.number), z.short_name, IFNULL(u.version, 0), e.x, e.y, e.z, \
             IFNULL(u.airborne, 0) FROM grid_entries e \
             JOIN zone z ON z.zoneidnumber = e.zoneid AND z.version = 0 \
             LEFT JOIN (SELECT s.zone, s.pathgrid, MIN(s.version) AS version, MAX(",
            airborne!(),
            ") AS airborne FROM spawn2 s JOIN spawnentry se ON se.spawngroupID = s.spawngroupID \
             JOIN npc_types n ON n.id = se.npcID WHERE s.pathgrid <> 0 GROUP BY s.zone, s.pathgrid) u \
             ON u.zone = z.short_name AND u.pathgrid = e.gridid"
        ),
    ),
];

/// A patrol grid has many points: one finding per grid and check, with the count.
fn per_grid(found: Vec<(&'static str, String, Point)>) -> Vec<(&'static str, String, Point)> {
    let mut out: Vec<(&'static str, String, Point)> = Vec::new();
    let mut grids: HashMap<(&'static str, String, String), (usize, usize)> = HashMap::new();
    for (check, why, mut p) in found {
        if p.table != "grid_entries" {
            out.push((check, why, p));
            continue;
        }
        let grid = p.id.split('/').next().unwrap_or_default().to_string();
        match grids.entry((check, p.zone.clone(), grid)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut().1 += 1,
            std::collections::hash_map::Entry::Vacant(e) => {
                p.id = e.key().2.clone();
                e.insert((out.len(), 1));
                out.push((check, why, p));
            }
        }
    }
    for (at, n) in grids.into_values() {
        if n > 1 {
            out[at].1 = format!("{n} points; first: {}", out[at].1);
        }
    }
    out
}

async fn geometry(conn: &mut Conn, maps: &Path, r: &mut Report) {
    for name in ["geo-high", "geo-map", "geo-under", "geo-void"] {
        r.counts.entry(name).or_default();
    }
    type Zone = (Option<String>, i64, Option<String>);
    let sql = "SELECT short_name, version, map_file_name FROM zone";
    let zones = match rows::<Zone>(conn, sql, "geometry: zone", &mut r.skipped).await {
        Ok(z) => z,
        Err(e) => return r.skipped.push(format!("geometry: {e}")),
    };
    let file_of: HashMap<(String, i64), String> = zones
        .into_iter()
        .filter_map(|(short, version, map)| {
            let short = short?.to_ascii_lowercase();
            let file = map.filter(|m| !m.is_empty());
            let file = file.map_or_else(|| short.clone(), |f| f.to_ascii_lowercase());
            Some(((short, version), file))
        })
        .collect();

    let mut by_map: BTreeMap<String, Vec<Point>> = BTreeMap::new();
    for &(table, what, sql) in POINTS {
        type Raw = (String, Option<String>, i64, f32, f32, f32, i64);
        let label = format!("geometry of {what}s");
        let found = match rows::<Raw>(conn, sql, &label, &mut r.skipped).await {
            Ok(found) => found,
            Err(e) => {
                r.skipped.push(format!("{label}: {e}"));
                continue;
            }
        };
        for (id, zone, version, x, y, z, airborne) in found {
            let zone = zone.unwrap_or_default();
            if [x, y, z].iter().any(|v| v.abs() >= KEEP) {
                continue;
            }
            // the zone row of the version, else version 0 (zone_with_fallback)
            let short = zone.to_ascii_lowercase();
            let Some(file) = file_of
                .get(&(short.clone(), version))
                .or_else(|| file_of.get(&(short, 0)))
            else {
                continue; // an unknown zone is a finding of its own
            };
            by_map.entry(file.clone()).or_default().push(Point {
                table,
                id,
                zone,
                what,
                at: (x, y, z),
                airborne: airborne != 0,
            });
        }
    }

    let mut without = 0usize;
    for (file, points) in by_map {
        let map = match Map::load_map_file(maps, &file) {
            Ok(m) => m,
            Err(e) => {
                let path = maps.join("base").join(format!("{file}.map"));
                if path.exists() {
                    r.skipped.push(format!("geometry of {file}: {e}"));
                } else {
                    without += 1;
                }
                continue;
            }
        };
        let water = WaterMap::load_water_map_file(maps, &file).ok();
        let total = points.len();
        let mut found: Vec<(&'static str, String, Point)> = Vec::new();
        let mut off = 0usize;
        let others: Vec<_> = points
            .iter()
            .map(|p| {
                let (table, owner) = p.owner();
                (p.at.0, p.at.1, p.at.2, table, owner)
            })
            .collect();
        for p in points {
            let (x, y, z) = p.at;
            // swimmers and boats have no floor to stand on
            if water.as_ref().is_some_and(|w| {
                [0.0, -5.0]
                    .iter()
                    .any(|dz| w.in_liquid(&Vec3::new(x, y, z + dz)))
            }) {
                continue;
            }
            if let Some((check, why)) = judge(&map, x, y, z, p.airborne) {
                if check == "geo-high" && supported(&p, &others) {
                    continue;
                }
                off += usize::from(check != "geo-high");
                let why = format!("{} at {x:.0}, {y:.0}, {z:.0} is {why}", p.what);
                found.push((check, why, p));
            }
        }
        if off >= BAD_MAP_POINTS && off as f32 > total as f32 * BAD_MAP_SHARE {
            let why = format!(
                "{off} of {total} points are under or outside its geometry: the map is incomplete or does not match the zone"
            );
            let zone = found[0].2.zone.clone();
            r.add(W, "geo-map", "zone", file, zone, why);
            continue;
        }
        for (check, why, p) in per_grid(found) {
            r.add(W, check, p.table, p.id, p.zone, why);
        }
    }
    if without > 0 {
        eprintln!(
            "content-audit: {without} zones have no map file in {}",
            maps.display()
        );
    }
}

/// Every check against `conn`'s database, and the geometry checks when `maps` (the folder that
/// holds `base/<zone>.map`) is given.
pub async fn audit(conn: &mut Conn, maps: Option<&Path>) -> Report {
    let mut r = Report::default();
    for c in CHECKS {
        run_check(conn, c, &mut r).await;
    }
    task_items(conn, &mut r).await;
    match maps {
        Some(m) => geometry(conn, m, &mut r).await,
        None => r.skipped.push("geometry: no maps folder".into()),
    }
    r
}

/// A CSV field (RFC 4180). A value a spreadsheet would read as a formula gets a `'` before it.
fn csv_field(v: &str) -> String {
    let guard = if v.starts_with(['=', '+', '@']) {
        "'"
    } else {
        ""
    };
    if v.contains([',', '"', '\n', '\r']) || !guard.is_empty() {
        format!("\"{guard}{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

pub fn csv(r: &Report) -> String {
    let mut out = String::from("severity,check,table,id,zone,why\n");
    for f in &r.findings {
        let row = [f.severity.name(), f.check, f.table, &f.id, &f.zone, &f.why];
        out.push_str(&row.map(csv_field).join(","));
        out.push('\n');
    }
    out
}

pub fn json(r: &Report) -> String {
    let findings: Vec<serde_json::Value> = r
        .findings
        .iter()
        .map(|f| {
            serde_json::json!({
                "severity": f.severity.name(), "check": f.check, "table": f.table,
                "id": f.id, "zone": f.zone, "why": f.why,
            })
        })
        .collect();
    let v = serde_json::json!({ "findings": findings, "summary": r.counts, "skipped": r.skipped });
    format!("{v}\n")
}

/// One line per finding; a line break or tab inside a name must not split it.
pub fn text(r: &Report) -> String {
    let mut out = String::new();
    for f in &r.findings {
        let zone = if f.zone.is_empty() { "-" } else { &f.zone };
        let line = format!(
            "{} {} {} {} {zone} {}",
            f.severity.name(),
            f.check,
            f.table,
            f.id,
            f.why
        );
        out.extend(line.chars().map(|c| if c.is_control() { ' ' } else { c }));
        out.push('\n');
    }
    out
}

pub fn summary(r: &Report) -> String {
    let mut out = String::new();
    for (check, n) in &r.counts {
        out.push_str(&format!("{n:>8}  {check}\n"));
    }
    let errors = r.findings.iter().filter(|f| f.severity == E).count();
    out.push_str(&format!(
        "{errors:>8}  errors\n{:>8}  warnings\n",
        r.findings.len() - errors
    ));
    for s in &r.skipped {
        out.push_str(&format!("skipped: {s}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_stays_one_line_per_finding_and_csv_quotes() {
        let mut r = Report::default();
        r.add(E, "c", "t", "1".into(), String::new(), "a, \"b\"\nc".into());
        r.add(W, "c", "t", "2".into(), "qa".into(), "=1+1".into());
        assert_eq!(
            text(&r),
            "error c t 1 - a, \"b\" c\nwarning c t 2 qa =1+1\n"
        );
        assert_eq!(
            csv(&r),
            "severity,check,table,id,zone,why\nerror,c,t,1,,\"a, \"\"b\"\"\nc\"\nwarning,c,t,2,qa,\"'=1+1\"\n"
        );
        let j: serde_json::Value = serde_json::from_str(&json(&r)).unwrap();
        assert_eq!(j["findings"][0]["why"], "a, \"b\"\nc");
        assert_eq!(j["summary"]["c"], 2);
    }

    #[test]
    fn task_lists_give_their_item_ids() {
        assert_eq!(list_ids("5|6,2|x|0|").collect::<Vec<_>>(), [5, 6]);
    }
}
