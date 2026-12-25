//! PlayerEventLogs as QueryServ runs it (common/events/player_event_logs.cpp): settings, the batch queue,
//! ETL routing and retention truncation. Functions return SQL; the caller runs it.

use crate::etl::{self, Row, TABLES};
use crate::sql::{Stmt, Tables, f, many, n, q, ts};
use crate::wire::Reader;
use std::collections::{BTreeMap, HashMap};

/// PlayerEvent::EventName; the index is the event type id. MAX = len.
pub const EVENT_NAMES: [&str; 59] = [
    "None",
    "GM Command",
    "Zoning",
    "AA Gain",
    "AA Purchase",
    "Forage Success",
    "Forage Failure",
    "Fish Success",
    "Fish Failure",
    "Item Destroy",
    "Went Online",
    "Went Offline",
    "Level Gain",
    "Level Loss",
    "Loot Item",
    "Merchant Purchase",
    "Merchant Sell",
    "Group Join (Unimplemented)",
    "Group Leave (Unimplemented)",
    "Raid Join (Unimplemented)",
    "Raid Leave (Unimplemented)",
    "Groundspawn Pickup",
    "NPC Handin",
    "Skill Up",
    "Task Accept",
    "Task Update",
    "Task Complete",
    "Trade",
    "Given Item (Unimplemented)",
    "Say",
    "Rez Accepted",
    "Death",
    "Combine Failure",
    "Combine Success",
    "Dropped Item",
    "Split Money",
    "DZ Join (Unimplemented)",
    "DZ Leave (Unimplemented)",
    "Trader Purchase",
    "Trader Sell",
    "Bandolier Create (Unimplemented)",
    "Bandolier Swap (Unimplemented)",
    "Discover Item",
    "Possible Hack",
    "Killed NPC",
    "Killed Named NPC",
    "Killed Raid NPC",
    "Item Creation",
    "Guild Tribute Donate Item",
    "Guild Tribute Donate Platinum",
    "Parcel Item Sent",
    "Parcel Item Retrieved",
    "Parcel Prune Routine",
    "Barter Transaction",
    "Player Speech",
    "Evolve Item Update",
    "Guild Bank Item Deposit",
    "Guild Bank Item Withdrawal",
    "Guild Bank Move From Deposit Area to Bank Area",
];
pub const MAX: usize = EVENT_NAMES.len();

/// SetSettingsDefaults: the event types that start disabled.
const DISABLED_BY_DEFAULT: [usize; 16] =
    [5, 6, 7, 8, 10, 11, 17, 18, 19, 20, 23, 29, 40, 41, 44, 54];
const RETENTION_DAYS_DEFAULT: i32 = 7;
const SETTINGS_COLS: [&str; 6] = [
    "id",
    "event_name",
    "event_enabled",
    "retention_days",
    "discord_webhook_id",
    "etl_enabled",
];
const LOG_COLS: [&str; 14] = [
    "id",
    "account_id",
    "character_id",
    "zone_id",
    "instance_id",
    "x",
    "y",
    "z",
    "heading",
    "event_type_id",
    "event_type_name",
    "event_data",
    "etl_table_id",
    "created_at",
];

/// PlayerEventLogSettingsRepository::PlayerEventLogSettings
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub id: i64,
    pub event_name: Vec<u8>,
    pub event_enabled: i8,
    pub retention_days: i32,
    pub discord_webhook_id: i32,
    pub etl_enabled: u8,
}

/// PlayerEventLogsRepository::PlayerEventLogs
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventLog {
    pub id: i64,
    pub account_id: i64,
    pub character_id: i64,
    pub zone_id: i32,
    pub instance_id: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub event_type_id: i32,
    pub event_type_name: Vec<u8>,
    pub event_data: Vec<u8>,
    pub etl_table_id: i64,
    pub created_at: i64,
}

/// ServerOP_PlayerEvent: ServerSendPlayerEvent_Struct { uint32 cereal_size; char cereal_data[] } holding a
/// cereal BinaryArchive of PlayerEventContainer { PlayerEvent player_event; PlayerEventLogs player_event_log }.
pub fn decode_player_event(p: &[u8]) -> Option<EventLog> {
    decode_container(p).map(|(_, e)| e)
}

