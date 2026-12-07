//! zone/spawngroup.cpp: spawn entries, spawn groups, the group's NPC pick (SpawnGroup::GetNPCType)
//! and ZoneDatabase::LoadSpawnGroups / LoadSpawnGroupsByID.

use std::collections::BTreeMap;

use crate::db::{Db, cell};
use crate::random::ZoneRandom;
use crate::strings::{to_float, to_int};
use crate::structs::emu::TimeOfDay_Struct;
use crate::{eqtime, log};

/// SpawnEntry
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnEntry {
    pub npc_type: u32,
    pub chance: i32,
    pub min_time: u8,
    pub max_time: u8,
    pub condition_value_filter: u16,
    /// npc_types.spawn_limit, cached
    pub npc_spawn_limit: u8,
}

/// SpawnGroup
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnGroup {
    pub id: u32,
    pub name: String,
    pub wp_spawns: bool,
    pub roamdist: f32,
    /// max_x, min_x, max_y, min_y
    pub roambox: [f32; 4],
    pub min_delay: i32,
    pub delay: i32,
    pub despawn: i32,
    pub despawn_timer: u32,
    pub entries: Vec<SpawnEntry>,
    pub group_spawn_limit: u8,
}

/// EntityList::npc_limit_list: entity id -> (spawngroup id, npc type id).
pub type LimitList = BTreeMap<u16, (u32, u32)>;

/// EntityList::LimitCheckType: true while fewer than `count` NPCs of the type are up.
pub fn limit_check_type(l: &LimitList, npc_type: u32, count: i32) -> bool {
    limit_check(l.values().map(|v| v.1), npc_type, count)
}

/// EntityList::LimitCheckGroup
pub fn limit_check_group(l: &LimitList, spawngroup_id: u32, count: i32) -> bool {
    limit_check(l.values().map(|v| v.0), spawngroup_id, count)
}

fn limit_check(ids: impl Iterator<Item = u32>, want: u32, mut count: i32) -> bool {
    if count < 1 {
        return true;
    }
    for id in ids {
        if id == want {
            count -= 1;
            if count == 0 {
                return false;
            }
        }
    }
    true
}

impl SpawnGroup {
    /// SpawnGroup::GetNPCType(condition_value_filter). `tod` is the zone's current EQ time
    /// (a zeroed struct when the zone has no time, as the C++'s failed GetCurrentEQTimeOfDay).
    pub fn get_npc_type(
        &self,
        in_filter: u16,
        limits: &LimitList,
        tod: &TimeOfDay_Struct,
        rng: &mut dyn ZoneRandom,
    ) -> u32 {
        if !limit_check_group(limits, self.id, self.group_spawn_limit as i32) {
            return 0;
        }
        let mut totalchance = 0i32;
        let mut possible: Vec<&SpawnEntry> = vec![];
        for se in &self.entries {
            if !limit_check_type(limits, se.npc_type, se.npc_spawn_limit as i32) {
                continue;
            }
            if se.min_time != 0
                && se.max_time != 0
                && se.min_time <= 24
                && se.max_time <= 24
                && !eqtime::is_inbetween_time(tod, se.min_time, se.max_time)
            {
                continue;
            }
            if se.condition_value_filter != in_filter {
                continue;
            }
            totalchance = totalchance.wrapping_add(se.chance);
            possible.push(se);
        }
        if totalchance == 0 {
            return 0;
        }
        let mut roll = rng.int(0, totalchance - 1);
        for se in possible {
            if roll < se.chance {
                return se.npc_type;
            }
            roll -= se.chance;
        }
        0
    }
}

/// SpawnGroupList (a std::map by id).
pub type SpawnGroupList = BTreeMap<u32, SpawnGroup>;

/// The spawngroup columns both loads read, from row[1].
fn group_from_row(r: &[Option<Vec<u8>>]) -> SpawnGroup {
    let s = |i| cell(r, i).unwrap_or_default();
    let i = |n| to_int(&s(n));
    let f = |n| to_float(&s(n));
    // strn0cpy(name_, name, 120)
    let mut name = s(1);
    if let Some((k, _)) = name.char_indices().nth(119) {
        name.truncate(k);
    }
    SpawnGroup {
        id: i(0) as u32,
        name,
        group_spawn_limit: i(2) as u8,
        roamdist: f(3),
        roambox: [f(4), f(5), f(6), f(7)],
        delay: i(8),
        despawn: i(9),
        despawn_timer: i(10) as u32,
        min_delay: i(11),
        wp_spawns: i(12) != 0,
        entries: vec![],
    }
}

fn entry_from_row(r: &[Option<Vec<u8>>]) -> SpawnEntry {
    let s = |i| cell(r, i).unwrap_or_default();
    let i = |n| to_int(&s(n));
    SpawnEntry {
        npc_type: i(1) as u32,
        chance: i(2),
        condition_value_filter: i(3) as u16,
        // (row[4] ? Strings::ToInt(row[4]) : 0)
        npc_spawn_limit: cell(r, 4).map_or(0, |v| to_int(&v)) as u8,
        min_time: i(5) as u8,
        max_time: i(6) as u8,
    }
}

