//! More GM commands (zone/gm_commands/*.cpp, upstream 1d9cb5c): #faction, #factionassociation,
//! #zoneinstance. Messages that carry a saylink are plain text here.

use crate::Server;
use crate::gmcmd::{Sep, to_float, to_int};
use crate::gmcmd_cmds::Tgt;

/// Strings::Escape for the one place a GM's text goes into a LIKE
fn sql_text(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

impl Server {
    pub(crate) async fn run_command_rest2(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_faction" => self.cmd_faction(id, sep).await,
            "command_faction_association" => self.cmd_faction_association(id, sep).await,
            "command_zone_instance" => self.cmd_zone_instance(id, sep).await,
            "command_zone_shard" => Box::pin(self.cmd_zone_shard(id, sep)).await,
            "command_picklock" => self.cmd_ldon_chest(id, "picklock").await,
            "command_disarmtrap" => self.cmd_ldon_chest(id, "disarmtrap").await,
            "command_sensetrap" => self.cmd_ldon_chest(id, "sensetrap").await,
            _ => return false,
        }
        true
    }

    fn faction_name_of(&self, faction_id: i32) -> String {
        self.combat_data
            .faction_names
            .get(&faction_id)
            .cloned()
            .unwrap_or_default()
    }

    async fn cmd_faction(&mut self, id: u16, sep: &Sep) {
        use crate::inventory::chat_color::{RED, YELLOW};
        if sep.argnum == 0 {
            for m in [
                "Usage: #faction review [Search Criteria | All] - Review Targeted Player's Faction Hits",
                "Usage: #faction reset [Faction ID] - Reset Targeted Player's Faction to Base Faction Value",
                "Usage: #faction view - Displays Target NPC's Primary Faction",
            ] {
                self.gm_msg(id, m);
            }
            return;
        }
        let filter = sep.a(2).to_lowercase();
        let sub = sep.a(1);
        let target = self.gm_target(id);
        if sub.eq_ignore_ascii_case("review") {
            let Some(Tgt::Client(t)) = target else {
                if let Some(c) = self.cl(id) {
                    c.message(RED, "Player Target Required for faction review");
                }
                return;
            };
            let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
            let (fl, fv) = (self.db.t("faction_list"), self.db.t("faction_values"));
            let query = if filter == "all" {
                format!(
                    "SELECT id, `name`, current_value FROM {fl} INNER JOIN {fv} ON {fl}.id = {fv}.faction_id WHERE char_id = {cid}"
                )
            } else {
                format!(
                    "SELECT id, `name`, current_value FROM {fl} INNER JOIN {fv} ON {fl}.id = {fv}.faction_id WHERE `name` like '%{}%' and char_id = {cid}",
                    sql_text(&filter)
                )
            };
            // the hits still queued count
            if self.writer.flush(cid).await.is_err() {
                self.gm_msg(id, "Not done: the character's saves are not written yet.");
                return;
            }
            let rows = self.db.raw_ok(&query).await.unwrap_or_default();
            if rows.is_empty() {
                if let Some(c) = self.cl(id) {
                    c.message(YELLOW, "No faction hits found. All are at base level.");
                }
                return;
            }
            let text = |v: &Option<Vec<u8>>| {
                String::from_utf8_lossy(v.as_deref().unwrap_or(b"")).into_owned()
            };
            let mut found = 0u32;
            for r in &rows {
                found += 1;
                let fid = crate::strings::to_unsigned_int(&text(&r[0]));
                self.gm_msg(
                    id,
                    &format!(
                        "Faction {found} | Name: {} ({fid}) Value: {} [#faction reset {fid}]",
                        text(&r[1]),
                        text(&r[2])
                    ),
                );
            }
            let what = if found == 1 {
                "A Faction was".to_string()
            } else {
                format!("{found} Factions were")
            };
            self.gm_msg(id, &format!("{what} found."));
        } else if sub.eq_ignore_ascii_case("reset") {
            if filter.is_empty() {
                self.gm_msg(
                    id,
                    "Usage: #faction reset [Faction ID] - Reset Targeted Player's Faction to Base Faction Value",
                );
                return;
            }
            let Some(Tgt::Client(t)) = target else {
                self.gm_msg(id, "You must target a PC for this command.");
                return;
            };
            let calm = |s: &Self, who: u16| {
                !s.is_feigned(who)
                    && s.entity
                        .npcs
                        .values()
                        .all(|n| !n.combat.hate.ids().any(|h| h == who))
            };
            if !(calm(self, id) || calm(self, t)) {
                self.gm_msg(
                    id,
                    "You cannot reset factions while you or your target is in combat or feigned.",
                );
                return;
            }
            let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
            let faction_id = crate::strings::to_unsigned_int(&filter) as i32;
            // a faction hit still queued would undo the reset
            if self.writer.flush(cid).await.is_err() {
                self.gm_msg(id, "Not done: the character's saves are not written yet.");
                return;
            }
            // ZoneDatabase::SetCharacterFactionLevel(char, faction, 0, 0)
            let sql = format!(
                "INSERT INTO `{}` (`char_id`, `faction_id`, `current_value`, `temp`) VALUES ({cid}, {faction_id}, 0, 0) ON DUPLICATE KEY UPDATE `current_value`=0,`temp`=0",
                self.db.t("faction_values")
            );
            let name = self.faction_name_of(faction_id);
            let who = String::from_utf8_lossy(&self.mob_clean_name_bytes(t).unwrap_or_default())
                .into_owned();
            if self.db.raw_ok(&sql).await.is_some() {
                if let Some(c) = self.cl(t) {
                    c.combat.factions.insert(faction_id, 0);
                }
                self.gm_msg(
                    id,
                    &format!("Faction Reset | {name} ({faction_id}) was reset for {who}."),
                );
            } else {
                self.gm_msg(
                    id,
                    &format!(
                        "Faction Reset Failed | {name} ({faction_id}) was unable to be reset for {who}."
                    ),
                );
            }
        } else if sub.eq_ignore_ascii_case("view")
            && let Some(Tgt::Npc(n)) = target
        {
            let f = self.primary_faction_of(n);
            let d = self.target_desc(id, Tgt::Npc(n), false);
            self.gm_msg(
                id,
                &format!(
                    "{d} has a Primary Faction of {} ({f}).",
                    self.faction_name_of(f)
                ),
            );
        }
    }

    async fn cmd_faction_association(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(1) || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #factionassociation <factionid> <amount>");
            self.gm_msg(id, "  Defaults to self, unless target is also a client.");
            return;
        }
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        self.reward_faction(t, to_int(&sep.a(1)) as i32, to_int(&sep.a(2)) as i32)
            .await;
    }

    async fn cmd_zone_instance(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #zoneinstance [Instance ID] [X] [Y] [Z]");
            return;
        }
        let instance_id = to_int(&sep.a(1)) as u32;
        if instance_id == 0 {
            self.gm_msg(id, "You must enter a valid Instance ID.");
            return;
        }
        // the C++ passes a uint16 to these
        let iid = instance_id as u16;
        if !self.db.check_instance_exists(iid).await {
            self.gm_msg(id, &format!("Instance ID {instance_id} does not exist."));
            return;
        }
        let zone_id = self.db.get_instance_zone_id(iid).await;
        if zone_id == 0 {
            self.gm_msg(
                id,
                &format!("Instance ID {instance_id} not found or zone is set to null."),
            );
            return;
        }
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if !self.db.check_instance_by_char_id(iid, cid).await {
            self.db.add_client_to_instance(iid, cid).await;
        }
        if !self.db.verify_instance_alive(iid, cid, &self.rules).await {
            self.gm_msg(id, &format!("Instance ID {instance_id} expired."));
            return;
        }
        let n = |i: usize| {
            if sep.is_number(i) {
                to_float(&sep.a(i))
            } else {
                0.0
            }
        };
        let mode = if sep.is_number(2) {
            crate::client::ZoneMode::ZoneSolicited
        } else {
            crate::client::ZoneMode::ZoneToSafeCoords
        };
        self.zone_pc(id, zone_id, instance_id, [n(2), n(3), n(4), 0.0], 0, mode);
    }
}

