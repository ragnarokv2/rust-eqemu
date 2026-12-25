//! world/adventure.cpp, world/adventure_manager.cpp, world/adventure_template.h and the ServerOP_Adventure*
//! cases of world/zoneserver.cpp - upstream 1d9cb5c.
//!
//! The manager keeps the active and finished adventures of the LDoN request flow: a leader's request is
//! answered with an adventure of the theme that fits the group (`CalculateAdventureRequestReply`), the
//! accepted one is created with an instance (`TryAdventureCreate`), the door click moves the group in,
//! kills count up, and the end time or the count finishes it (win, second place, loss) with the points and
//! the win/loss stats. Zone servers talk to it through the ServerOP_Adventure* packets.
//!
//! Differences: the leaderboards are sorted per request from the rows loaded every 180 s (the C++ sorts
//! the cached lists once per load); the win percentage comparator of the C++ overwrites the first
//! operand's value (an upstream bug that makes the order depend on the list order) and is written
//! here as the plain comparison of the two percentages. The manager's `Save` is disabled upstream and is
//! not ported (the state lives in memory, like upstream in practice).

use eq_clock::Instant;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use eq_db_repos::escape;
use eq_db_repos::ext::account_features::LDoNTheme;
use eq_db_repos::tables::adventure_stats::AdventureStats;
use eq_db_repos::tables::adventure_template::AdventureTemplate as TemplateRow;
use eq_db_repos::tables::adventure_template_entry::AdventureTemplateEntry;
use eq_db_repos::tables::character_corpses::CharacterCorpses;

use crate::cle::Status;
use crate::ops;
use crate::text::{cpy, cstr_at, eq_nocase};
use crate::timer::Timer;
use crate::world::World;
use crate::zones::emote_packet;

/// `AdventureStatus`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvStatus {
    WaitingForZoneIn,
    WaitingForPrimaryEndTime,
    WaitingForSecondaryEndTime,
    Finished,
}

/// `AdventureWinStatus`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinStatus {
    Win,
    SecondPlace,
    Lose,
}

/// `AdventureTemplate`
#[derive(Clone, Debug, Default)]
pub struct Template {
    pub id: u32,
    pub zone: Vec<u8>,
    pub zone_version: u32,
    pub is_hard: bool,
    pub min_level: i32,
    pub max_level: i32,
    pub kind: u8,
    pub type_data: u32,
    pub type_count: u16,
    pub assa: [f32; 4],
    pub text: Vec<u8>,
    pub duration: u32,
    pub zone_in_time: u32,
    pub win_points: i32,
    pub lose_points: i32,
    pub theme: u8,
    pub zone_in_zone_id: u32,
    pub zone_in_x: f32,
    pub zone_in_y: f32,
    pub zone_in_object_id: i32,
    pub dest: [f32; 4],
    pub graveyard_zone_id: u32,
    pub graveyard: [f32; 3],
    pub graveyard_radius: f32,
}

/// `Adventure`
#[derive(Debug)]
pub struct Adventure {
    pub template: Arc<Template>,
    pub count: i32,
    pub assassination_count: i32,
    pub status: AdvStatus,
    pub players: Vec<Vec<u8>>,
    /// current_timer: when it runs out
    pub ends: Instant,
    pub instance_id: u16,
}

impl Adventure {
    fn new(t: Arc<Template>) -> Adventure {
        let ends = eq_clock::Instant::now() + Duration::from_secs(u64::from(t.zone_in_time));
        Adventure {
            template: t,
            count: 0,
            assassination_count: 0,
            status: AdvStatus::WaitingForZoneIn,
            players: vec![],
            ends,
            instance_id: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.status != AdvStatus::Finished
    }

    pub fn player_exists(&self, name: &[u8]) -> bool {
        self.players.iter().any(|p| p.as_slice() == name)
    }

    /// GetRemainingTime: seconds
    pub fn remaining(&self) -> u32 {
        self.ends
            .saturating_duration_since(eq_clock::Instant::now())
            .as_secs() as u32
    }

    fn set_timer(&mut self, secs: u64) {
        self.ends = eq_clock::Instant::now() + Duration::from_secs(secs);
    }
}

/// `AdventureFinishEvent`
#[derive(Clone, Debug)]
pub struct FinishEvent {
    /// the character: a new one with a deleted one's name gets nothing
    pub cid: u32,
    pub win: bool,
    pub points: i32,
    pub theme: i32,
}

/// `LeaderboardInfo`: wins and losses in all themes, then per theme (guk, mir, mmc, ruj, tak)
#[derive(Clone, Debug, Default)]
pub struct LeaderboardInfo {
    pub name: Vec<u8>,
    pub wins: u32,
    pub losses: u32,
    pub theme_wins: [u32; 5],
    pub theme_losses: [u32; 5],
}

#[derive(Default)]
pub struct AdventureManager {
    pub templates: HashMap<u32, Arc<Template>>,
    pub entries: HashMap<u32, Vec<Arc<Template>>>,
    pub list: Vec<Adventure>,
    pub finished: Vec<FinishEvent>,
    pub leaderboard: Vec<LeaderboardInfo>,
    pub process_timer: Option<Timer>,
    pub leaderboard_timer: Option<Timer>,
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn name64(p: &[u8], at: usize) -> Vec<u8> {
    p.get(at..at + 64)
        .map(|b| cstr_at(b).to_vec())
        .unwrap_or_default()
}

fn put_name(buf: &mut [u8], at: usize, name: &[u8], max: usize) {
    let n = name.len().min(max - 1);
    buf[at..at + n].copy_from_slice(&name[..n]);
}

impl World {
    /// LoadAdventureTemplates, LoadAdventureEntries and LoadLeaderboardInfo
    pub async fn adventure_load(&mut self) {
        let rows: Vec<TemplateRow> = self.db.get_where("1 = 1").await;
        let mut m = AdventureManager {
            process_timer: Some(Timer::new(500)),
            leaderboard_timer: Some(Timer::new(180_000)),
            ..Default::default()
        };
        for r in rows {
            let t = Arc::new(Template {
                id: r.id,
                zone: r.zone.into_bytes(),
                zone_version: u32::from(r.zone_version),
                is_hard: r.is_hard != 0,
                min_level: i32::from(r.min_level),
                max_level: i32::from(r.max_level),
                kind: r.r#type,
                type_data: r.type_data,
                type_count: r.type_count,
                assa: [r.assa_x, r.assa_y, r.assa_z, r.assa_h],
                text: {
                    let mut t = r.text.into_bytes();
                    t.truncate(511);
                    t
                },
                duration: r.duration,
                zone_in_time: r.zone_in_time,
                win_points: i32::from(r.win_points),
                lose_points: i32::from(r.lose_points),
                theme: r.theme,
                zone_in_zone_id: u32::from(r.zone_in_zone_id),
                zone_in_x: r.zone_in_x,
                zone_in_y: r.zone_in_y,
                zone_in_object_id: i32::from(r.zone_in_object_id),
                dest: [r.dest_x, r.dest_y, r.dest_z, r.dest_h],
                graveyard_zone_id: r.graveyard_zone_id,
                graveyard: [r.graveyard_x, r.graveyard_y, r.graveyard_z],
                graveyard_radius: r.graveyard_radius,
            });
            m.templates.insert(t.id, t);
        }
        let entries: Vec<AdventureTemplateEntry> = self.db.get_where("1 = 1").await;
        for e in entries {
            if let Some(t) = m.templates.get(&e.template_id).cloned() {
                m.entries.entry(e.id).or_default().push(t);
            }
        }
        self.adventures = m;
        self.adventure_load_leaderboard().await;
    }

    pub async fn adventure_load_leaderboard(&mut self) {
        // one query, as upstream: world's loop waits for it
        let rows = self
            .db
            .rows(&format!(
                "SELECT ch.name, s.guk_wins, s.mir_wins, s.mmc_wins, s.ruj_wins, s.tak_wins, \
                 s.guk_losses, s.mir_losses, s.mmc_losses, s.ruj_losses, s.tak_losses \
                 FROM {} AS s LEFT JOIN {} AS ch ON s.player_id = ch.id",
                self.db.t("adventure_stats"),
                self.db.t("character_data")
            ))
            .await;
        let mut out = vec![];
        for r in rows {
            // a deleted character's stats have no name and are not ranked
            let Some(name) = r.get::<Option<String>, _>(0).flatten() else {
                continue;
            };
            let n = |i| r.get::<u32, _>(i).unwrap_or(0);
            let tw: [u32; 5] = std::array::from_fn(|i| n(1 + i));
            let tl: [u32; 5] = std::array::from_fn(|i| n(6 + i));
            out.push(LeaderboardInfo {
                name: name.into_bytes(),
                wins: tw.iter().sum(),
                losses: tl.iter().sum(),
                theme_wins: tw,
                theme_losses: tl,
            });
        }
        self.adventures.leaderboard = out;
    }