/// The whole PlayerEventContainer: the PlayerEvent half (names, guild, zone) and the log row.
pub fn decode_container(p: &[u8]) -> Option<(Ctx, EventLog)> {
    let size = Reader::new(p).u32()? as usize;
    let mut r = Reader::new(p.get(4..4usize.checked_add(size)?)?);
    r.i64()?; // account_id
    let account_name = r.cereal_str()?;
    r.i64()?; // character_id
    let character_name = r.cereal_str()?;
    let guild_id = r.i64()?;
    let guild_name = r.cereal_str()?;
    r.i32()?; // zone_id
    let zone_short_name = r.cereal_str()?;
    let zone_long_name = r.cereal_str()?;
    r.i32()?; // instance_id
    r.take(16)?; // x y z heading
    let x = Ctx {
        account_name,
        character_name,
        guild_id,
        guild_name,
        zone_short_name,
        zone_long_name,
    };
    let e = EventLog {
        id: r.i64()?,
        account_id: r.i64()?,
        character_id: r.i64()?,
        zone_id: r.i32()?,
        instance_id: r.i32()?,
        x: r.f32()?,
        y: r.f32()?,
        z: r.f32()?,
        heading: r.f32()?,
        event_type_id: r.i32()?,
        event_type_name: r.cereal_str()?,
        event_data: r.cereal_str()?,
        etl_table_id: r.i64()?,
        created_at: r.i64()?, // time_t
    };
    Some((x, e))
}

fn put_str(b: &mut Vec<u8>, s: &[u8]) {
    b.extend((s.len() as u64).to_le_bytes());
    b.extend_from_slice(s);
}

/// ZoneServer::SendPlayerEventLogSettings payload: uint32 size + cereal vector<PlayerEventLogSettings>.
pub fn settings_packet(settings: &[Setting]) -> Vec<u8> {
    let mut c = (settings.len() as u64).to_le_bytes().to_vec();
    for s in settings {
        c.extend(s.id.to_le_bytes());
        put_str(&mut c, &s.event_name);
        c.extend(s.event_enabled.to_le_bytes());
        c.extend(s.retention_days.to_le_bytes());
        c.extend(s.discord_webhook_id.to_le_bytes());
        c.push(s.etl_enabled);
    }
    [(c.len() as u32).to_le_bytes().to_vec(), c].concat()
}

/// QueryServ::HandleMessage ServerOP_SendPlayerEventSettings: uint32 size + cereal vector<PlayerEventLogSettings>
/// (the size must match the packet, as in zone/queryserv.cpp).
pub fn decode_settings(p: &[u8]) -> Option<Vec<Setting>> {
    let mut r = Reader::new(p);
    let size = r.u32()? as usize;
    if p.len() != 4usize.checked_add(size)? {
        return None;
    }
    let count = r.i64()? as usize;
    let mut v = vec![];
    for _ in 0..count.min(size) {
        v.push(Setting {
            id: r.i64()?,
            event_name: r.cereal_str()?,
            event_enabled: r.take(1)?[0] as i8,
            retention_days: r.i32()?,
            discord_webhook_id: r.i32()?,
            etl_enabled: r.take(1)?[0],
        });
    }
    Some(v)
}

/// Rules read by PlayerEventLogs (common/ruletypes.h defaults).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    pub qs_process: bool,
    pub batch_interval_secs: i32,
    pub chunk_size: i32,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            qs_process: false,
            batch_interval_secs: 5,
            chunk_size: 10000,
        }
    }
}

pub struct PlayerEvents {
    pub settings: Vec<Setting>,
    pub queue: Vec<EventLog>,
    /// LoadEtlIds: event type -> next ETL row id. Empty unless Logging:PlayerEventsQSProcess is on.
    pub etl_next: HashMap<i32, i64>,
}