// ---- world and account commands (appended to gmcmd_rest2.rs) ---------------------------------

/// strn0cpy into a fixed field
fn put(buf: &mut [u8], at: usize, s: &str) {
    let b = eq_db_repos::latin1_encode(s);
    let n = b.len().min(63);
    buf[at..at + n].copy_from_slice(&b[..n]);
}

impl Server {
    pub(crate) async fn run_command_rest3(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_kick" => self.cmd_kick(id, sep),
            "command_ban" => self.cmd_ban(id, sep).await,
            "command_ipban" => self.cmd_ipban(id, sep).await,
            "command_revoke" => self.cmd_revoke(id, sep).await,
            "command_suspend" => self.cmd_suspend(id, sep).await,
            "command_zoneshutdown" => self.cmd_zoneshutdown(id, sep).await,
            "command_zonebootup" => self.cmd_zonebootup(id, sep),
            _ => return false,
        }
        true
    }

    /// ServerKickPlayer_Struct { adminname[64], adminrank i16, name[64], account_id u32 }
    fn send_kick_player(&mut self, id: u16, name: &str) {
        let (admin, rank) = self
            .entity
            .clients
            .get(&id)
            .map_or((vec![], 0), |c| (c.name.clone(), c.admin));
        let mut p = vec![0u8; 134];
        put(&mut p, 0, &String::from_utf8_lossy(&admin));
        p[64..66].copy_from_slice(&rank.to_le_bytes());
        put(&mut p, 66, name);
        self.world.send(crate::worldops::OP_KICK_PLAYER, &p);
    }

    fn cmd_kick(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #kick [Character Name]");
            return;
        }
        let name = sep.a(1);
        let me = self.entity.clients.get(&id).map_or(0, |c| c.admin);
        if let Some(t) = self.entity.by_name(name.as_bytes()) {
            if self.entity.clients.get(&t).is_some_and(|c| c.admin <= me) {
                if let Some(c) = self.cl(t) {
                    c.queue(eq_rof2::ops::OP_GMKick, vec![]);
                    c.kick("Ordered kicked by command");
                }
                self.gm_msg(id, &format!("{name} has been kicked from the server."));
            }
        } else if !self.world.connected() {
            self.gm_msg(id, "The world server is currently disconnected.");
        } else {
            self.send_kick_player(id, &name);
        }
    }

    /// Database::GetAccountIDByChar(name): (account id, character id), 0 when there is none
    async fn account_of_char(&self, name: &str) -> u32 {
        let sql = format!(
            "SELECT account_id FROM `{}` WHERE name = '{}' LIMIT 1",
            self.db.t("character_data"),
            sql_text(name)
        );
        self.db
            .raw(&sql)
            .await
            .first()
            .and_then(|r| r[0].as_deref())
            .map_or(0, |v| {
                crate::strings::to_unsigned_int(&String::from_utf8_lossy(v))
            })
    }

    async fn cmd_ban(&mut self, id: u16, sep: &Sep) {
        const USAGE: &str = "Usage: #ban [Character Name] [Reason]";
        if sep.argnum < 2 {
            self.gm_msg(id, USAGE);
            return;
        }
        let name = sep.a(1);
        let reason = sep.plus(2);
        if name.is_empty() || reason.is_empty() {
            self.gm_msg(id, USAGE);
            return;
        }
        let account_id = self.account_of_char(&name).await;
        if account_id == 0 {
            self.gm_msg(id, &format!("Character {name} does not exist."));
            return;
        }
        let sql = format!(
            "UPDATE {} SET status = -2, ban_reason = '{}' WHERE id = {account_id}",
            self.db.t("account"),
            sql_text(&reason)
        );
        if !self.gm_write(id, &sql).await {
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Account ID {account_id} with the character {name} has been banned for the following reason: \"{reason}\""
            ),
        );
        // ServerFlagUpdate_Struct { account_id u32, admin i16 }
        let mut f = account_id.to_le_bytes().to_vec();
        f.extend((-2i16).to_le_bytes());
        f.extend([0, 0]);
        self.world.send(crate::worldops::OP_FLAG_UPDATE, &f);
        if let Some(t) = self.entity.by_name(name.as_bytes()) {
            if let Some(c) = self.cl(t) {
                c.world_kick();
            }
            return;
        }
        self.send_kick_player(id, &name);
    }

    async fn cmd_ipban(&mut self, id: u16, sep: &Sep) {
        let ip = sep.a(1);
        if sep.argnum == 0 || ip.is_empty() {
            self.gm_msg(id, "Usage: #ipban [IP]");
            return;
        }
        let who = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let sql = format!(
            "INSERT INTO {} SET `ip_address` = '{}', `notes` = '{}'",
            self.db.t("banned_ips"),
            sql_text(&ip),
            sql_text(&who)
        );
        if self.db.raw_ok(&sql).await.is_some() {
            self.gm_msg(id, &format!("IP '{ip}' has been successfully banned."));
        } else {
            self.gm_msg(
                id,
                &format!(
                    "IP '{ip}' has failed to be banned, the IP address may already be in the table."
                ),
            );
        }
    }

    async fn cmd_revoke(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #revoke [Character Name] [0|1]");
            return;
        }
        let name = sep.a(1);
        let account_id = self.account_of_char(&name).await;
        if account_id == 0 {
            self.gm_msg(id, &format!("Character {name} does not exist."));
            return;
        }
        let revoked = to_int(&sep.a(2)) != 0;
        let sql = format!(
            "UPDATE {} SET revoked = {} WHERE id = {account_id}",
            self.db.t("account"),
            u8::from(revoked)
        );
        if !self.gm_write(id, &sql).await {
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "{} character {name} on account ID {account_id}.",
                if revoked { "Revoking" } else { "Unrevoking" }
            ),
        );
        if let Some(t) = self.entity.by_account_id(account_id) {
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(id, &format!("Found {d} in this zone."));
            if let Some(c) = self.cl(t) {
                c.revoked = revoked;
            }
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Attempting to {} {name}.",
                if revoked { "revoked" } else { "unrevoke" }
            ),
        );
        // RevokeStruct { adminname[64], name[64], toggle u8 }
        let who = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let mut p = vec![0u8; 129];
        put(&mut p, 0, &who);
        put(&mut p, 64, &name);
        p[128] = u8::from(revoked);
        self.world.send(crate::worldops::OP_REVOKE, &p);
    }

    async fn cmd_suspend(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #suspend [Character Name] [Days] [Reason]");
            self.gm_msg(
                id,
                "Note: Specify 0 days to lift a suspension, reason is not required when removing a suspension",
            );
            return;
        }
        let name = sep.a(1);
        let sql = format!(
            "SELECT id, account_id FROM `{}` WHERE name = '{}' LIMIT 1",
            self.db.t("character_data"),
            sql_text(&name)
        );
        let num = |v: &Option<Vec<u8>>| {
            crate::strings::to_unsigned_int(&String::from_utf8_lossy(v.as_deref().unwrap_or(b"")))
        };
        let rows = self.db.raw(&sql).await;
        let (char_id, account_id) = rows.first().map_or((0, 0), |r| (num(&r[0]), num(&r[1])));
        if char_id == 0 {
            self.gm_msg(id, &format!("Character '{name}' does not exist."));
            return;
        }
        let acc = self
            .db
            .raw(&format!(
                "SELECT id, name FROM {} WHERE id = {account_id}",
                self.db.t("account")
            ))
            .await;
        let Some(acc) = acc.first() else {
            self.gm_msg(
                id,
                &format!("Character '{name}' is not attached to an account."),
            );
            return;
        };
        let acc_name = String::from_utf8_lossy(acc[1].as_deref().unwrap_or(b"")).into_owned();
        let days = to_int(&sep.a(2)) as u32;
        let suspend = days != 0;
        let reason = if sep.argnum >= 3 {
            sep.plus(3)
        } else {
            String::new()
        };
        let until = if suspend {
            crate::unix_now() + i64::from(days) * 86400
        } else {
            0
        };
        let sql = format!(
            "UPDATE {} SET status = {}, suspendeduntil = FROM_UNIXTIME({until}), suspend_reason = '{}' WHERE id = {account_id}",
            self.db.t("account"),
            if suspend { -1 } else { 0 },
            if suspend {
                sql_text(&reason)
            } else {
                String::new()
            }
        );
        if self.db.raw_ok(&sql).await.is_none() {
            self.gm_msg(
                id,
                &format!(
                    "Failed to {}suspend {name}.",
                    if suspend { "" } else { "un" }
                ),
            );
            return;
        }
        let what = if suspend {
            format!(
                "has been suspended for {days} day{}",
                if days != 1 { "s" } else { "" }
            )
        } else {
            "is no longer suspended".to_string()
        };
        self.gm_msg(
            id,
            &format!("Account {acc_name} ({account_id}) with the character {name} {what}."),
        );
        if suspend {
            if let Some(t) = self.entity.by_name(name.as_bytes()) {
                if let Some(c) = self.cl(t) {
                    c.world_kick();
                }
                return;
            }
            self.send_kick_player(id, &name);
        }
    }

    /// ServerZoneStateChange_Struct { zone_server_id u32, zone_id u32, instance_id u16, is_static u8, admin_name[64] }
    fn send_zone_state_change(
        &mut self,
        id: u16,
        op: u16,
        (server_id, zone_id, instance_id, is_static): (u32, u32, u16, bool),
    ) {
        let who = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).into_owned())
            .unwrap_or_default();
        let mut p = vec![0u8; 75];
        p[0..4].copy_from_slice(&server_id.to_le_bytes());
        p[4..8].copy_from_slice(&zone_id.to_le_bytes());
        p[8..10].copy_from_slice(&instance_id.to_le_bytes());
        p[10] = u8::from(is_static);
        put(&mut p, 11, &who);
        self.world.send(op, &p);
    }

    async fn cmd_zoneshutdown(&mut self, id: u16, sep: &Sep) {
        const USAGE: [&str; 2] = [
            "Usage: #zoneshutdown instance [Instance ID]",
            "Usage: #zoneshutdown zone [Zone ID|Zone Short Name]",
        ];
        let is_instance = sep.a(1).eq_ignore_ascii_case("instance");
        let is_zone = sep.a(1).eq_ignore_ascii_case("zone");
        if sep.argnum < 2 || (!is_instance && !is_zone) {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        if !self.world.connected() {
            self.gm_msg(id, "World server disconnected.");
            return;
        }
        let (mut zone_id, mut instance_id) = (0u32, 0u16);
        let message = if is_instance {
            instance_id = if sep.is_number(2) {
                to_int(&sep.a(2)) as u16
            } else {
                0
            };
            if !self.db.check_instance_exists(instance_id).await {
                self.gm_msg(id, &format!("Instance ID '{instance_id}' does not exist."));
                return;
            }
            format!("Instance ID {instance_id}")
        } else {
            zone_id = if sep.is_number(2) {
                to_int(&sep.a(2)) as u32
            } else {
                self.store.zone_id(&sep.a(2))
            };
            if zone_id == 0 {
                self.gm_msg(id, &format!("Zone '{}' does not exist.", sep.a(1)));
                return;
            }
            let long = self
                .store
                .zone_long_name(zone_id)
                .unwrap_or_default()
                .to_string();
            format!("{long} (ID {zone_id})")
        };
        self.gm_msg(id, &format!("Attempting to shut down {message}."));
        self.send_zone_state_change(
            id,
            crate::worldops::OP_ZONE_SHUTDOWN,
            (0, zone_id, instance_id, false),
        );
    }

    fn cmd_zonebootup(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #zonebootup [Zone Server ID] [Zone ID|Zone Short Name] [Instance ID]",
            );
            return;
        }
        if !self.world.connected() {
            self.gm_msg(id, "World server disconnected.");
            return;
        }
        let server_id = to_int(&sep.a(1)) as u32;
        let zone_id = if sep.is_number(2) {
            to_int(&sep.a(2)) as u32
        } else {
            self.store.zone_id(&sep.a(2))
        };
        let is_static = sep.argnum > 2 && sep.a(3).eq_ignore_ascii_case("static");
        let instance_id = if sep.argnum > 3 {
            to_int(&sep.a(4)) as u16
        } else {
            0
        };
        if zone_id == 0 {
            self.gm_msg(id, &format!("Zone '{}' does not exist.", sep.a(1)));
            return;
        }
        self.send_zone_state_change(
            id,
            crate::worldops::OP_ZONE_BOOTUP,
            (server_id, zone_id, instance_id, is_static),
        );
    }
}