    // ---- lookups ----

    /// SendPacket(cle->zone(), cle->instance(), pack) for a character; false when not online
    fn adv_send(&self, name: &[u8], op: u16, data: &[u8]) -> bool {
        let Some(c) = self.find_character(name).and_then(|id| self.cle(id)) else {
            return false;
        };
        self.zones_send_to_zone_instance(c.zone, u32::from(c.instance), op, data)
    }

    async fn adv_char_id(&self, name: &[u8]) -> u32 {
        // a character who is online is known by id without asking the database
        if let Some(id) = self
            .find_character(name)
            .and_then(|id| self.cle(id))
            .map(|c| c.char_id)
            .filter(|id| *id != 0)
        {
            return id;
        }
        self.db
            .rows(&format!(
                "SELECT id FROM {} WHERE name = '{}'",
                self.db.t("character_data"),
                escape(&String::from_utf8_lossy(name))
            ))
            .await
            .first()
            .and_then(|r| r.get::<u32, _>(0))
            .unwrap_or(0)
    }

    async fn adv_char_level(&self, name: &[u8]) -> Option<i32> {
        self.db
            .rows(&format!(
                "SELECT level FROM {} WHERE name = '{}'",
                self.db.t("character_data"),
                escape(&String::from_utf8_lossy(name))
            ))
            .await
            .first()
            .and_then(|r| r.get::<i32, _>(0))
    }

    fn adv_active_of(&self, name: &[u8]) -> Option<usize> {
        self.adventures
            .list
            .iter()
            .position(|a| a.player_exists(name) && a.is_active())
    }

    fn adv_finished_of(&self, name: &[u8]) -> Vec<usize> {
        self.adventures
            .list
            .iter()
            .enumerate()
            .filter(|(_, a)| a.player_exists(name) && !a.is_active())
            .map(|(i, _)| i)
            .collect()
    }

    // ---- instance rows (the world side of Database::*Instance*) ----

    async fn adv_get_unused_instance_id(&self) -> Option<u16> {
        let t = self.db.t("instance_list");
        let reserved = self.rules.i("Instances:ReservedInstances").max(0) as u32;
        for _ in 0..10 {
            if reserved >= 32000 {
                return None;
            }
            let id = if self.rules.b("Instances:RecycleInstanceIds") {
                if self
                    .db
                    .rows(&format!("SELECT id FROM {t} WHERE id = {}", reserved + 1))
                    .await
                    .is_empty()
                {
                    reserved + 1
                } else {
                    let r = self
                        .db
                        .rows(&format!(
                            "SELECT MIN(i.id + 1) AS next_available FROM {t} i LEFT JOIN {t} i2 ON i.id + 1 = i2.id \
                             WHERE i.id >= {reserved} AND i2.id IS NULL"
                        ))
                        .await;
                    r.first().and_then(|r| r.get::<u32, _>(0)).unwrap_or(0)
                }
            } else {
                let r = self
                    .db
                    .rows(&format!(
                        "SELECT IFNULL(MAX(id), {reserved}) + 1 FROM {t} WHERE id > {reserved}"
                    ))
                    .await;
                r.first().and_then(|r| r.get::<u32, _>(0)).unwrap_or(0)
            };
            if id == 0 || id > 32000 {
                continue;
            }
            let ins = format!(
                "INSERT INTO {t} (id, zone, version, is_global, start_time, duration, expire_at, never_expires, notes) \
                 VALUES ({id}, 0, 0, 0, 0, 0, 0, 0, 'Prefetching')"
            );
            if self.db.exec(&ins).await > 0 {
                return Some(id as u16);
            }
        }
        None
    }

    async fn adv_create_instance(
        &self,
        id: u16,
        zone_id: u32,
        version: u32,
        duration: u32,
    ) -> bool {
        let start = eq_db_repos::now() as u32;
        self.db
            .exec(&format!(
                "DELETE FROM {} WHERE instance_id = {id}",
                self.db.t("respawn_times")
            ))
            .await;
        self.db
            .exec(&format!(
                "REPLACE INTO {} (id, zone, version, is_global, start_time, duration, expire_at, never_expires, notes) \
                 VALUES ({id}, {zone_id}, {version}, 0, {start}, {duration}, {}, 0, '')",
                self.db.t("instance_list"),
                u64::from(start) + u64::from(duration)
            ))
            .await
            > 0
            && id > 0
    }

    async fn adv_set_instance_duration(&self, id: u16, secs: u32) {
        self.db
            .exec(&format!(
                "UPDATE {} SET start_time = {sql_unix}, duration = {secs}, expire_at = {sql_unix} + {secs} WHERE id = {id}",
                self.db.t("instance_list"),
                sql_unix = eq_clock::sql_unix_time()
            ))
            .await;
    }

    /// Database::DeleteInstance at the end of an adventure (adventure_sql::delete_instance)
    async fn adv_delete_instance(&self, id: u16) {
        let sql = delete_instance_sql(
            &|t| self.db.t(t),
            id,
            self.rules.b("Zone:StateSavingOnShutdown"),
        );
        for q in sql {
            self.db.exec(&q).await;
        }
    }

    async fn adv_add_player(&mut self, adv: usize, name: &[u8], add_to_instance: bool) {
        if self.adventures.list[adv].player_exists(name) {
            return;
        }
        let cid = self.adv_char_id(name).await;
        let instance = self.adventures.list[adv].instance_id;
        if cid != 0 && add_to_instance {
            self.db
                .exec(&format!(
                    "REPLACE INTO {} (id, charid) VALUES ({instance}, {cid})",
                    self.db.t("instance_list_player")
                ))
                .await;
        }
        self.adventures.list[adv].players.push(name.to_vec());
    }

    async fn adv_remove_player(&mut self, adv: usize, name: &[u8]) {
        let Some(at) = self.adventures.list[adv]
            .players
            .iter()
            .position(|p| p.as_slice() == name)
        else {
            return;
        };
        let cid = self.adv_char_id(name).await;
        if cid != 0 {
            let instance = self.adventures.list[adv].instance_id;
            self.db
                .exec(&format!(
                    "DELETE FROM {} WHERE id = {instance} AND charid = {cid}",
                    self.db.t("instance_list_player")
                ))
                .await;
            self.adventures.list[adv].players.remove(at);
        }
    }

    async fn adv_stats(&self, character_id: u32, theme: u8, win: bool) {
        let theme = match theme {
            1 => LDoNTheme::Guk,
            2 => LDoNTheme::Mir,
            3 => LDoNTheme::Mmc,
            4 => LDoNTheme::Ruj,
            5 => LDoNTheme::Tak,
            _ => return,
        };
        let failed = match self.db.conn().await {
            Some(mut c) => self
                .db
                .repo::<AdventureStats>()
                .update_adventure_stats_entry(&mut c, character_id, theme, win, false)
                .await
                .err()
                .map(|e| e.to_string()),
            None => Some("no database connection".into()),
        };
        if let Some(e) = failed {
            eq_log::error!(
                "[adventure] Stats of character {character_id} not written (win {win}): {e}"
            );
        }
    }

    // ---- Adventure ----

    /// Adventure::SetStatus: a new end time for the instance and the data to the players
    pub async fn adv_set_status(&mut self, adv: usize, status: AdvStatus) {
        let (secs, instance) = {
            let a = &self.adventures.list[adv];
            let secs = match status {
                AdvStatus::WaitingForPrimaryEndTime => u64::from(a.template.duration),
                AdvStatus::WaitingForSecondaryEndTime | AdvStatus::Finished => 1800,
                AdvStatus::WaitingForZoneIn => return,
            };
            (secs, a.instance_id)
        };
        let new_duration = match status {
            AdvStatus::WaitingForPrimaryEndTime => secs as u32 + 60,
            _ => 1860,
        };
        {
            let a = &mut self.adventures.list[adv];
            a.status = status;
            a.set_timer(secs);
        }
        // database: the instance lasts the adventure's time (the finished one 1800), the zone is told 1860
        let db_duration = match status {
            AdvStatus::Finished => 1800,
            _ => new_duration,
        };
        self.adv_set_instance_duration(instance, db_duration).await;
        let mut p = vec![0u8; 8];
        p[0..4].copy_from_slice(&u32::from(instance).to_le_bytes());
        p[4..8].copy_from_slice(&new_duration.to_le_bytes());
        // SendPacket(0, instance_id, pack)
        self.zones_send_to_zone_instance(0, u32::from(instance), ops::InstanceUpdateTime, &p);
        let players = self.adventures.list[adv].players.clone();
        for name in players {
            self.adv_send_data(&name).await;
        }
    }

