//! World's `DynamicZoneManager::Process` / `DynamicZone::Process` (world/dynamic_zone_manager.cpp,
//! world/dynamic_zone.cpp), run against the database: every `DynamicZone:WorldProcessRate` ms the dynamic zones
//! that expired (or have no members) and whose instance holds no players are deleted and the zones told
//! (`ServerOP_DzDeleted`), an empty dynamic zone shortens its instance (`DynamicZone:EmptyShutdownEnabled`), an
//! expedition warns its members at 15, 5 and 1 minutes (`ServerOP_DzExpireWarning`) and picks a new leader when
//! the leader is gone (`Expedition:ChooseLeaderCooldownTime`). Also `ServerOP_DzSetSecondsRemaining`,
//! `ServerOP_DzGetMemberStatuses` and `PurgeExpiredDynamicZones` at boot.
//!
//! Deviation (world keeps no dz cache, see dz.rs; only who is in the game, `dz_in_game`): the leader is changed
//! when a zone reports the leader offline (`dz_member_status_changed`) and by looking at the leader once per pass
//! instead of on each member status change, and only to a member that is online and in a zone (upstream falls back
//! to any member, which here would pass the lead around every pass); a dynamic zone is judged by its instance's start time
//! and duration (a never-expiring instance never expires, `GetStaleIDs`).

use crate::cle::{Cle, Status};
use crate::ops;
use crate::world::World;

const DZ_TYPE_EXPEDITION: i64 = 1;

/// `DynamicZoneStatus`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DzStatus {
    Normal,
    Expired,
    ExpiredEmpty,
}

/// What `DynamicZone::Process` makes of a dynamic zone: no members or an expired instance is expired, and
/// expired with no player inside its zone is `ExpiredEmpty` (deleted).
pub fn dz_status(members: i64, expired: bool, players_inside: u32) -> DzStatus {
    if members > 0 && !expired {
        return DzStatus::Normal;
    }
    if players_inside == 0 {
        DzStatus::ExpiredEmpty
    } else {
        DzStatus::Expired
    }
}

/// `DynamicZone::CheckExpireWarning`'s windows: the minutes to announce for the time left.
pub fn warning_minutes(remaining_secs: i64) -> Option<u32> {
    match remaining_secs {
        841..=899 => Some(15),
        241..=299 => Some(5),
        1..=59 => Some(1),
        _ => None,
    }
}

/// The per dynamic zone state world keeps between passes.
#[derive(Default)]
pub struct DzProc {
    /// `m_is_pending_early_shutdown`
    pending_early_shutdown: bool,
    /// when the next expire warning may go (`m_warning_cooldown_timer`), ms
    warn_ok_at: u64,
    /// when the leader may change again (`m_choose_leader_cooldown_timer`), ms
    leader_ok_at: u64,
}

fn num(r: &mysql_async::Row, i: usize) -> i64 {
    r.get::<Option<i64>, _>(i).flatten().unwrap_or(0)
}