/// A table in FROM: the C++ name, or `<scratch name> <C++ name>` (an alias) in tests, so the
/// column references (and the content filter's `spawnentry.`) read as in the C++.
fn from(t: &dyn Fn(&str) -> String, name: &str) -> String {
    let real = t(name);
    if real == name {
        real
    } else {
        format!("{real} {name}")
    }
}

/// The two queries of ZoneDatabase::LoadSpawnGroups, as the C++ formats them (`t` names the tables).
pub fn load_spawn_groups_sql(
    t: &dyn Fn(&str) -> String,
    zone_name: &str,
    version: u16,
    crit: &str,
    crit_spawnentry: &str,
) -> (String, String) {
    let (s2, sg, se, nt) = (
        from(t, "spawn2"),
        from(t, "spawngroup"),
        from(t, "spawnentry"),
        from(t, "npc_types"),
    );
    // the C++ pastes the zone name as it is (it comes from the zone table); here it is escaped, which
    // leaves every real short name unchanged
    let zone_name = &eq_db_repos::escape(zone_name);
    let groups = format!(
        "SELECT DISTINCT(spawngroupID), spawngroup.name, spawngroup.spawn_limit, spawngroup.dist, spawngroup.max_x, spawngroup.min_x, spawngroup.max_y, spawngroup.min_y, spawngroup.delay, spawngroup.despawn, spawngroup.despawn_timer, spawngroup.mindelay, spawngroup.wp_spawns FROM {s2}, {sg} WHERE spawn2.spawngroupID = spawngroup.ID AND (spawn2.version = {version} OR version = -1) AND zone = '{zone_name}' {crit}"
    );
    let entries = format!(
        "SELECT DISTINCT spawnentry.spawngroupID, npcid, chance, condition_value_filter, npc_types.spawn_limit AS sl, min_time, max_time FROM {se}, {s2}, {nt} WHERE spawnentry.npcID = npc_types.id AND spawnentry.spawngroupID = spawn2.spawngroupID AND zone = '{zone_name}' {crit_spawnentry}"
    );
    (groups, entries)
}

/// The two queries of ZoneDatabase::LoadSpawnGroupsByID.
pub fn load_spawn_groups_by_id_sql(t: &dyn Fn(&str) -> String, id: i32) -> (String, String) {
    let (sg, se) = (from(t, "spawngroup"), from(t, "spawnentry"));
    (
        format!(
            "SELECT DISTINCT (spawngroup.id), spawngroup.name, spawngroup.spawn_limit, spawngroup.dist, spawngroup.max_x, spawngroup.min_x, spawngroup.max_y, spawngroup.min_y, spawngroup.delay, spawngroup.despawn, spawngroup.despawn_timer, spawngroup.mindelay, spawngroup.wp_spawns FROM {sg} WHERE spawngroup.ID = '{id}'"
        ),
        format!(
            "SELECT DISTINCT (spawnentry.spawngroupID), spawnentry.npcid, spawnentry.chance, spawnentry.condition_value_filter, spawngroup.spawn_limit, spawnentry.min_time, spawnentry.max_time FROM {se}, {sg} WHERE spawnentry.spawngroupID = '{id}' AND spawngroup.spawn_limit = '0' ORDER BY chance"
        ),
    )
}

/// Rows of both queries into `list` (AddSpawnGroup replaces; entries of unknown groups are skipped).
pub fn add_rows(
    list: &mut SpawnGroupList,
    groups: &[Vec<Option<Vec<u8>>>],
    entries: &[Vec<Option<Vec<u8>>>],
) {
    for r in groups {
        let g = group_from_row(r);
        list.insert(g.id, g);
    }
    for r in entries {
        let gid = cell(r, 0).map_or(0, |v| to_int(&v)) as u32;
        let e = entry_from_row(r);
        if let Some(g) = list.get_mut(&gid) {
            g.entries.push(e);
        }
    }
}

impl Db {
    /// ZoneDatabase::LoadSpawnGroups. False when a query fails (nothing more is loaded).
    pub async fn load_spawn_groups(
        &self,
        zone_name: &str,
        version: u16,
        crit: &str,
        crit_spawnentry: &str,
        list: &mut SpawnGroupList,
    ) -> bool {
        let t = |n: &str| self.t(n);
        let (q1, q2) = load_spawn_groups_sql(&t, zone_name, version, crit, crit_spawnentry);
        let Some(g) = self.raw_ok(&q1).await else {
            return false;
        };
        add_rows(list, &g, &[]);
        log!(Info, "Loaded [{}] spawn group(s)", g.len());
        let Some(e) = self.raw_ok(&q2).await else {
            return false;
        };
        add_rows(list, &[], &e);
        log!(Info, "Loaded [{}] spawn entries", e.len());
        true
    }