    fn adv_message(&self, adv: usize, kind: u32, msg: &[u8]) {
        for name in &self.adventures.list[adv].players {
            if let Some(c) = self.find_character(name).and_then(|id| self.cle(id)) {
                let p = emote_packet(&cpy(name, 64), 0, 0, kind, msg);
                self.zones_send_to_zone_instance(
                    c.zone,
                    u32::from(c.instance),
                    ops::EmoteMessage,
                    &p,
                );
            }
        }
    }

    /// Adventure::MoveCorpsesToGraveyard
    async fn adv_move_corpses(&mut self, adv: usize) {
        let (t, instance) = {
            let a = &self.adventures.list[adv];
            (a.template.clone(), a.instance_id)
        };
        if t.graveyard_zone_id == 0 {
            return;
        }
        let r = t.graveyard_radius;
        let x = t.graveyard[0] + self.adv_random_real(-r, r);
        let y = t.graveyard[1] + self.adv_random_real(-r, r);
        if let Some(mut c) = self.db.conn().await {
            let _ = self
                .db
                .repo::<CharacterCorpses>()
                .send_adventure_corpses_to_graveyard(
                    &mut c,
                    t.graveyard_zone_id,
                    instance,
                    x,
                    y,
                    t.graveyard[2],
                    0.0,
                )
                .await;
        }
        let corpses: Vec<CharacterCorpses> = self
            .db
            .get_where(&format!("`instance_id` = {instance}"))
            .await;
        for e in corpses {
            // ServerDepopAllPlayersCorpses_Struct {CharacterID, InstanceID, ZoneID}
            let mut p = vec![0u8; 12];
            p[0..4].copy_from_slice(&e.charid.to_le_bytes());
            p[4..8].copy_from_slice(&0u32.to_le_bytes());
            p[8..12].copy_from_slice(&t.graveyard_zone_id.to_le_bytes());
            self.zones_send_to_zone_instance(
                0,
                u32::from(instance),
                ops::DepopAllPlayersCorpses,
                &p,
            );
            // SpawnPlayerCorpse_Struct {player_corpse_id, zone_id}
            let mut s = vec![0u8; 8];
            s[0..4].copy_from_slice(&e.id.to_le_bytes());
            s[4..8].copy_from_slice(&t.graveyard_zone_id.to_le_bytes());
            self.zones_send_to_zone(t.graveyard_zone_id, ops::SpawnPlayerCorpse, &s);
        }
    }

    fn adv_random_real(&self, lo: f32, hi: f32) -> f32 {
        // EQ::Random::Real(lo, hi)
        let t = eq_clock::system_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        lo + (hi - lo) * ((t % 10_000) as f32 / 10_000.0)
    }

    /// Adventure::Finished
    pub async fn adv_finished(&mut self, adv: usize, ws: WinStatus) {
        let (t, players) = {
            let a = &self.adventures.list[adv];
            (a.template.clone(), a.players.clone())
        };
        let (win, points) = match ws {
            WinStatus::Win => (true, t.win_points),
            WinStatus::SecondPlace => (true, t.lose_points),
            WinStatus::Lose => (false, 0),
        };
        for name in players {
            let cid = self.adv_char_id(&name).await;
            if cid == 0 {
                continue;
            }
            let in_zone = self
                .find_character(&name)
                .and_then(|id| self.cle(id))
                .is_some_and(|c| c.online == Status::InZone);
            // a zone that cannot be reached right now is as good as a player who is offline: the result waits
            let sent = in_zone
                && self.adv_send(
                    &name,
                    ops::AdventureFinish,
                    &finish_packet(&name, win, points, i32::from(t.theme)),
                );
            if !sent {
                self.adventures.finished.push(FinishEvent {
                    cid,
                    win,
                    points,
                    theme: if win { i32::from(t.theme) } else { 0 },
                });
            }
            self.adv_stats(cid, t.theme, ws != WinStatus::Lose).await;
        }
        self.adv_send_data_all(adv).await;
    }

    /// Adventure::IncrementCount
    pub async fn adv_increment(&mut self, adv: usize) {
        let (count, total, status) = {
            let a = &self.adventures.list[adv];
            (a.count, i32::from(a.template.type_count), a.status)
        };
        if count >= total {
            return;
        }
        let end = match status {
            AdvStatus::WaitingForPrimaryEndTime => Some(WinStatus::Win),
            AdvStatus::WaitingForSecondaryEndTime => Some(WinStatus::SecondPlace),
            _ => return,
        };
        self.adventures.list[adv].count += 1;
        if count + 1 == total {
            self.adv_set_status(adv, AdvStatus::Finished).await;
            if let Some(ws) = end {
                self.adv_finished(adv, ws).await;
            }
        }
    }

    /// Adventure::Process; false when it is over and goes
    async fn adv_process_one(&mut self, adv: usize) -> bool {
        if self.adventures.list[adv].players.is_empty() {
            return false;
        }
        if eq_clock::Instant::now() < self.adventures.list[adv].ends {
            return true;
        }
        let status = self.adventures.list[adv].status;
        match status {
            AdvStatus::WaitingForZoneIn => {
                self.adv_move_corpses(adv).await;
                let i = self.adventures.list[adv].instance_id;
                self.adv_delete_instance(i).await;
                false
            }
            AdvStatus::WaitingForPrimaryEndTime => {
                self.adv_message(
                    adv,
                    13,
                    b"You failed to complete your adventure in time. Complete your adventure goal within 30 minutes to receive a lesser reward. This adventure will end in 30 minutes and your party will be ejected from the dungeon.",
                );
                self.adv_set_status(adv, AdvStatus::WaitingForSecondaryEndTime)
                    .await;
                true
            }
            _ => {
                let a = &self.adventures.list[adv];
                if a.count < i32::from(a.template.type_count) {
                    self.adv_finished(adv, WinStatus::Lose).await;
                }
                self.adv_move_corpses(adv).await;
                let i = self.adventures.list[adv].instance_id;
                self.adv_delete_instance(i).await;
                false
            }
        }
    }

    /// AdventureManager::Process
    pub async fn adventure_process(&mut self) {
        if self
            .adventures
            .process_timer
            .as_mut()
            .is_some_and(Timer::check)
        {
            let mut i = 0;
            while i < self.adventures.list.len() {
                if self.adv_process_one(i).await {
                    i += 1;
                } else {
                    let adv = self.adventures.list.remove(i);
                    for name in &adv.players {
                        self.adv_send_data(name).await;
                    }
                }
            }
        }
        if self
            .adventures
            .leaderboard_timer
            .as_mut()
            .is_some_and(Timer::check)
        {
            self.adventure_load_leaderboard().await;
        }
    }

    // ---- the data sent to a zone ----

    async fn adv_send_data_all(&mut self, adv: usize) {
        let players = self.adventures.list[adv].players.clone();
        for name in players {
            self.adv_send_data(&name).await;
        }
    }

    /// AdventureManager::GetAdventureData(name)
    pub async fn adv_send_data(&mut self, name: &[u8]) {
        if self.find_character(name).is_none() {
            return;
        }
        let fin = self.adv_finished_of(name);
        let cur = self.adv_active_of(name);
        let mut p = vec![0u8; 618 + 8 * fin.len()];
        if let Some(c) = cur {
            let a = &self.adventures.list[c];
            let t = &a.template;
            put_name(&mut p, 0, name, 64);
            put_name(&mut p, 64, &t.text, 512);
            let left = a.remaining();
            p[576..580].copy_from_slice(&left.to_le_bytes());
            if a.status == AdvStatus::WaitingForZoneIn {
                p[580..584].copy_from_slice(&left.to_le_bytes());
            }
            p[584..588].copy_from_slice(&u32::from(t.is_hard).to_le_bytes());
            p[588..592].copy_from_slice(&t.zone_in_x.to_le_bytes());
            p[592..596].copy_from_slice(&t.zone_in_y.to_le_bytes());
            p[596..600].copy_from_slice(&a.count.to_le_bytes());
            p[600..604].copy_from_slice(&i32::from(t.type_count).to_le_bytes());
            p[604..608].copy_from_slice(&t.zone_in_zone_id.to_le_bytes());
            p[608..612].copy_from_slice(&(t.zone_in_object_id as u32).to_le_bytes());
        } else if fin.is_empty() {
            // nothing active and nothing finished: the zone forgets it
            let mut c = vec![0u8; 64];
            put_name(&mut c, 0, name, 64);
            self.adv_send(name, ops::AdventureDataClear, &c);
            return;
        }
        p[614..618].copy_from_slice(&(fin.len() as u32).to_le_bytes());
        for (i, f) in fin.iter().enumerate() {
            let t = &self.adventures.list[*f].template;
            let at = 618 + 8 * i;
            p[at..at + 4].copy_from_slice(&t.zone_in_zone_id.to_le_bytes());
            p[at + 4..at + 8].copy_from_slice(&(t.zone_in_object_id as u32).to_le_bytes());
        }
        self.adv_send(name, ops::AdventureData, &p);
    }