fn now_ms() -> u64 {
    eq_clock::system_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// `DynamicZoneMemberStatus::Offline`
pub(crate) const OFFLINE: u8 = 2;

impl World {
    /// `DynamicZoneManager::PurgeExpiredDynamicZones` (the boot pass): no members, no instance or an expired one.
    pub async fn dz_purge_expired(&mut self) {
        let sql = format!(
            "SELECT dz.id FROM {dz} dz LEFT JOIN {il} il ON dz.instance_id = il.id \
             LEFT JOIN (SELECT dynamic_zone_id, COUNT(*) member_count FROM {dm} GROUP BY dynamic_zone_id) m \
             ON m.dynamic_zone_id = dz.id \
             WHERE il.id IS NULL OR m.member_count IS NULL OR m.member_count = 0 \
             OR ((il.start_time + il.duration) <= {sql_unix} AND il.never_expires = 0)",
            dz = self.db.t("dynamic_zones"),
            il = self.db.t("instance_list"),
            dm = self.db.t("dynamic_zone_members"),
            sql_unix = eq_clock::sql_unix_time()
        );
        let ids: Vec<i64> = self.db.rows(&sql).await.iter().map(|r| num(r, 0)).collect();
        if !ids.is_empty() {
            eq_log::info!("[dz] Purging [{}] dynamic zone(s)", ids.len());
            self.dz_delete_rows(&ids).await;
        }
    }

    async fn dz_delete_rows(&self, ids: &[i64]) {
        let list = ids
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        for (table, col) in [
            ("dynamic_zone_lockouts", "dynamic_zone_id"),
            ("dynamic_zone_members", "dynamic_zone_id"),
            ("dynamic_zones", "id"),
        ] {
            self.db
                .exec(&format!(
                    "DELETE FROM {} WHERE {col} IN ({list})",
                    self.db.t(table)
                ))
                .await;
        }
    }

    /// `DynamicZoneManager::Process` (throttled by the caller's timer).
    pub async fn dz_process(&mut self) {
        let sql = format!(
            "SELECT dz.id, dz.instance_id, dz.type, dz.leader_id, \
             COALESCE(il.start_time + il.duration, 0), il.id IS NULL, COALESCE(il.never_expires, 0), \
             (SELECT COUNT(*) FROM {dm} m WHERE m.dynamic_zone_id = dz.id) \
             FROM {dz} dz LEFT JOIN {il} il ON dz.instance_id = il.id",
            dz = self.db.t("dynamic_zones"),
            il = self.db.t("instance_list"),
            dm = self.db.t("dynamic_zone_members"),
        );
        let rows = self.db.rows(&sql).await;
        let now = eq_db_repos::now();
        let mut deleted: Vec<i64> = vec![];
        for r in &rows {
            let (id, instance, kind, leader) = (num(r, 0), num(r, 1), num(r, 2), num(r, 3));
            let (expire_at, no_instance, never) = (num(r, 4), num(r, 5) != 0, num(r, 6) != 0);
            let members = num(r, 7);
            let expired = no_instance || (!never && expire_at <= now);
            let inside = self
                .zs
                .iter()
                .find(|z| z.instance_id == instance as u32)
                .map_or(0, |z| z.num_players);
            let status = dz_status(members, expired, inside);
            let key = id as u32;
            if status == DzStatus::ExpiredEmpty
                && members == 0
                && !self.dz_proc.entry(key).or_default().pending_early_shutdown
                && self.rules.b("DynamicZone:EmptyShutdownEnabled")
            {
                let delay = self.rules.i("DynamicZone:EmptyShutdownDelaySeconds").max(0) as u32;
                self.dz_set_seconds_remaining(key, delay).await;
                self.dz_proc.entry(key).or_default().pending_early_shutdown = true;
            }
            if status == DzStatus::ExpiredEmpty {
                eq_log::info!(
                    "[dz] [{id}] expired with [{members}] members, notifying zones and deleting"
                );
                deleted.push(id);
                // ServerDzID_Struct: only the id is read
                let mut b = key.to_le_bytes().to_vec();
                b.resize(14, 0);
                self.zones_send_all(ops::DzDeleted, &b);
                continue;
            }
            if kind == DZ_TYPE_EXPEDITION {
                self.dz_check_expire_warning(key, expire_at - now, never)
                    .await;
                if members > 1 {
                    self.dz_check_leader(key, leader as u32).await;
                }
            }
        }
        if !deleted.is_empty() {
            for id in &deleted {
                self.dz_proc.remove(&(*id as u32));
            }
            self.dz_delete_rows(&deleted).await;
        }
    }

    async fn dz_check_expire_warning(&mut self, dz_id: u32, remaining: i64, never: bool) {
        let Some(minutes) = (!never).then(|| warning_minutes(remaining)).flatten() else {
            return;
        };
        let st = self.dz_proc.entry(dz_id).or_default();
        if now_ms() < st.warn_ok_at {
            return;
        }
        // 2 minute cooldown after a warning
        st.warn_ok_at = now_ms() + 120_000;
        let mut b = dz_id.to_le_bytes().to_vec();
        b.extend(minutes.to_le_bytes());
        self.zones_send_all(ops::DzExpireWarning, &b);
    }

    /// `DynamicZone::ProcessMemberStatusChange` in world: a zone reported a member's status; when it is the
    /// leader going offline, an expedition with other members hands the lead on now (`ChooseNewLeader`) rather
    /// than at the next pass (the leader's character list entry may not have gone yet).
    pub(crate) async fn dz_member_status_changed(
        &mut self,
        dz_id: u32,
        character_id: u32,
        status: u8,
    ) {
        const LINKDEAD: u8 = 4;
        if status == OFFLINE {
            self.dz_online.remove(&character_id);
        } else {
            self.dz_online.insert(character_id);
        }
        if status == OFFLINE || status == LINKDEAD {
            self.dz_away.insert(character_id, status);
        } else {
            self.dz_away.remove(&character_id);
        }
        let rows = self
            .db
            .rows(&format!(
                "SELECT dz.type, dz.leader_id, (SELECT COUNT(*) FROM {dm} m WHERE m.dynamic_zone_id = dz.id) \
                 FROM {dz} dz WHERE dz.id = {dz_id}",
                dz = self.db.t("dynamic_zones"),
                dm = self.db.t("dynamic_zone_members"),
            ))
            .await;
        let Some(r) = rows.first() else { return };
        let (kind, leader, members) = (num(r, 0), num(r, 1) as u32, num(r, 2));
        if kind == DZ_TYPE_EXPEDITION && members > 1 {
            self.dz_check_leader(dz_id, leader).await;
        }
    }

    /// `DynamicZone::CheckLeader` / `ChooseNewLeader` for a leader that is not in the game
    async fn dz_check_leader(&mut self, dz_id: u32, leader: u32) {
        if self.dz_in_game(leader) {
            return;
        }
        let cooldown = self.rules.i("Expedition:ChooseLeaderCooldownTime").max(0) as u64;
        let st = self.dz_proc.entry(dz_id).or_default();
        if now_ms() < st.leader_ok_at {
            return;
        }
        let members: Vec<u32> = self
            .db
            .rows(&format!(
                "SELECT character_id FROM {} WHERE dynamic_zone_id = {dz_id} ORDER BY id",
                self.db.t("dynamic_zone_members")
            ))
            .await
            .iter()
            .map(|r| num(r, 0) as u32)
            .collect();
        // ChooseNewLeader: IsOnline() (not linkdead) and a character list entry in a zone
        let Some(new_leader) = members.into_iter().find(|m| {
            *m != leader
                && !self.dz_away.contains_key(m)
                && self.dz_cle(*m).is_some_and(|c| c.online == Status::InZone)
        }) else {
            return;
        };
        if self.dz_set_new_leader(dz_id, new_leader).await {
            self.dz_proc.entry(dz_id).or_default().leader_ok_at = now_ms() + cooldown;
        }
    }

    /// A member counts as in the game with a character list entry, or while between zones: the old zone's leave
    /// takes the entry's character away, and upstream's cached status stays online because a zoning client is not
    /// reported offline. One a zone reported offline is out, entry or not.
    fn dz_in_game(&self, char_id: u32) -> bool {
        self.dz_away.get(&char_id) != Some(&OFFLINE)
            && (self.dz_cle(char_id).is_some() || self.dz_online.contains(&char_id))
    }

    fn dz_cle(&self, char_id: u32) -> Option<&Cle> {
        self.find_cle_by_character_id(char_id)
            .and_then(|c| self.cle(c))
            .filter(|c| c.online >= Status::Zoning)
    }

    /// `DynamicZone::SetSecondsRemaining`: only ever shortens; the instance's duration is rewritten and the zones
    /// told (`ServerOP_DzDurationUpdate`: the new duration from the original start time).
    pub async fn dz_set_seconds_remaining(&mut self, dz_id: u32, seconds: u32) {
        let rows = self
            .db
            .rows(&format!(
                "SELECT il.id, il.start_time, il.duration FROM {dz} dz JOIN {il} il ON dz.instance_id = il.id \
                 WHERE dz.id = {dz_id}",
                dz = self.db.t("dynamic_zones"),
                il = self.db.t("instance_list"),
            ))
            .await;
        let Some(r) = rows.first() else { return };
        let (instance, start, duration) = (num(r, 0), num(r, 1), num(r, 2));
        let now = eq_db_repos::now();
        if start + duration - now <= i64::from(seconds) {
            return;
        }
        let new_duration = (now + i64::from(seconds) - start).max(0) as u32;
        self.db
            .exec(&format!(
                "UPDATE {} SET duration = {new_duration}, expire_at = start_time + {new_duration} WHERE id = {instance}",
                self.db.t("instance_list")
            ))
            .await;
        let mut b = dz_id.to_le_bytes().to_vec();
        b.extend(new_duration.to_le_bytes());
        self.zones_send_all(ops::DzDurationUpdate, &b);
    }

    /// `DynamicZone::SendZoneMemberStatuses`: ServerDzMemberStatuses_Struct { dz_id, count, { character_id u32,
    /// online_status u8 }[] } to the asking zone; 1 online, 2 offline, 3 in the dynamic zone, 4 link-dead.
    pub async fn dz_send_member_statuses(&mut self, dz_id: u32, zone: u32, instance: u32) {
        let rows = self
            .db
            .rows(&format!(
                "SELECT il.zone FROM {dz} dz JOIN {il} il ON dz.instance_id = il.id WHERE dz.id = {dz_id}",
                dz = self.db.t("dynamic_zones"),
                il = self.db.t("instance_list"),
            ))
            .await;
        let Some(dz_zone) = rows.first().map(|r| num(r, 0) as u32) else {
            return;
        };
        let Some((dz_instance, members)) = self.dz_row(dz_id).await else {
            return;
        };
        let mut b = dz_id.to_le_bytes().to_vec();
        b.extend((members.len() as u32).to_le_bytes());
        for m in members {
            let here = self
                .dz_cle(m)
                .map(|c| u32::from(c.instance) == dz_instance && c.zone == dz_zone);
            // a link-dead member keeps its list entry and zone: what the zone last said wins over the entry
            let st = match (self.dz_away.get(&m), here) {
                (Some(&away), _) => away,
                (None, Some(here)) => {
                    self.dz_online.insert(m);
                    if here { 3u8 } else { 1 }
                }
                (None, None) if self.dz_online.contains(&m) => 1,
                (None, None) => 2,
            };
            b.extend(m.to_le_bytes());
            b.push(st);
        }
        self.zones_send_to_zone_instance(zone, instance, ops::DzGetMemberStatuses, &b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_or_empty_is_deleted_only_when_nobody_is_inside() {
        assert_eq!(dz_status(3, false, 2), DzStatus::Normal);
        assert_eq!(dz_status(3, true, 2), DzStatus::Expired);
        assert_eq!(dz_status(3, true, 0), DzStatus::ExpiredEmpty);
        assert_eq!(dz_status(0, false, 1), DzStatus::Expired);
        assert_eq!(dz_status(0, false, 0), DzStatus::ExpiredEmpty);
    }

    #[test]
    fn expire_warnings_come_at_15_5_and_1_minutes() {
        assert_eq!(warning_minutes(900), None);
        assert_eq!(warning_minutes(899), Some(15));
        assert_eq!(warning_minutes(841), Some(15));
        assert_eq!(warning_minutes(840), None);
        assert_eq!(warning_minutes(299), Some(5));
        assert_eq!(warning_minutes(240), None);
        assert_eq!(warning_minutes(59), Some(1));
        assert_eq!(warning_minutes(1), Some(1));
        assert_eq!(warning_minutes(0), None);
        assert_eq!(warning_minutes(-30), None);
    }

    const TABLES: [&str; 5] = [
        "instance_list",
        "instance_list_player",
        "dynamic_zones",
        "dynamic_zone_members",
        "dynamic_zone_lockouts",
    ];

    /// The pass against scratch tables: an expired or empty dynamic zone with nobody inside goes (rows and
    /// all), an empty one shortens its instance first, a live one stays, and a set seconds remaining only
    /// shortens.
    #[test]
    fn the_pass_deletes_expired_and_empty_dynamic_zones() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eprintln!("EQEMU_SERVER_DIR not set, skipping the dz process test");
            return;
        };
        crate::run_big_stack(async move {
            let Ok(opts) =
                eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
            else {
                return;
            };
            let pool = mysql_async::Pool::new(opts);
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the dz process test");
            };
            use mysql_async::prelude::Queryable;
            let prefix = format!("zz_rustworld_dzp{}_", std::process::id());
            for t in TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                    .await
                    .unwrap();
                c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                    .await
                    .unwrap();
            }
            let now = eq_db_repos::now();
            // instances: 700 expired, 701 live, 702 live (its dz has no members)
            for (id, start, dur) in [(700, now - 100, 10), (701, now, 3600), (702, now, 3600)] {
                c.query_drop(format!(
                    "INSERT INTO {prefix}instance_list (id, zone, version, start_time, duration, never_expires) VALUES ({id}, 2, 0, {start}, {dur}, 0)"
                ))
                .await
                .unwrap();
            }
            for (id, inst, kind) in [(1, 700, 1), (2, 701, 1), (3, 702, 1)] {
                c.query_drop(format!(
                    "INSERT INTO {prefix}dynamic_zones (id, instance_id, type, uuid, name, leader_id) VALUES ({id}, {inst}, {kind}, 'u{id}', 'dz{id}', 21)"
                ))
                .await
                .unwrap();
            }
            for (dz, ch) in [(1, 21), (2, 21), (2, 22)] {
                c.query_drop(format!(
                    "INSERT INTO {prefix}dynamic_zone_members (dynamic_zone_id, character_id) VALUES ({dz}, {ch})"
                ))
                .await
                .unwrap();
            }
            let cfg = crate::config::Config::parse(
                r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
                "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
                "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
            )
            .unwrap();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
            let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
            let ids = |w: &World| {
                let t = format!("{prefix}dynamic_zones");
                let db = w.db.clone();
                async move {
                    db.rows(&format!("SELECT id FROM {t} ORDER BY id"))
                        .await
                        .iter()
                        .map(|r| num(r, 0))
                        .collect::<Vec<_>>()
                }
            };
            let duration = |w: &World, inst: i64| {
                let t = format!("{prefix}instance_list");
                let db = w.db.clone();
                async move {
                    db.rows(&format!("SELECT duration FROM {t} WHERE id = {inst}"))
                        .await
                        .first()
                        .map_or(-1, |r| num(r, 0))
                }
            };
            // dz 1 expired (no zone holds its instance), dz 3 has no members: both go, dz 2 stays
            w.dz_process().await;
            assert_eq!(ids(&w).await, [2]);
            // the empty dz shortened its instance to the empty shutdown delay
            assert!(duration(&w, 702).await <= 1500 + 2);
            // its member rows went too
            let members =
                w.db.rows(&format!(
                    "SELECT COUNT(*) FROM {prefix}dynamic_zone_members WHERE dynamic_zone_id = 1"
                ))
                .await;
            assert_eq!(num(&members[0], 0), 0);
            // seconds remaining only shortens
            w.dz_set_seconds_remaining(2, 7200).await;
            assert_eq!(duration(&w, 701).await, 3600);
            w.dz_set_seconds_remaining(2, 600).await;
            let d = duration(&w, 701).await;
            assert!((599..=602).contains(&d), "duration {d}");
            // the instance purge reads expire_at. Before, it kept the old time.
            let ends =
                w.db.rows(&format!(
                    "SELECT CAST(expire_at AS SIGNED) - CAST(start_time AS SIGNED) FROM {prefix}instance_list WHERE id = 701"
                ))
                .await;
            assert_eq!(num(&ends[0], 0), d);
            // the boot purge: nothing stale is left
            w.dz_purge_expired().await;
            assert_eq!(ids(&w).await, [2]);
            // a zone reports the leader (21) offline: the lead goes to 22, who is in a zone, even though 21's
            // character list entry is still there; a member's report changes nothing
            for ch in [21, 22] {
                let mut e = crate::cle::Cle::blank(ch);
                e.char_id = ch;
                e.online = Status::InZone;
                w.cles.push(e);
            }
            let leader = |w: &World| {
                let t = format!("{prefix}dynamic_zones");
                let db = w.db.clone();
                async move {
                    db.rows(&format!("SELECT leader_id FROM {t} WHERE id = 2"))
                        .await
                        .first()
                        .map_or(-1, |r| num(r, 0))
                }
            };
            w.dz_member_status_changed(2, 22, 2).await;
            assert_eq!(leader(&w).await, 21);
            // only a member who is online and in a zone can take the lead: not a linkdead one, not a zoning one
            w.dz_member_status_changed(2, 22, 4).await;
            w.dz_member_status_changed(2, 21, 2).await;
            assert_eq!(leader(&w).await, 21, "22 is linkdead");
            // 21 is still out, so 22 takes the lead at the first report that finds 22 in a zone
            w.cles[1].online = Status::Zoning;
            w.dz_member_status_changed(2, 22, 1).await;
            w.dz_member_status_changed(2, 21, 2).await;
            assert_eq!(leader(&w).await, 21, "22 is zoning");
            w.cles[1].online = Status::InZone;
            // refused by the cooldown, the next pass still moves the lead, though 21's list entry is there
            w.dz_proc.entry(2).or_default().leader_ok_at = u64::MAX;
            w.dz_member_status_changed(2, 21, 2).await;
            assert_eq!(leader(&w).await, 21, "cooldown");
            w.dz_proc.entry(2).or_default().leader_ok_at = 0;
            w.dz_check_leader(2, 21).await;
            assert_eq!(leader(&w).await, 22);
            // a member between zones has no character list entry and is still in the game, until a zone says offline
            w.dz_member_status_changed(2, 22, 1).await;
            w.cles.clear();
            assert!(w.dz_in_game(22));
            w.dz_member_status_changed(2, 22, 2).await;
            assert!(!w.dz_in_game(22));
            // the statuses a zone asks for: a member between zones is online (1), one who is gone offline (2)
            w.dz_member_status_changed(2, 22, 1).await;
            let mut rx = crate::zones::barter_route_tests::add_zone(&mut w, 1, 2, 0);
            w.dz_send_member_statuses(2, 2, 0).await;
            let m = rx.try_recv().expect("the asking zone is answered");
            let mut got: Vec<_> = m[m.len() - 10..]
                .chunks(5)
                .map(|e| (u32::from_le_bytes(e[..4].try_into().unwrap()), e[4]))
                .collect();
            got.sort_unstable();
            assert_eq!(got, [(21, 2), (22, 1)]);
            // a link-dead member still has its list entry in a zone: the answer is link-dead, not online
            let mut e = crate::cle::Cle::blank(22);
            e.char_id = 22;
            e.online = Status::InZone;
            w.cles.push(e);
            w.dz_member_status_changed(2, 22, 4).await;
            w.dz_send_member_statuses(2, 2, 0).await;
            let m = rx.try_recv().expect("the asking zone is answered");
            assert!(
                m[m.len() - 10..]
                    .chunks(5)
                    .any(|e| e[..4] == 22u32.to_le_bytes() && e[4] == 4)
            );
            for t in TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                    .await
                    .unwrap();
            }
            drop(c);
            pool.disconnect().await.ok();
        });
    }
}