// ---- LDoN chest commands ----------------------------------------------------------------------

impl Server {
    /// #picklock, #disarmtrap, #sensetrap: the checks of the command, then the chest handler that the
    /// client opcodes use (its own skill and range checks pass here)
    async fn cmd_ldon_chest(&mut self, id: u16, which: &str) {
        const SKILL_SENSE_TRAPS: usize = 62;
        const SKILL_DISARM_TRAPS: usize = 17;
        const SKILL_PICK_LOCK: usize = 35;
        let Some(Tgt::Npc(n)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target an NPC to use this command.");
            return;
        };
        let (skill, none) = match which {
            "picklock" => (SKILL_PICK_LOCK, "You do not have the Pick Lock skill."),
            "disarmtrap" => (SKILL_DISARM_TRAPS, "You do not have the Disarm Trap skill."),
            _ => (SKILL_SENSE_TRAPS, "You do not have the Sense Traps skill."),
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let skills = c.pp.skills;
        let have = skills.get(skill).copied().unwrap_or(0) > 0;
        if !have {
            self.gm_msg(id, none);
            return;
        }
        let (me, there) = (c.position, self.gm_position(Tgt::Npc(n)));
        let (dx, dy) = (me[0] - there[0], me[1] - there[1]);
        let far = dx * dx + dy * dy > self.rules.i("Adventure:LDoNTrapDistanceUse") as f32;
        if far {
            let d = if which == "disarmtrap" {
                self.mob_clean_name(n)
            } else {
                self.target_desc(id, Tgt::Npc(n), false)
            };
            self.gm_msg(id, &format!("{d} is too far away."));
            // #sensetrap has no return here upstream and goes on
            if which != "sensetrap" {
                return;
            }
        }
        match which {
            "picklock" => self.handle_ldon_pick_lock(id).await,
            "disarmtrap" => self.handle_ldon_disarm_traps(id).await,
            _ => self.handle_ldon_sense_traps(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn faction_usage_view_and_association() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#faction").await.len(), 3);
        assert_eq!(
            run(&mut s, a, "#faction review all").await,
            ["Player Target Required for faction review"]
        );
        assert_eq!(
            run(&mut s, a, "#faction reset").await,
            [
                "Usage: #faction reset [Faction ID] - Reset Targeted Player's Faction to Base Faction Value"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#faction reset 5").await,
            ["You must target a PC for this command."]
        );
        assert_eq!(run(&mut s, a, "#factionassociation 1").await.len(), 2);
    }

    #[tokio::test]
    async fn zone_instance_checks() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#zoneinstance").await,
            ["Usage: #zoneinstance [Instance ID] [X] [Y] [Z]"]
        );
        assert_eq!(
            run(&mut s, a, "#zoneinstance 0").await,
            ["You must enter a valid Instance ID."]
        );
        assert_eq!(
            run(&mut s, a, "#zoneinstance 77").await,
            ["Instance ID 77 does not exist."]
        );
    }
}