    // ---- the requests ----

    fn adv_deny(&self, leader: &[u8], reason: &str) {
        let mut p = vec![0u8; 576];
        put_name(&mut p, 0, leader, 64);
        put_name(&mut p, 64, reason.as_bytes(), 512);
        self.adv_send(leader, ops::AdventureRequestDeny, &p);
    }

    fn adv_create_deny(&self, leader: &[u8]) {
        let mut p = vec![0u8; 64];
        put_name(&mut p, 0, leader, 64);
        self.adv_send(leader, ops::AdventureCreateDeny, &p);
    }

    /// CalculateAdventureRequestReply
    pub async fn adv_request(&mut self, d: &[u8]) {
        if d.len() < 71 {
            return;
        }
        let leader = name64(d, 0);
        let (template_id, kind, risk, count) = (u32_at(d, 64), d[68], d[69], usize::from(d[70]));
        if self.find_character(&leader).is_none() {
            return;
        }
        let names: Vec<Vec<u8>> = (0..count).map(|i| name64(d, 71 + 64 * i)).collect();
        if d.len() < 71 + 64 * count {
            return;
        }
        let Some(entries) = self.adventures.entries.get(&template_id).cloned() else {
            self.adv_deny(
                &leader,
                "There are currently no adventures set for this theme.",
            );
            return;
        };
        for a in self.adventures.list.iter().filter(|a| a.is_active()) {
            if let Some(n) = names.iter().find(|n| a.player_exists(n)) {
                let reason = format!(
                    "{} is already apart of an active adventure.",
                    String::from_utf8_lossy(n)
                );
                self.adv_deny(&leader, &reason);
                return;
            }
        }
        // zones and zone ins of the finished adventures of the group are not offered again
        let mut excluded_zones: Vec<(Vec<u8>, u32)> = vec![];
        let mut excluded_ins: Vec<(u32, i32)> = vec![];
        for n in &names {
            for f in self.adv_finished_of(n) {
                let t = &self.adventures.list[f].template;
                if !excluded_zones
                    .iter()
                    .any(|(z, v)| *z == t.zone && *v == t.zone_version)
                {
                    excluded_zones.push((t.zone.clone(), t.zone_version));
                }
                if !excluded_ins
                    .iter()
                    .any(|(z, o)| *z == t.zone_in_zone_id && *o == t.zone_in_object_id)
                {
                    excluded_ins.push((t.zone_in_zone_id, t.zone_in_object_id));
                }
            }
        }
        let mut eligible: Vec<Arc<Template>> = entries
            .into_iter()
            .filter(|t| t.is_hard == (risk == 2) && (kind == 0 || kind == t.kind))
            .collect();
        // the levels of the group
        let (mut valid, mut sum, mut min, mut max) = (0i32, 0i32, 40_000i32, 0i32);
        for n in &names {
            let lvl = match self
                .find_character(n)
                .and_then(|id| self.cle(id))
                .map(|c| i32::from(c.level))
                .filter(|l| *l != 0)
            {
                Some(l) => Some(l),
                None => self.adv_char_level(n).await,
            };
            if let Some(l) = lvl {
                sum += l;
                valid += 1;
                min = min.min(l);
                max = max.max(l);
            }
        }
        if valid == 0 {
            self.adv_deny(
                &leader,
                "The number of found players for this adventure was zero.",
            );
            return;
        }
        let avg = sum / valid;
        let range = self.rules.i("Adventure:MaxLevelRange");
        if max - min > range {
            let reason = format!(
                "The maximum level range for this adventure is {range} but the level range calculated was {}.",
                max - min
            );
            self.adv_deny(&leader, &reason);
            return;
        }
        eligible.retain(|t| {
            !excluded_zones
                .iter()
                .any(|(z, v)| *z == t.zone && *v == t.zone_version)
                && !excluded_ins
                    .iter()
                    .any(|(z, o)| *z == t.zone_in_zone_id && *o == t.zone_in_object_id)
                && t.min_level <= avg
                && t.max_level >= avg
        });
        if eligible.is_empty() {
            self.adv_deny(&leader, "The number of adventures returned was zero.");
            return;
        }
        let pick = self.adv_random_int(eligible.len());
        let t = &eligible[pick];
        let mut p = vec![0u8; 588 + 64 * count];
        put_name(&mut p, 0, &leader, 64);
        put_name(&mut p, 64, &t.text, 512);
        p[576..580].copy_from_slice(&template_id.to_le_bytes());
        p[580..584].copy_from_slice(&t.id.to_le_bytes());
        p[584..588].copy_from_slice(&(count as u32).to_le_bytes());
        p[588..].copy_from_slice(&d[71..71 + 64 * count]);
        self.adv_send(&leader, ops::AdventureRequestAccept, &p);
    }

    fn adv_random_int(&self, n: usize) -> usize {
        let t = eq_clock::system_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as usize);
        t % n.max(1)
    }

    /// TryAdventureCreate
    pub async fn adv_try_create(&mut self, d: &[u8]) {
        if d.len() < 76 {
            return;
        }
        let leader = name64(d, 0);
        let (theme, id, count) = (u32_at(d, 64), u32_at(d, 68), u32_at(d, 72) as usize);
        if self.find_character(&leader).is_none() || d.len() < 76 + 64 * count {
            return;
        }
        let Some(t) = self
            .adventures
            .entries
            .get(&theme)
            .and_then(|l| l.iter().find(|t| t.id == id))
            .cloned()
        else {
            self.adv_create_deny(&leader);
            return;
        };
        // CreateInstance
        let zone_id = self.zone_id_by_name(&t.zone);
        if zone_id == 0 {
            self.adv_create_deny(&leader);
            return;
        }
        let Some(instance) = self.adv_get_unused_instance_id().await else {
            self.adv_create_deny(&leader);
            return;
        };
        if !self
            .adv_create_instance(instance, zone_id, t.zone_version, t.zone_in_time + 60)
            .await
        {
            self.adv_create_deny(&leader);
            return;
        }
        let mut adv = Adventure::new(t.clone());
        adv.instance_id = instance;
        self.adventures.list.push(adv);
        let at = self.adventures.list.len() - 1;
        let names: Vec<Vec<u8>> = (0..count).map(|i| name64(d, 76 + 64 * i)).collect();
        for n in &names {
            if self.adv_active_of(n).is_some_and(|a| a != at) {
                // a member is already on an adventure: the new one is dropped
                self.adventures.list.remove(at);
                self.adv_create_deny(&leader);
                return;
            }
            self.adv_add_player(at, n, true).await;
        }
        for n in &names {
            if self.find_character(n).is_none() {
                continue;
            }
            let fin = self.adv_finished_of(n);
            let mut p = vec![0u8; 618 + 8 * fin.len()];
            put_name(&mut p, 0, n, 64);
            put_name(&mut p, 64, &t.text, 512);
            p[576..580].copy_from_slice(&t.zone_in_time.to_le_bytes());
            p[580..584].copy_from_slice(&t.zone_in_time.to_le_bytes());
            p[584..588].copy_from_slice(&u32::from(t.is_hard).to_le_bytes());
            p[588..592].copy_from_slice(&t.zone_in_x.to_le_bytes());
            p[592..596].copy_from_slice(&t.zone_in_y.to_le_bytes());
            p[596..600].copy_from_slice(&0i32.to_le_bytes());
            p[600..604].copy_from_slice(&i32::from(t.type_count).to_le_bytes());
            p[604..608].copy_from_slice(&t.zone_in_zone_id.to_le_bytes());
            p[608..612].copy_from_slice(&(t.zone_in_object_id as u32).to_le_bytes());
            p[612..614].copy_from_slice(&instance.to_le_bytes());
            p[614..618].copy_from_slice(&(fin.len() as u32).to_le_bytes());
            for (i, f) in fin.iter().enumerate() {
                let ft = &self.adventures.list[*f].template;
                let a = 618 + 8 * i;
                p[a..a + 4].copy_from_slice(&ft.zone_in_zone_id.to_le_bytes());
                p[a + 4..a + 8].copy_from_slice(&(ft.zone_in_object_id as u32).to_le_bytes());
            }
            self.adv_send(n, ops::AdventureData, &p);
        }
    }