impl Default for PlayerEvents {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerEvents {
    /// Init's in-memory defaults (before the database rows are applied).
    pub fn new() -> Self {
        let mut settings = vec![Setting::default(); MAX];
        for (i, s) in settings.iter_mut().enumerate().skip(1) {
            s.id = i as i64;
            s.event_name = EVENT_NAMES[i].into();
            s.event_enabled = !DISABLED_BY_DEFAULT.contains(&i) as i8;
            s.retention_days = RETENTION_DAYS_DEFAULT;
        }
        PlayerEvents {
            settings,
            queue: vec![],
            etl_next: HashMap::new(),
        }
    }

    /// Init / ReloadSettings: database rows replace the in-memory ones (out-of-range ids are skipped).
    pub fn apply(&mut self, rows: &[Setting]) {
        for e in rows {
            if let Some(s) = usize::try_from(e.id)
                .ok()
                .and_then(|i| self.settings.get_mut(i))
            {
                *s = e.clone();
            }
        }
    }

    /// Init: drop deprecated/unimplemented rows that exist, REPLACE the implemented ones that are missing.
    pub fn init_sync(&self, db_ids: &[i64], t: Tables) -> Vec<Stmt> {
        let table = t.name("player_event_log_settings");
        let mut out = vec![];
        let mut missing = vec![];
        for (i, name) in EVENT_NAMES.iter().enumerate().skip(1) {
            let in_db = db_ids.contains(&(i as i64));
            let deprecated = name.contains("Deprecated");
            let implemented = !name.contains("Unimplemented");
            // C++ issues the delete once per matching condition
            for _ in 0..(deprecated && in_db) as usize + (!implemented && in_db) as usize {
                out.push(format!("DELETE FROM {table} WHERE id = {i}").into_bytes());
            }
            if !in_db && implemented && !deprecated {
                let s = &self.settings[i];
                missing.push(vec![
                    n(i),
                    q(name.as_bytes()),
                    n(s.event_enabled),
                    n(s.retention_days),
                    n(0),
                    n(0),
                ]);
            }
        }
        if !missing.is_empty() {
            out.push(many("REPLACE", &table, &SETTINGS_COLS, &missing));
        }
        out
    }

    pub fn settings_select(t: Tables) -> String {
        format!(
            "SELECT {} FROM {}",
            SETTINGS_COLS.join(", "),
            t.name("player_event_log_settings")
        )
    }

    /// LoadEtlIds: (event type, table) pairs whose next AUTO_INCREMENT must be read.
    pub fn etl_tables(t: Tables) -> Vec<(i32, String)> {
        etl::EVENT_TABLE
            .iter()
            .map(|&(e, i)| (e, t.name(TABLES[i].0)))
            .collect()
    }

    /// Process(): flush when the batch timer fired or the queue reached the chunk size.
    pub fn due(&self, timer_fired: bool, rules: &Rules) -> bool {
        timer_fired || self.queue.len() >= rules.chunk_size.max(0) as usize
    }

    /// ProcessBatchQueue: the player_event_logs insert, then the non-empty ETL inserts in C++ order.
    pub fn process_batch(&mut self, t: Tables) -> Vec<Stmt> {
        if self.queue.is_empty() {
            return vec![];
        }
        let mut etl_rows: [Vec<Row>; 12] = Default::default();
        for r in &mut self.queue {
            let etl_on = usize::try_from(r.event_type_id)
                .ok()
                .and_then(|i| self.settings.get(i))
                .is_some_and(|s| s.etl_enabled != 0);
            if etl_on {
                let log = etl::Log {
                    event_type_id: r.event_type_id,
                    event_data: &r.event_data,
                    created_at: r.created_at,
                    etl_table_id: &mut r.etl_table_id,
                };
                if !etl::route(log, &mut self.etl_next, &mut etl_rows) {
                    crate::log!("Non-Implemented ETL routing [{}]", r.event_type_id);
                }
            }
        }
        let rows: Vec<Row> = self
            .queue
            .iter()
            .map(|e| {
                vec![
                    n(e.id),
                    n(e.account_id),
                    n(e.character_id),
                    n(e.zone_id),
                    n(e.instance_id),
                    f(e.x),
                    f(e.y),
                    f(e.z),
                    f(e.heading),
                    n(e.event_type_id),
                    q(&e.event_type_name),
                    q(&e.event_data),
                    n(e.etl_table_id),
                    ts(e.created_at),
                ]
            })
            .collect();
        let mut out = vec![many(
            "INSERT",
            &t.name("player_event_logs"),
            &LOG_COLS,
            &rows,
        )];
        for (i, r) in etl_rows.iter().enumerate() {
            if !r.is_empty() {
                out.push(many("INSERT", &t.name(TABLES[i].0), TABLES[i].1, r));
            }
        }
        self.queue.clear();
        out
    }