    /// ZoneDatabase::LoadSpawnGroupsByID
    pub async fn load_spawn_groups_by_id(&self, id: i32, list: &mut SpawnGroupList) -> bool {
        let t = |n: &str| self.t(n);
        let (q1, q2) = load_spawn_groups_by_id_sql(&t, id);
        let Some(g) = self.raw_ok(&q1).await else {
            return false;
        };
        add_rows(list, &g, &[]);
        let Some(e) = self.raw_ok(&q2).await else {
            return false;
        };
        add_rows(list, &[], &e);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Scripted;

    fn entry(npc: u32, chance: i32) -> SpawnEntry {
        SpawnEntry {
            npc_type: npc,
            chance,
            min_time: 0,
            max_time: 0,
            condition_value_filter: 1,
            npc_spawn_limit: 0,
        }
    }

    fn group(entries: Vec<SpawnEntry>) -> SpawnGroup {
        SpawnGroup {
            id: 7,
            name: "g".into(),
            wp_spawns: false,
            roamdist: 0.0,
            roambox: [0.0; 4],
            min_delay: 15000,
            delay: 45000,
            despawn: 0,
            despawn_timer: 100,
            entries,
            group_spawn_limit: 0,
        }
    }

    #[test]
    fn roll_walks_the_entries_in_order() {
        let g = group(vec![entry(10, 30), entry(11, 0), entry(12, 70)]);
        let tod: TimeOfDay_Struct = crate::pod::zeroed();
        let l = LimitList::new();
        for (roll, want) in [(0, 10), (29, 10), (30, 12), (99, 12)] {
            let mut r = Scripted::new(&[roll as f64]);
            assert_eq!(g.get_npc_type(1, &l, &tod, &mut r), want);
            assert_eq!(r.calls, vec![("int", 0.0, 99.0, roll as f64)]);
        }
        // the filter must match exactly; no candidates = no roll
        let mut r = Scripted::new(&[]);
        assert_eq!(g.get_npc_type(2, &l, &tod, &mut r), 0);
        assert!(r.calls.is_empty());
    }

    #[test]
    fn limits_and_time_windows() {
        let mut g = group(vec![entry(10, 50), entry(12, 50)]);
        g.entries[0].npc_spawn_limit = 1;
        let tod: TimeOfDay_Struct = crate::pod::zeroed();
        let mut l = LimitList::new();
        l.insert(100, (99, 10));
        let mut r = Scripted::new(&[0.0]);
        // type 10 is at its limit: only 12 is left (roll range 0..49)
        assert_eq!(g.get_npc_type(1, &l, &tod, &mut r), 12);
        assert_eq!(r.calls[0].2, 49.0);
        g.group_spawn_limit = 1;
        l.insert(101, (7, 12));
        assert_eq!(g.get_npc_type(1, &l, &tod, &mut Scripted::new(&[0.0])), 0);
        // min/max time: hour 0 (no zone time) is outside 1..5
        g.group_spawn_limit = 0;
        l.clear();
        g.entries[1].min_time = 1;
        g.entries[1].max_time = 5;
        let mut r = Scripted::new(&[0.0]);
        assert_eq!(g.get_npc_type(1, &l, &tod, &mut r), 10);
        assert_eq!(r.calls[0].2, 49.0);
    }

    #[test]
    fn rows_parse_like_strings_to_int() {
        let b = |s: &str| Some(s.as_bytes().to_vec());
        let mut l = SpawnGroupList::new();
        let g = vec![vec![
            b("5"),
            b("grp"),
            b("2"),
            b("10.5"),
            b("1"),
            b("-1"),
            b("2"),
            b("-2"),
            b("45000"),
            b("1"),
            b("100"),
            b("15000"),
            b("1"),
        ]];
        let e = vec![
            vec![b("5"), b("77"), b("100"), b("0"), None, b("0"), b("0")],
            vec![b("9"), b("78"), b("100"), b("0"), b("3"), b("0"), b("0")],
        ];
        add_rows(&mut l, &g, &e);
        let g = &l[&5];
        assert_eq!(
            (
                g.group_spawn_limit,
                g.roamdist,
                g.roambox,
                g.despawn,
                g.wp_spawns
            ),
            (2, 10.5, [1.0, -1.0, 2.0, -2.0], 1, true)
        );
        assert_eq!(
            g.entries.len(),
            1,
            "the entry of unknown group 9 is skipped"
        );
        assert_eq!(
            (g.entries[0].npc_type, g.entries[0].npc_spawn_limit),
            (77, 0)
        );
    }

    #[test]
    fn a_hostile_zone_name_stays_inside_its_quotes() {
        let t = |n: &str| n.to_string();
        let (q1, q2) = load_spawn_groups_sql(&t, "x'; DROP TABLE npc_types; -- \\'", 0, "", "");
        for q in [q1, q2] {
            assert!(
                q.contains("zone = 'x\\'; DROP TABLE npc_types; -- \\\\\\''"),
                "{q}"
            );
        }
    }
}