    /// PlayerClickedDoor
    pub async fn adv_clicked_door(&mut self, d: &[u8]) {
        if d.len() < 72 {
            return;
        }
        let player = name64(d, 0);
        let (door, zone) = (u32_at(d, 64) as i32, u32_at(d, 68));
        let found = self.adventures.list.iter().position(|a| {
            a.template.zone_in_zone_id == zone
                && a.template.zone_in_object_id == door
                && a.player_exists(&player)
        });
        if let Some(at) = found {
            if self.find_character(&player).is_some() {
                let t = self.adventures.list[at].template.clone();
                let instance = self.adventures.list[at].instance_id;
                let mut p = vec![0u8; 88];
                put_name(&mut p, 0, &player, 64);
                p[64..68].copy_from_slice(&self.zone_id_by_name(&t.zone).to_le_bytes());
                p[68..72].copy_from_slice(&u32::from(instance).to_le_bytes());
                for (i, v) in t.dest.iter().enumerate() {
                    p[72 + 4 * i..76 + 4 * i].copy_from_slice(&v.to_le_bytes());
                }
                if self.adventures.list[at].status == AdvStatus::WaitingForZoneIn {
                    self.adv_set_status(at, AdvStatus::WaitingForPrimaryEndTime)
                        .await;
                }
                self.adv_send(&player, ops::AdventureClickDoorReply, &p);
            }
            return;
        }
        if self.find_character(&player).is_some() {
            let mut p = vec![0u8; 64];
            put_name(&mut p, 0, &player, 64);
            self.adv_send(&player, ops::AdventureClickDoorError, &p);
        }
    }

    /// LeaveAdventure
    pub async fn adv_leave(&mut self, d: &[u8]) {
        let name = name64(d, 0);
        let Some(c) = self.find_character(&name).and_then(|id| self.cle(id)) else {
            return;
        };
        let cle_instance = c.instance;
        let mut reply = vec![0u8; 64];
        put_name(&mut reply, 0, &name, 64);
        match self.adv_active_of(&name) {
            Some(at) => {
                let (instance, status, theme) = {
                    let a = &self.adventures.list[at];
                    (a.instance_id, a.status, a.template.theme)
                };
                if cle_instance != 0 && cle_instance == instance {
                    self.adv_send(&name, ops::AdventureLeaveDeny, &reply);
                } else {
                    if status != AdvStatus::WaitingForZoneIn {
                        let cid = self.adv_char_id(&name).await;
                        self.adv_stats(cid, theme, false).await;
                    }
                    self.adv_remove_player(at, &name).await;
                    self.adv_send(&name, ops::AdventureLeaveReply, &reply);
                }
            }
            None => {
                self.adv_send(&name, ops::AdventureLeaveReply, &reply);
            }
        }
    }

    /// IncrementCount
    pub async fn adv_count_update(&mut self, instance: u16) {
        let Some(at) = self
            .adventures
            .list
            .iter()
            .position(|a| a.instance_id == instance)
        else {
            return;
        };
        self.adv_increment(at).await;
        let (count, total, players) = {
            let a = &self.adventures.list[at];
            (a.count, i32::from(a.template.type_count), a.players.clone())
        };
        for n in players {
            let mut p = vec![0u8; 72];
            put_name(&mut p, 0, &n, 64);
            p[64..68].copy_from_slice(&count.to_le_bytes());
            p[68..72].copy_from_slice(&total.to_le_bytes());
            self.adv_send(&n, ops::AdventureCountUpdate, &p);
        }
    }

    /// IncrementAssassinationCount
    pub fn adv_assassination(&mut self, instance: u16) {
        let max = self.rules.i("Adventure:NumberKillsForBossSpawn");
        if let Some(a) = self
            .adventures
            .list
            .iter_mut()
            .find(|a| a.instance_id == instance)
            && a.count < max
        {
            a.assassination_count += 1;
        }
    }