    /// ProcessRetentionTruncation
    pub fn retention(&self, t: Tables) -> Vec<Stmt> {
        let mut groups: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
        for (i, s) in self.settings.iter().enumerate().skip(1) {
            if s.retention_days > 0 {
                groups.entry(s.retention_days).or_default().push(i);
            }
        }
        let mut out = vec![];
        for (days, types) in groups {
            let cond = format!(
                "created_at < ({sql_now} - INTERVAL {days} DAY)",
                sql_now = eq_clock::sql_now()
            );
            for &i in &types {
                if self.settings[i].etl_enabled == 0 {
                    continue;
                }
                let Some(&(_, ti)) = etl::EVENT_TABLE
                    .iter()
                    .find(|(e, _)| *e as i64 == self.settings[i].id)
                else {
                    crate::log!("Non-Implemented ETL Event Type [{}]", self.settings[i].id);
                    continue;
                };
                out.push(format!("DELETE FROM {} WHERE {cond}", t.name(TABLES[ti].0)).into_bytes());
                // C++ also prunes the entries tables by created_at (npc_handin_entries has no such column, so it errors)
                if ti == 3 || ti == 5 {
                    out.push(
                        format!("DELETE FROM {} WHERE {cond}", t.name(TABLES[ti + 1].0))
                            .into_bytes(),
                    );
                }
            }
            let ids: Vec<String> = types.iter().map(|i| i.to_string()).collect();
            out.push(
                format!(
                    "DELETE FROM {} WHERE event_type_id IN ({}) AND {cond}",
                    t.name("player_event_logs"),
                    ids.join(", ")
                )
                .into_bytes(),
            );
        }
        out
    }
}

/// The PlayerEvent fields a zone fills in (Client::GetPlayerEvent) that player_event_logs does not keep.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub account_name: Vec<u8>,
    pub character_name: Vec<u8>,
    pub guild_id: i64,
    pub guild_name: Vec<u8>,
    pub zone_short_name: Vec<u8>,
    pub zone_long_name: Vec<u8>,
}

/// ServerOP_PlayerEvent payload (PlayerEventLogs::BuildPlayerEventPacket): uint32 size + the cereal
/// BinaryArchive of PlayerEventContainer.
pub fn encode_container(x: &Ctx, e: &EventLog) -> Vec<u8> {
    let mut c = vec![];
    c.extend(e.account_id.to_le_bytes());
    put_str(&mut c, &x.account_name);
    c.extend(e.character_id.to_le_bytes());
    put_str(&mut c, &x.character_name);
    c.extend(x.guild_id.to_le_bytes());
    put_str(&mut c, &x.guild_name);
    c.extend(e.zone_id.to_le_bytes());
    put_str(&mut c, &x.zone_short_name);
    put_str(&mut c, &x.zone_long_name);
    c.extend(e.instance_id.to_le_bytes());
    for v in [e.x, e.y, e.z, e.heading] {
        c.extend(v.to_le_bytes());
    }
    c.extend(e.id.to_le_bytes());
    c.extend(e.account_id.to_le_bytes());
    c.extend(e.character_id.to_le_bytes());
    c.extend(e.zone_id.to_le_bytes());
    c.extend(e.instance_id.to_le_bytes());
    for v in [e.x, e.y, e.z, e.heading] {
        c.extend(v.to_le_bytes());
    }
    c.extend(e.event_type_id.to_le_bytes());
    put_str(&mut c, &e.event_type_name);
    put_str(&mut c, &e.event_data);
    c.extend(e.etl_table_id.to_le_bytes());
    c.extend(e.created_at.to_le_bytes());
    [(c.len() as u32).to_le_bytes().to_vec(), c].concat()
}

