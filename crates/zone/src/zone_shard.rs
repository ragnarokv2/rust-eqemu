//! Zone sharding (zone.shard_at_player_count): `Client::ShowZoneShardMenu`, `#zoneshard`
//! (zone/gm_commands/zone_shard.cpp), the menu at zone-in (`Zone:ZoneShardQuestMenuOnly` off) and the shard
//! choice of a client that is moved into the zone (`Client::ProcessMovePC`: the first shard under the player
//! limit, else a new instance with the shard duration). shortcut: the choice runs in `handle_zone_change`
//! (the OP_ZoneChange that follows every `MovePC`), not inside `MovePC` itself, and not for zone lines.
//! The Lua `Client:ShowZoneShardMenu` runs `show_zone_shard_menu` (`MobOp::ShowZoneShardMenu`).

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use eq_db_repos::latin1_decode;

/// `shard_instance_duration` of the C++ (a hundred years)
pub const SHARD_INSTANCE_DURATION: u32 = 3_155_760_000u32;

#[derive(Debug, PartialEq)]
pub struct Shard {
    pub zone_id: u32,
    pub instance_id: u32,
    pub player_count: i64,
}

impl Server {
    /// `CharacterDataRepository::GetInstanceZonePlayerCounts`: the public zone first (instance 0), then every
    /// shard instance of the zone with the players that logged in within ten minutes.
    pub async fn shard_counts(&self, zone_id: u32) -> Vec<Shard> {
        let n = |r: &[Option<Vec<u8>>], i: usize| -> i64 {
            crate::db::cell(r, i)
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0)
        };
        let cd = self.db.t("character_data");
        let mut out: Vec<Shard> = self
            .db
            .raw(&format!(
                "SELECT zone_id, 0 AS instance_id, COUNT(id) AS player_count FROM {cd} \
                 WHERE zone_instance = 0 AND zone_id = {zone_id} AND last_login >= UNIX_TIMESTAMP(NOW()) - 600 \
                 GROUP BY zone_id ORDER BY zone_id, player_count DESC"
            ))
            .await
            .iter()
            .map(|r| Shard { zone_id: n(r, 0) as u32, instance_id: 0, player_count: n(r, 2) })
            .collect();
        if out.is_empty() {
            out.push(Shard {
                zone_id,
                instance_id: 0,
                player_count: 0,
            });
        }
        let il = self.db.t("instance_list");
        let rows = self
            .db
            .raw(&format!(
                "SELECT i.id AS instance_id, i.zone AS zone_id, COUNT(c.id) AS player_count FROM {il} i \
                 LEFT JOIN {cd} c ON i.zone = c.zone_id AND i.id = c.zone_instance \
                 AND c.last_login >= UNIX_TIMESTAMP(NOW()) - 600 \
                 AND (i.start_time + i.duration >= UNIX_TIMESTAMP(NOW()) OR i.never_expires = 0) \
                 AND i.duration = {SHARD_INSTANCE_DURATION} \
                 WHERE i.zone IS NOT NULL AND i.zone = {zone_id} GROUP BY i.id, i.zone, i.version ORDER BY i.id ASC"
            ))
            .await;
        out.extend(rows.iter().map(|r| Shard {
            instance_id: n(r, 0) as u32,
            zone_id: n(r, 1) as u32,
            player_count: n(r, 2),
        }));
        out
    }

    fn shard_limit(&self, zone_id: u32, version: u32) -> i32 {
        self.store
            .zone_with_fallback(&self.rules, zone_id, version as i32)
            .map_or(0, |z| z.shard_at_player_count)
    }

    /// GetOrSaveSaylink + Saylink::Silent
    pub(crate) async fn shard_link(&self, phrase: &str, text: &str) -> String {
        let t = self.db.t("saylink");
        let esc = phrase.replace('\\', "\\\\").replace('\'', "\\'");
        let find = || async {
            self.db
                .raw(&format!(
                    "SELECT id FROM {t} WHERE phrase = '{esc}' LIMIT 1"
                ))
                .await
                .first()
                .and_then(|r| crate::db::cell(r, 0))
                .and_then(|v| v.parse::<u32>().ok())
        };
        let id = match find().await {
            Some(i) => i,
            None => {
                self.db
                    .raw(&format!("INSERT INTO {t} (phrase) VALUES ('{esc}')"))
                    .await;
                find().await.unwrap_or(0)
            }
        };
        crate::inventory::quest_saylink(id, true, text)
    }

    /// `Client::ShowZoneShardMenu`
    pub async fn show_zone_shard_menu(&mut self, id: u16) {
        let Some((zone_id, instance_id, version, long)) = self.zone.as_ref().map(|z| {
            (
                z.zone_id,
                z.instance_id,
                u32::from(z.instance_version),
                z.long_name.clone(),
            )
        }) else {
            return;
        };
        let limit = self.shard_limit(zone_id, version);
        if limit == 0 {
            return;
        }
        let results = self.shard_counts(zone_id).await;
        if results.is_empty() {
            self.gm_msg(id, "No zone shards found.");
            return;
        }
        self.gm_msg(id, "Available Zone Shards:");
        for (i, e) in results.iter().enumerate() {
            let mut link = self
                .shard_link(
                    &format!(
                        "#zoneshard {} {}",
                        e.zone_id,
                        if e.instance_id == 0 {
                            -1
                        } else {
                            e.instance_id as i64
                        }
                    ),
                    "Teleport",
                )
                .await;
            let mut yours = "";
            if e.zone_id == zone_id && e.instance_id == instance_id {
                link = "Teleport".into();
                yours = " (Yours)";
            }
            self.gm_msg(
                id,
                &format!(
                    " --> [{link}] #{} {long} ({}) [{}/{limit}] players {yours}",
                    i + 1,
                    e.instance_id,
                    e.player_count
                ),
            );
        }
    }

    /// `#zoneshard [zone] [instance_id]`
    pub(crate) async fn cmd_zone_shard(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            if !self.rules.b("Zone:ZoneShardQuestMenuOnly") {
                self.show_zone_shard_menu(id).await;
            }
            return;
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.vitals.aggro_count > 0)
        {
            self.gm_msg(id, "You cannot request a shard change while in combat.");
            return;
        }
        let zone_id = to_int(&sep.a(1)) as u32;
        let Some((cur_zone, cur_inst)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
        else {
            return;
        };
        if zone_id != 0 && self.store.zone_name(zone_id).is_none() {
            self.gm_msg(id, &format!("Could not find zone by id [{zone_id}]"));
            return;
        }
        if self.shard_limit(zone_id, 0) == 0 {
            self.gm_msg(id, "Zone does not have sharding enabled.");
            return;
        }
        // the C++ reads arg[2] as a big int: nothing typed is 0
        let instance_id = if sep.argnum >= 2 {
            to_int(&sep.a(2))
        } else {
            0
        };
        if instance_id < -1 {
            self.gm_msg(id, "You must enter a valid Instance ID.");
            return;
        }
        if zone_id == cur_zone && i64::from(cur_inst) == instance_id {
            self.gm_msg(id, "You are already in this shard.");
            return;
        }
        if zone_id != cur_zone {
            self.gm_msg(
                id,
                "You must request a shard change from the zone you are currently in.",
            );
            return;
        }
        if self.shard_counts(cur_zone).await.len() <= 1 {
            self.gm_msg(id, "No shards found.");
            return;
        }
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if instance_id > 0 {
            let iid = instance_id as u16;
            if !self.db.check_instance_exists(iid).await {
                self.gm_msg(id, &format!("Instance ID {instance_id} does not exist."));
                return;
            }
            let iz = self.db.get_instance_zone_id(iid).await;
            if iz == 0 {
                self.gm_msg(
                    id,
                    &format!("Instance ID {instance_id} not found or zone is set to null."),
                );
                return;
            }
            if iz != zone_id {
                self.gm_msg(
                    id,
                    &format!("Instance Zone ID {instance_id} does not match zone ID {zone_id}."),
                );
                return;
            }
            if !self.db.check_instance_by_char_id(iid, cid).await {
                self.db.add_client_to_instance(iid, cid).await;
            }
            if !self.db.verify_instance_alive(iid, cid, &self.rules).await {
                self.gm_msg(id, &format!("Instance ID {instance_id} expired."));
                return;
            }
        }
        let pos = self
            .entity
            .clients
            .get(&id)
            .map_or([0.0; 4], |c| c.position);
        // a -1 is the public copy (ProcessMovePC turns it into 0 after the shard choice)
        self.move_pc(id, zone_id, instance_id.max(0) as u32, pos);
        if instance_id == -1
            && let Some(c) = self.cl(id)
        {
            c.shard_skip = true;
        }
    }

    /// `Client::ProcessMovePC`'s zone sharding: the instance id a client entering `zone_id` (instance 0) gets.
    /// Returns the instance to use (0 when the zone has no sharding).
    pub async fn pick_shard(&mut self, id: u16, zone_id: u32, version: u32) -> u32 {
        let limit = self.shard_limit(zone_id, version);
        if limit <= 0 {
            return 0;
        }
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let name = self
            .entity
            .clients
            .get(&id)
            .map(|c| latin1_decode(&c.name))
            .unwrap_or_default();
        for e in self.shard_counts(zone_id).await {
            if e.player_count < i64::from(limit) {
                if e.instance_id != 0 {
                    self.db
                        .add_client_to_instance(e.instance_id as u16, cid)
                        .await;
                }
                crate::log!(
                    Zoning,
                    "Client [{name}] attempting zone to sharded zone > instance_id [{}] zone ({zone_id})",
                    e.instance_id
                );
                return e.instance_id;
            }
        }
        let Some(new_id) = self.db.get_unused_instance_id(&self.rules).await else {
            return 0;
        };
        self.db
            .create_instance(new_id, zone_id, version, SHARD_INSTANCE_DURATION)
            .await;
        self.db.add_client_to_instance(new_id, cid).await;
        crate::log!(
            Zoning,
            "Client [{name}] creating new sharded zone > instance_id [{new_id}] zone ({zone_id})"
        );
        u32::from(new_id)
    }
}