    /// GetZoneData: the instance's zone is told the adventure's numbers
    pub fn adv_zone_data(&self, instance: u16) {
        let Some(a) = self
            .adventures
            .list
            .iter()
            .find(|a| a.instance_id == instance)
        else {
            return;
        };
        let t = &a.template;
        let mut p = vec![0u8; 54];
        p[0..2].copy_from_slice(&instance.to_le_bytes());
        let ints = [
            a.count,
            i32::from(t.type_count),
            i32::from(t.kind),
            t.type_data as i32,
            a.assassination_count,
            t.assa[0] as i32,
            t.assa[1] as i32,
            t.assa[2] as i32,
            t.assa[3] as i32,
            t.dest[0] as i32,
            t.dest[1] as i32,
            t.dest[2] as i32,
            t.dest[3] as i32,
        ];
        for (i, v) in ints.iter().enumerate() {
            p[2 + 4 * i..6 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        self.zones_send_to_zone_instance(0, u32::from(instance), ops::AdventureZoneData, &p);
    }

    /// DoLeaderboardRequest: type 1 wins, 2 win percentage, then wins and percentage for guk, mir, mmc, ruj, tak
    pub fn adv_leaderboard(&self, player: &[u8], kind: u8) {
        if !(1..=12).contains(&kind) {
            return;
        }
        let theme = ((kind - 1) / 2).checked_sub(1).map(usize::from);
        let by_percentage = kind.is_multiple_of(2);
        let figures = |l: &LeaderboardInfo| match theme {
            None => (l.wins, l.losses),
            Some(t) => (l.theme_wins[t], l.theme_losses[t]),
        };
        let percentage = |l: &LeaderboardInfo| {
            let (w, f) = figures(l);
            (w * 10_000).checked_div(w + f).unwrap_or(10_000)
        };
        let mut list = self.adventures.leaderboard.clone();
        if by_percentage {
            list.sort_by_key(|l| std::cmp::Reverse(percentage(l)));
        } else {
            list.sort_by_key(|l| std::cmp::Reverse(figures(l).0));
        }
        // AdventureLeaderboard_Struct: 20 bytes, then 100 entries of (name[64], success, failure)
        let mut p = vec![0u8; 64 + 7220];
        put_name(&mut p, 0, player, 64);
        let base = 64;
        let mut place: Option<usize> = None;
        let (mut ours, mut ours_failed) = (0u32, 0u32);
        for (i, l) in list.iter().enumerate() {
            let (w, f) = figures(l);
            if eq_nocase(&l.name, player) && place.is_none() {
                place = Some(i);
                ours = w;
                ours_failed = f;
            }
            if i < 100 {
                let at = base + 20 + 72 * i;
                put_name(&mut p, at, &l.name, 64);
                p[at + 64..at + 68].copy_from_slice(&w.to_le_bytes());
                p[at + 68..at + 72].copy_from_slice(&f.to_le_bytes());
            }
        }
        let (rank, ok, fail) = match place {
            Some(i) => (i as u32, ours, ours_failed),
            None => (list.len() as u32 + 1, 0, 0),
        };
        p[base + 8..base + 12].copy_from_slice(&ok.to_le_bytes());
        p[base + 12..base + 16].copy_from_slice(&fail.to_le_bytes());
        p[base + 16..base + 20].copy_from_slice(&rank.to_le_bytes());
        self.adv_send(player, ops::AdventureLeaderboard, &p);
    }

    /// the ServerOP_Adventure* cases of ZoneServer::HandleMessage
    pub async fn adventure_message(&mut self, op: u16, p: &[u8]) {
        match op {
            ops::AdventureRequest => self.adv_request(p).await,
            ops::AdventureRequestCreate => self.adv_try_create(p).await,
            ops::AdventureDataRequest => {
                let name = name64(p, 0);
                // an event leaves the queue only once it was sent; a zone that cannot be reached keeps the rest
                // (shortcut: no acknowledgement from the zone that the reward was applied)
                let cid = match self.adventures.finished.is_empty() {
                    true => 0,
                    false => self.adv_char_id(&name).await,
                };
                while let Some(at) = self.adventures.finished.iter().position(|f| f.cid == cid) {
                    let fe = &self.adventures.finished[at];
                    let pkt = finish_packet(&name, fe.win, fe.points, fe.theme);
                    if !self.adv_send(&name, ops::AdventureFinish, &pkt) {
                        break;
                    }
                    self.adventures.finished.remove(at);
                }
                self.adv_send_data(&name).await;
            }
            // a zone that did not find the player hands the result back: it waits for the next zone-in
            ops::AdventureFinish => {
                if p.len() >= 73 {
                    let int = |at| i32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
                    let (name, points, theme) = (name64(p, 0), int(65), int(69));
                    let cid = self.adv_char_id(&name).await;
                    if cid == 0 {
                        eq_log::error!(
                            "[adventure] Result of {} ({points} points, theme {theme}) dropped: no such character",
                            String::from_utf8_lossy(&name)
                        );
                        return;
                    }
                    self.adventures.finished.push(FinishEvent {
                        cid,
                        win: p[64] != 0,
                        points,
                        theme,
                    });
                }
            }
            ops::AdventureClickDoor => self.adv_clicked_door(p).await,
            ops::AdventureLeave => self.adv_leave(p).await,
            ops::AdventureCountUpdate => {
                if p.len() >= 2 {
                    self.adv_count_update(u16::from_le_bytes([p[0], p[1]]))
                        .await;
                }
            }
            ops::AdventureAssaCountUpdate => {
                if p.len() >= 2 {
                    self.adv_assassination(u16::from_le_bytes([p[0], p[1]]));
                }
            }
            ops::AdventureZoneData => {
                if p.len() >= 2 {
                    self.adv_zone_data(u16::from_le_bytes([p[0], p[1]]));
                }
            }
            ops::AdventureLeaderboard if p.len() >= 65 => {
                self.adv_leaderboard(&name64(p, 0), p[64]);
            }
            _ => {}
        }
    }
}

/// ServerAdventureFinish_Struct {player[64], bool win, int points, int theme}
fn finish_packet(name: &[u8], win: bool, points: i32, theme: i32) -> Vec<u8> {
    let mut p = vec![0u8; 73];
    put_name(&mut p, 0, name, 64);
    p[64] = u8::from(win);
    p[65..69].copy_from_slice(&points.to_le_bytes());
    p[69..73].copy_from_slice(&theme.to_le_bytes());
    p
}

/// Database::DeleteInstance: the players, respawn and spawn condition rows, the dynamic zone, the instance's data
/// buckets (and saved zone state with Zone:StateSavingOnShutdown) go, and the corpses left there are buried
/// (CharacterCorpsesRepository::BuryInstance). The instance_list row stays for the expiry purge, as upstream.
fn delete_instance_sql(t: &dyn Fn(&str) -> String, id: u16, state_saving: bool) -> Vec<String> {
    let mut sql = vec![
        format!("DELETE FROM {} WHERE id = {id}", t("instance_list_player")),
        format!(
            "DELETE FROM {} WHERE instance_id = {id}",
            t("respawn_times")
        ),
        format!(
            "DELETE FROM {} WHERE instance_id = {id}",
            t("spawn_condition_values")
        ),
        format!(
            "DELETE {m} FROM {m} INNER JOIN {z} ON {m}.dynamic_zone_id = {z}.id WHERE {z}.instance_id = {id}",
            m = t("dynamic_zone_members"),
            z = t("dynamic_zones")
        ),
        format!(
            "DELETE FROM {} WHERE instance_id = {id}",
            t("dynamic_zones")
        ),
        format!(
            "UPDATE `{}` SET is_buried = 1, instance_id = 0 WHERE instance_id = {id}",
            t("character_corpses")
        ),
        format!("DELETE FROM {} WHERE instance_id = {id}", t("data_buckets")),
    ];
    if state_saving {
        sql.push(format!(
            "DELETE FROM {} WHERE `instance_id` = {id}",
            t("zone_state_spawns")
        ));
    }
    sql
}

#[cfg(test)]
pub(crate) mod tests {

    /// Database::DeleteInstance at an adventure's end buries the corpses left in the instance and keeps the
    /// instance_list row for the expiry purge. Before, the corpses stayed in a gone instance and the row (and
    /// with it the id) was freed at once.
    #[test]
    fn an_ended_adventure_buries_its_corpses_and_keeps_the_instance_row() {
        let sql = super::delete_instance_sql(&|t: &str| t.to_string(), 7, false);
        assert!(sql.iter().any(
            |q| q.contains("UPDATE `character_corpses` SET is_buried = 1")
                && q.ends_with("instance_id = 7")
        ));
        assert!(
            sql.iter()
                .any(|q| q == "DELETE FROM data_buckets WHERE instance_id = 7")
        );
        assert!(
            !sql.iter()
                .any(|q| q.starts_with("DELETE FROM instance_list "))
        );
        assert!(!sql.iter().any(|q| q.contains("zone_state_spawns")));
        assert!(
            super::delete_instance_sql(&|t: &str| t.to_string(), 7, true)
                .iter()
                .any(|q| q.contains("zone_state_spawns"))
        );
    }

    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;
    use crate::cle::Cle;
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    use crate::world::Conn;
    use crate::zones::ZoneServer;

    pub(crate) type Rx = UnboundedReceiver<Vec<u8>>;

    pub(crate) fn world() -> World {
        let cfg = Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = unbounded_channel();
        let mut w = World::new(cfg, Rules::default(), Db::offline(), tx);
        w.adventures = AdventureManager {
            process_timer: Some(Timer::new(500)),
            ..Default::default()
        };
        w
    }

    /// a zone server (id `id`, zone `zone`) and the receiving end of its connection
    pub(crate) fn add_zone(w: &mut World, id: u32, zone: u32, instance: u32) -> Rx {
        let (tx, rx) = unbounded_channel();
        w.conns.insert(
            u64::from(id),
            Conn {
                tx,
                kill: None,
                ident: None,
                peer: "127.0.0.1:1".parse().unwrap(),
            },
        );
        w.zs.push(ZoneServer {
            uuid: String::new(),
            id,
            conn: u64::from(id),
            peer: "127.0.0.1:1".parse().unwrap(),
            client_address: vec![],
            client_local_address: vec![],
            client_port: 0,
            ending: 0,
            is_booting_up: false,
            is_static: false,
            num_players: 0,
            compiled: vec![],
            zone_name: vec![],
            long_name: vec![],
            zone_id: zone,
            prev_zone_id: 0,
            boot_timer: Timer::disabled(1000),
            instance_id: instance,
            os_pid: 0,
            launcher_name: vec![],
            launched_name: vec![],
        });
        rx
    }

    fn add_player(w: &mut World, name: &str, zone: u32, level: u8) {
        let id = w.cles.len() as u32 + 1;
        let mut c = Cle::blank(id);
        c.name = name.as_bytes().to_vec();
        c.char_id = 1000 + id;
        c.zone = zone;
        c.level = level;
        c.online = Status::InZone;
        w.cles.push(c);
    }

    fn template(
        id: u32,
        zone_in_zone: u32,
        door: i32,
        min: i32,
        max: i32,
        count: u16,
    ) -> Arc<Template> {
        Arc::new(Template {
            id,
            zone: b"guktop".to_vec(),
            min_level: min,
            max_level: max,
            type_count: count,
            text: b"Kill them all".to_vec(),
            duration: 3600,
            zone_in_time: 300,
            win_points: 25,
            lose_points: 10,
            theme: 1,
            zone_in_zone_id: zone_in_zone,
            zone_in_object_id: door,
            dest: [1.0, 2.0, 3.0, 4.0],
            ..Default::default()
        })
    }

    /// the (op, data) pairs a zone connection got
    fn drain(rx: &mut Rx) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        while let Ok(f) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
                out.push((op, d.to_vec()));
            }
        }
        out
    }

    fn request(leader: &str, theme: u32, names: &[&str]) -> Vec<u8> {
        let mut p = vec![0u8; 71];
        put_name(&mut p, 0, leader.as_bytes(), 64);
        p[64..68].copy_from_slice(&theme.to_le_bytes());
        p[70] = names.len() as u8;
        for n in names {
            let mut b = vec![0u8; 64];
            put_name(&mut b, 0, n.as_bytes(), 64);
            p.extend(b);
        }
        p
    }