#[cfg(test)]
pub fn encode_player_event(e: &EventLog) -> Vec<u8> {
    let x = Ctx {
        account_name: b"acct".into(),
        character_name: b"Tester".into(),
        zone_short_name: b"qeynos".into(),
        zone_long_name: b"South Qeynos".into(),
        ..Default::default()
    };
    encode_container(&x, e)
}

#[cfg(test)]
pub fn sample_event(t: i32, data: &str) -> EventLog {
    EventLog {
        account_id: 5,
        character_id: 6,
        zone_id: 1,
        x: 1.25,
        y: -2.5,
        z: 3.0,
        heading: 128.0,
        event_type_id: t,
        event_type_name: EVENT_NAMES[t as usize].into(),
        event_data: data.into(),
        created_at: 1700000000,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_defaults_match_cpp() {
        assert_eq!(MAX, 59); // PlayerEvent::MAX
        assert_eq!(EVENT_NAMES[etl::TRADE as usize], "Trade");
        assert_eq!(EVENT_NAMES[etl::SPEECH as usize], "Player Speech");
        assert_eq!(
            EVENT_NAMES[etl::KILLED_RAID_NPC as usize],
            "Killed Raid NPC"
        );
        let p = PlayerEvents::new();
        assert_eq!(p.settings[0], Setting::default());
        assert_eq!(
            (p.settings[1].event_enabled, p.settings[1].retention_days),
            (1, 7)
        );
        assert_eq!(p.settings[29].event_enabled, 0); // Say
        assert_eq!(p.settings[58].event_enabled, 1); // not in SetSettingsDefaults, stays 1
    }

    #[test]
    fn player_event_layout() {
        let e = sample_event(etl::TRADE, "{}");
        let b = encode_player_event(&e);
        // PlayerEvent: 3 i64 + 5 strings (u64 len) + 2 i32 + 4 f32 = 88 + 28 bytes of text;
        // PlayerEventLogs: 3 i64 + 2 i32 + 4 f32 + i32 + 2 strings + 2 i64 = 84 + 5 + 2 bytes of text
        assert_eq!(b.len(), 4 + 88 + 28 + 84 + 5 + 2);
        assert_eq!(decode_player_event(&b), Some(e));
        for cut in 0..b.len() {
            assert!(decode_player_event(&b[..cut]).is_none());
        }
        let mut big = b.clone();
        big[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_player_event(&big).is_none());
    }

    #[test]
    fn settings_packet_layout() {
        let p = PlayerEvents::new();
        let b = settings_packet(&p.settings);
        let text: usize = EVENT_NAMES.iter().skip(1).map(|s| s.len()).sum();
        assert_eq!(b.len(), 4 + 8 + MAX * (8 + 8 + 1 + 4 + 4 + 1) + text);
        assert_eq!(&b[4..12], &(MAX as u64).to_le_bytes());
        // element 1: id 1, "GM Command", enabled 1, retention 7, webhook 0, etl 0
        let e1 = &b[12 + 26..];
        assert_eq!(&e1[..8], &1i64.to_le_bytes());
        assert_eq!(&e1[8..16], &10u64.to_le_bytes());
        assert_eq!(&e1[16..26], b"GM Command");
        assert_eq!(&e1[26..36], &[1, 7, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn settings_packet_round_trip() {
        let mut p = PlayerEvents::new();
        p.settings[14].discord_webhook_id = 3;
        p.settings[14].etl_enabled = 1;
        let b = settings_packet(&p.settings);
        assert_eq!(decode_settings(&b), Some(p.settings.clone()));
        assert!(decode_settings(&b[..b.len() - 1]).is_none());
    }

    #[test]
    fn init_sync_sql() {
        let mut p = PlayerEvents::new();
        let mut ids: Vec<i64> = (1..MAX as i64).filter(|&i| i != 3 && i != 29).collect();
        ids.push(99);
        p.apply(&[
            Setting {
                id: 99,
                ..Default::default()
            },
            Setting {
                id: -1,
                ..Default::default()
            },
        ]);
        let s: Vec<String> = p
            .init_sync(&ids, Tables::REAL)
            .into_iter()
            .map(|s| String::from_utf8(s).unwrap())
            .collect();
        assert_eq!(s.iter().filter(|s| s.starts_with("DELETE")).count(), 9);
        assert!(s.contains(&"DELETE FROM player_event_log_settings WHERE id = 17".to_string()));
        assert_eq!(
            s.last().unwrap(),
            "REPLACE INTO player_event_log_settings (id, event_name, event_enabled, retention_days, discord_webhook_id, etl_enabled)  VALUES (3,'AA Gain',1,7,0,0),(29,'Say',0,7,0,0)"
        );
    }

    #[test]
    fn batch_sql() {
        let mut p = PlayerEvents::new();
        p.settings[etl::TRADE as usize].etl_enabled = 1;
        p.etl_next.insert(etl::TRADE, 50);
        p.queue
            .push(sample_event(etl::TRADE, r#"{"character_1_id":1}"#));
        p.queue.push(sample_event(1, r##"{"message":"#zone"}"##));
        p.queue.push(EventLog {
            event_type_id: 9999,
            ..Default::default()
        }); // out of range: no ETL, no panic
        assert!(p.due(
            false,
            &Rules {
                chunk_size: 3,
                ..Default::default()
            }
        ));
        let s = p.process_batch(Tables::REAL);
        assert!(p.queue.is_empty());
        assert_eq!(s.len(), 2);
        assert_eq!(
            String::from_utf8(s[0].clone()).unwrap(),
            "INSERT INTO player_event_logs (id, account_id, character_id, zone_id, instance_id, x, y, z, heading, event_type_id, event_type_name, event_data, etl_table_id, created_at)  VALUES \
(0,5,6,1,0,1.250000,-2.500000,3.000000,128.000000,27,'Trade','{\\\"character_1_id\\\":1}',50,FROM_UNIXTIME(1700000000)),\
(0,5,6,1,0,1.250000,-2.500000,3.000000,128.000000,1,'GM Command','{\\\"message\\\":\\\"#zone\\\"}',0,FROM_UNIXTIME(1700000000)),\
(0,0,0,0,0,0.000000,0.000000,0.000000,0.000000,9999,'','',0,FROM_UNIXTIME(null))"
        );
        assert!(s[1].starts_with(b"INSERT INTO player_event_trade "));
        assert_eq!(p.etl_next[&etl::TRADE], 51);
        assert!(p.process_batch(Tables::REAL).is_empty());
    }

    #[test]
    fn retention_sql() {
        let mut p = PlayerEvents::new();
        for s in &mut p.settings {
            s.retention_days = 0;
        }
        p.settings[etl::TRADE as usize].retention_days = 90;
        p.settings[etl::TRADE as usize].etl_enabled = 1;
        p.settings[2].retention_days = 90;
        p.settings[1].retention_days = 7;
        let s: Vec<String> = p
            .retention(Tables::REAL)
            .into_iter()
            .map(|s| String::from_utf8(s).unwrap())
            .collect();
        assert_eq!(
            s,
            [
                "DELETE FROM player_event_logs WHERE event_type_id IN (1) AND created_at < (NOW() - INTERVAL 7 DAY)",
                "DELETE FROM player_event_trade WHERE created_at < (NOW() - INTERVAL 90 DAY)",
                "DELETE FROM player_event_trade_entries WHERE created_at < (NOW() - INTERVAL 90 DAY)",
                "DELETE FROM player_event_logs WHERE event_type_id IN (2, 27) AND created_at < (NOW() - INTERVAL 90 DAY)",
            ]
        );
    }
}