    /// A request is answered with an adventure of the theme for the group's level, or denied with the reason.
    #[tokio::test]
    async fn requests_are_accepted_or_denied() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 0);
        add_player(&mut w, "Leader", 10, 30);
        add_player(&mut w, "Friend", 10, 33);
        add_player(&mut w, "Faraway", 10, 60);
        let t = template(7, 5, 1, 20, 40, 3);
        w.adventures.entries.insert(1, vec![t]);
        // theme 1 has an adventure for levels 30 and 33
        w.adventure_message(
            ops::AdventureRequest,
            &request("Leader", 1, &["Leader", "Friend"]),
        )
        .await;
        let got = drain(&mut rx);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, ops::AdventureRequestAccept);
        assert_eq!(u32_at(&got[0].1, 580), 7, "the adventure id");
        assert_eq!(u32_at(&got[0].1, 584), 2, "the members");
        assert_eq!(&got[0].1[588..594], b"Leader");
        // a theme with nothing
        w.adventure_message(ops::AdventureRequest, &request("Leader", 9, &["Leader"]))
            .await;
        let got = drain(&mut rx);
        assert_eq!(got[0].0, ops::AdventureRequestDeny);
        assert!(cstr_at(&got[0].1[64..]).starts_with(b"There are currently no adventures"));
        // the level range
        w.adventure_message(
            ops::AdventureRequest,
            &request("Leader", 1, &["Leader", "Faraway"]),
        )
        .await;
        let got = drain(&mut rx);
        assert!(cstr_at(&got[0].1[64..]).starts_with(b"The maximum level range"));
        // a leader who is not online is not answered
        w.adventure_message(ops::AdventureRequest, &request("Nobody", 1, &["Nobody"]))
            .await;
        assert!(drain(&mut rx).is_empty());
        // short packets are ignored
        w.adventure_message(ops::AdventureRequest, &[0u8; 20]).await;
        // nobody found
        w.adventure_message(ops::AdventureRequest, &request("Leader", 1, &["Ghost1"]))
            .await;
        let got = drain(&mut rx);
        assert!(cstr_at(&got[0].1[64..]).starts_with(b"The number of found players"));
    }

    /// With no database the instance cannot be made: the leader is told, and nothing is left behind.
    #[tokio::test]
    async fn a_create_that_cannot_make_an_instance_is_denied() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 0);
        add_player(&mut w, "Leader", 10, 30);
        w.adventures
            .entries
            .insert(1, vec![template(7, 5, 1, 20, 40, 3)]);
        let mut p = vec![0u8; 76];
        put_name(&mut p, 0, b"Leader", 64);
        p[64..68].copy_from_slice(&1u32.to_le_bytes());
        p[68..72].copy_from_slice(&7u32.to_le_bytes());
        p[72..76].copy_from_slice(&1u32.to_le_bytes());
        p.extend(vec![0u8; 64]);
        put_name(&mut p, 76, b"Leader", 64);
        w.adventure_message(ops::AdventureRequestCreate, &p).await;
        assert_eq!(drain(&mut rx)[0].0, ops::AdventureCreateDeny);
        assert!(w.adventures.list.is_empty());
    }

    fn running(w: &mut World, instance: u16, players: &[&str], count: u16, status: AdvStatus) {
        let mut a = Adventure::new(template(7, 5, 1, 20, 40, count));
        a.instance_id = instance;
        a.status = status;
        a.players = players.iter().map(|p| p.as_bytes().to_vec()).collect();
        w.adventures.list.push(a);
    }

    fn door_click(player: &str, zone: u32, door: u32) -> Vec<u8> {
        let mut p = vec![0u8; 72];
        put_name(&mut p, 0, player.as_bytes(), 64);
        p[64..68].copy_from_slice(&door.to_le_bytes());
        p[68..72].copy_from_slice(&zone.to_le_bytes());
        p
    }

    /// The right door takes a member in and starts the clock; another door or another player is told no.
    #[tokio::test]
    async fn the_door_takes_the_group_in() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 5, 0);
        add_player(&mut w, "Leader", 5, 30);
        add_player(&mut w, "Stranger", 5, 30);
        running(&mut w, 41, &["Leader"], 3, AdvStatus::WaitingForZoneIn);
        w.adventure_message(ops::AdventureClickDoor, &door_click("Stranger", 5, 1))
            .await;
        assert_eq!(drain(&mut rx)[0].0, ops::AdventureClickDoorError);
        w.adventure_message(ops::AdventureClickDoor, &door_click("Leader", 5, 9))
            .await;
        assert_eq!(drain(&mut rx)[0].0, ops::AdventureClickDoorError);
        w.adventure_message(ops::AdventureClickDoor, &door_click("Leader", 5, 1))
            .await;
        let got = drain(&mut rx);
        let reply = got
            .iter()
            .find(|(o, _)| *o == ops::AdventureClickDoorReply)
            .unwrap();
        assert_eq!(u32_at(&reply.1, 68), 41, "the instance");
        assert_eq!(f32::from_le_bytes(reply.1[72..76].try_into().unwrap()), 1.0);
        assert_eq!(
            w.adventures.list[0].status,
            AdvStatus::WaitingForPrimaryEndTime
        );
        // the group's data went out too (the status changed)
        assert!(got.iter().any(|(o, _)| *o == ops::AdventureData));
    }

    /// Kills count up to the total and the adventure is won: points to those in the zone, the count to all.
    #[tokio::test]
    async fn the_last_kill_wins_the_adventure() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 41);
        add_player(&mut w, "Leader", 10, 30);
        w.cles[0].instance = 41;
        running(
            &mut w,
            41,
            &["Leader"],
            2,
            AdvStatus::WaitingForPrimaryEndTime,
        );
        let count = 41u16.to_le_bytes();
        w.adventure_message(ops::AdventureCountUpdate, &count).await;
        let got = drain(&mut rx);
        let up = got
            .iter()
            .find(|(o, _)| *o == ops::AdventureCountUpdate)
            .unwrap();
        assert_eq!((u32_at(&up.1, 64), u32_at(&up.1, 68)), (1, 2));
        assert!(w.adventures.list[0].is_active());
        w.adventure_message(ops::AdventureCountUpdate, &count).await;
        let got = drain(&mut rx);
        assert!(!w.adventures.list[0].is_active());
        let fin = got
            .iter()
            .find(|(o, _)| *o == ops::AdventureFinish)
            .unwrap();
        assert_eq!(fin.1[64], 1, "a win");
        assert_eq!(u32_at(&fin.1, 65), 25, "the win points");
        // more kills after it ended change nothing
        w.adventure_message(ops::AdventureCountUpdate, &count).await;
        assert_eq!(w.adventures.list[0].count, 2);
    }

    /// A player who is offline when it ends gets the result when he asks for his data.
    #[tokio::test]
    async fn a_result_waits_for_the_player_to_come_back() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 0);
        add_player(&mut w, "Leader", 10, 30);
        // one of a deleted character who had the same name: it is nobody's
        w.adventures.finished.push(FinishEvent {
            cid: 999,
            win: true,
            points: 99,
            theme: 1,
        });
        w.adventures.finished.push(FinishEvent {
            cid: 1001,
            win: true,
            points: 25,
            theme: 1,
        });
        let mut p = vec![0u8; 64];
        put_name(&mut p, 0, b"Leader", 64);
        w.adventure_message(ops::AdventureDataRequest, &p).await;
        let got = drain(&mut rx);
        let sent: Vec<u32> = got
            .iter()
            .filter(|(o, _)| *o == ops::AdventureFinish)
            .map(|(_, d)| u32_at(d, 65))
            .collect();
        assert_eq!(sent, [25], "only Leader's own");
        assert_eq!(w.adventures.finished.len(), 1, "handed over once");
        // with nothing active or finished the zone is told to clear
        assert!(got.iter().any(|(o, _)| *o == ops::AdventureDataClear));
    }

    #[tokio::test]
    async fn a_result_a_zone_hands_back_is_sent_at_the_next_zone_in() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 0);
        add_player(&mut w, "Leader", 10, 30);
        let back = finish_packet(b"Leader", true, 25, 1);
        w.adventure_message(ops::AdventureFinish, &back).await;
        assert!(drain(&mut rx).is_empty(), "not sent straight back");
        let mut p = vec![0u8; 64];
        put_name(&mut p, 0, b"Leader", 64);
        w.adventure_message(ops::AdventureDataRequest, &p).await;
        let got = drain(&mut rx);
        assert!(
            got.iter()
                .any(|(o, d)| *o == ops::AdventureFinish && *d == back)
        );
    }

    /// A member inside the instance cannot leave; one outside can (and the last status is sent).
    #[tokio::test]
    async fn leaving_from_inside_is_refused() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 41);
        add_player(&mut w, "Leader", 10, 30);
        w.cles[0].instance = 41;
        running(
            &mut w,
            41,
            &["Leader"],
            3,
            AdvStatus::WaitingForPrimaryEndTime,
        );
        let mut p = vec![0u8; 64];
        put_name(&mut p, 0, b"Leader", 64);
        w.adventure_message(ops::AdventureLeave, &p).await;
        assert_eq!(drain(&mut rx)[0].0, ops::AdventureLeaveDeny);
        w.cles[0].instance = 0;
        let mut rx2 = add_zone(&mut w, 2, 10, 0);
        w.adventure_message(ops::AdventureLeave, &p).await;
        assert!(
            drain(&mut rx2)
                .iter()
                .any(|(o, _)| *o == ops::AdventureLeaveReply)
        );
        // not on an adventure: leaving is allowed
        add_player(&mut w, "Other", 10, 30);
        let mut q = vec![0u8; 64];
        put_name(&mut q, 0, b"Other", 64);
        w.adventure_message(ops::AdventureLeave, &q).await;
        assert!(
            drain(&mut rx2)
                .iter()
                .any(|(o, _)| *o == ops::AdventureLeaveReply)
        );
    }

    /// The leaderboard lists the best first, gives our own rank, and an absent player rank last plus one.
    #[tokio::test]
    async fn the_leaderboard_ranks_by_wins() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 0);
        add_player(&mut w, "Me", 10, 30);
        let row = |n: &str, w_: u32, l: u32| LeaderboardInfo {
            name: n.as_bytes().to_vec(),
            wins: w_,
            losses: l,
            theme_wins: [w_, 0, 0, 0, 0],
            theme_losses: [l, 0, 0, 0, 0],
        };
        w.adventures.leaderboard = vec![row("Low", 1, 9), row("Me", 5, 5), row("Top", 50, 1)];
        let mut p = vec![0u8; 65];
        put_name(&mut p, 0, b"Me", 64);
        p[64] = 1;
        w.adventure_message(ops::AdventureLeaderboard, &p).await;
        let got = drain(&mut rx);
        let b = &got[0].1[64..];
        assert_eq!(&b[20..23], b"Top");
        assert_eq!((u32_at(b, 8), u32_at(b, 12), u32_at(b, 16)), (5, 5, 1));
        // percentage: Top first, then Me (50%), then Low
        p[64] = 2;
        w.adventure_message(ops::AdventureLeaderboard, &p).await;
        let b = &drain(&mut rx)[0].1[64..];
        assert_eq!(&b[20..23], b"Top");
        assert_eq!(u32_at(b, 16), 1);
        // a player nobody ranked
        add_player(&mut w, "Unranked", 10, 30);
        let mut q = vec![0u8; 65];
        put_name(&mut q, 0, b"Unranked", 64);
        q[64] = 1;
        w.adventure_message(ops::AdventureLeaderboard, &q).await;
        let b = &drain(&mut rx)[0].1[64..];
        assert_eq!((u32_at(b, 8), u32_at(b, 12), u32_at(b, 16)), (0, 0, 4));
        // a bad type, a short packet
        q[64] = 99;
        w.adventure_message(ops::AdventureLeaderboard, &q).await;
        w.adventure_message(ops::AdventureLeaderboard, &q[..10])
            .await;
        assert!(drain(&mut rx).is_empty());
    }

    /// An adventure whose time ran out before anybody went in, or that has no players, is dropped by the
    /// process loop; a running one stays.
    #[tokio::test]
    async fn the_process_loop_drops_the_dead() {
        let mut w = world();
        let _rx = add_zone(&mut w, 1, 10, 0);
        running(&mut w, 41, &["A"], 3, AdvStatus::WaitingForZoneIn);
        running(&mut w, 42, &[], 3, AdvStatus::WaitingForPrimaryEndTime);
        running(&mut w, 43, &["B"], 3, AdvStatus::WaitingForPrimaryEndTime);
        w.adventures.list[0].ends = Instant::now() - Duration::from_secs(1);
        w.adventures.process_timer = Some(Timer::new(1));
        eq_clock::real::thread_sleep(Duration::from_millis(5));
        w.adventure_process().await;
        let left: Vec<u16> = w.adventures.list.iter().map(|a| a.instance_id).collect();
        assert_eq!(left, vec![43]);
    }

    /// The half hour after the time ran out is over too: a loss with no points, and the adventure goes.
    #[tokio::test]
    async fn the_second_expiry_is_a_loss() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 41);
        add_player(&mut w, "Leader", 10, 30);
        w.cles[0].instance = 41;
        running(
            &mut w,
            41,
            &["Leader"],
            3,
            AdvStatus::WaitingForSecondaryEndTime,
        );
        w.adventures.list[0].ends = Instant::now() - Duration::from_secs(1);
        w.adventures.process_timer = Some(Timer::new(1));
        eq_clock::real::thread_sleep(Duration::from_millis(5));
        w.adventure_process().await;
        let got = drain(&mut rx);
        let fin = got
            .iter()
            .find(|(o, _)| *o == ops::AdventureFinish)
            .unwrap();
        assert_eq!((fin.1[64], u32_at(&fin.1, 65)), (0, 0), "lost, no points");
        assert!(w.adventures.list.is_empty());
    }

    /// The half hour is over with a corpse left inside: it goes to the template's graveyard and is not buried
    /// with the instance. Needs a database (EQEMU_SERVER_DIR).
    #[test]
    fn an_ended_adventure_sends_the_corpses_to_its_graveyard() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eprintln!("EQEMU_SERVER_DIR not set, skipping the adventure corpse test");
            return;
        };
        crate::run_big_stack(async move {
            use mysql_async::prelude::Queryable;
            let cfg = format!("{dir}/eqemu_config.json");
            let pool = mysql_async::Pool::new(
                eq_db_repos::conn::opts_from_eqemu_config(&cfg).expect("database config"),
            );
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the adventure corpse test");
            };
            let prefix = format!("zz_rustworld_corpse{}_", std::process::id());
            const TABLES: [&str; 8] = [
                "adventure_stats",
                "character_corpses",
                "data_buckets",
                "dynamic_zone_members",
                "dynamic_zones",
                "instance_list_player",
                "respawn_times",
                "spawn_condition_values",
            ];
            for t in TABLES {
                for q in [
                    format!("DROP TABLE IF EXISTS {prefix}{t}"),
                    format!("CREATE TABLE {prefix}{t} LIKE {t}"),
                ] {
                    c.query_drop(q).await.unwrap();
                }
            }
            c.query_drop(format!(
                "INSERT INTO {prefix}character_corpses (id, charid, charname, zone_id, instance_id, time_of_death) \
                 VALUES (1, 1, 'Dead', 239, 41, NOW()), (2, 2, 'Elsewhere', 239, 42, NOW())"
            ))
            .await
            .unwrap();

            let mut w = world();
            w.db = Db::with_scratch_prefix(pool.clone(), &prefix);
            running(
                &mut w,
                41,
                &["Dead"],
                3,
                AdvStatus::WaitingForSecondaryEndTime,
            );
            let t = std::sync::Arc::make_mut(&mut w.adventures.list[0].template);
            t.graveyard_zone_id = 65;
            t.graveyard = [10.0, 20.0, 30.0];
            t.graveyard_radius = 0.0;
            w.adventures.list[0].ends = Instant::now() - Duration::from_secs(1);
            w.adventures.process_timer = Some(Timer::new(1));
            eq_clock::real::thread_sleep(Duration::from_millis(5));
            w.adventure_process().await;

            type Corpse = (u32, u32, u32, f32, f32, f32, u8, u8);
            let rows: Vec<Corpse> = c
                .query(format!(
                    "SELECT id, zone_id, instance_id, x, y, z, is_buried, was_at_graveyard \
                     FROM {prefix}character_corpses ORDER BY id"
                ))
                .await
                .unwrap();
            for t in TABLES {
                c.query_drop(format!("DROP TABLE {prefix}{t}"))
                    .await
                    .unwrap();
            }
            assert_eq!(rows[0], (1, 65, 0, 10.0, 20.0, 30.0, 0, 1));
            assert_eq!((rows[1].1, rows[1].2, rows[1].7), (239, 42, 0));
        });
    }

    /// The zone data and the assassination count belong to the instance.
    #[tokio::test]
    async fn zone_data_follows_the_instance() {
        let mut w = world();
        let mut rx = add_zone(&mut w, 1, 10, 41);
        running(&mut w, 41, &["A"], 3, AdvStatus::WaitingForPrimaryEndTime);
        w.adventure_message(ops::AdventureAssaCountUpdate, &41u16.to_le_bytes())
            .await;
        w.adventure_message(ops::AdventureZoneData, &41u16.to_le_bytes())
            .await;
        let got = drain(&mut rx);
        assert_eq!(got[0].0, ops::AdventureZoneData);
        assert_eq!(u32_at(&got[0].1, 2 + 16), 1, "the assassination count");
        // an instance nobody runs
        w.adventure_message(ops::AdventureZoneData, &99u16.to_le_bytes())
            .await;
        assert!(drain(&mut rx).is_empty());
    }

    /// LD3: a player still marked in a zone whose connection is gone gets nothing sent; the result is kept, and
    /// stays kept while the zone is still unreachable, until it can be sent.
    #[tokio::test]
    async fn a_result_is_kept_while_the_zone_cannot_be_reached() {
        let mut w = world();
        add_player(&mut w, "Leader", 10, 30);
        w.cles[0].instance = 41;
        running(
            &mut w,
            41,
            &["Leader"],
            3,
            AdvStatus::WaitingForPrimaryEndTime,
        );
        w.adv_finished(0, WinStatus::Win).await;
        assert_eq!(w.adventures.finished.len(), 1, "no zone to tell: queued");
        let mut p = vec![0u8; 64];
        put_name(&mut p, 0, b"Leader", 64);
        w.adventure_message(ops::AdventureDataRequest, &p).await;
        assert_eq!(
            w.adventures.finished.len(),
            1,
            "still no zone: still queued"
        );
        let mut rx = add_zone(&mut w, 1, 10, 41);
        w.adventure_message(ops::AdventureDataRequest, &p).await;
        assert!(
            drain(&mut rx)
                .iter()
                .any(|(o, _)| *o == ops::AdventureFinish)
        );
        assert!(w.adventures.finished.is_empty());
    }

    /// LD3 (second look): a registered zone whose writer is gone does not count as told.
    #[tokio::test]
    async fn a_zone_with_a_dead_writer_is_not_told() {
        let mut w = world();
        let rx = add_zone(&mut w, 1, 10, 41);
        drop(rx);
        add_player(&mut w, "Leader", 10, 30);
        w.cles[0].instance = 41;
        running(
            &mut w,
            41,
            &["Leader"],
            3,
            AdvStatus::WaitingForPrimaryEndTime,
        );
        w.adv_finished(0, WinStatus::Win).await;
        assert_eq!(w.adventures.finished.len(), 1, "queued, the send failed");
    }
}
