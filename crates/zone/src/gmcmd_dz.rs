//! #instance and #dz (zone/gm_commands/instance.cpp, dz.cpp). Messages that carry a saylink
//! ("zone", the leader name) are plain text here. #dz makeleader acts on this zone's cache and
//! the database (the Rust world has no expedition request to forward).

use crate::Server;
use crate::db::cell;
use crate::gmcmd::Sep;
use crate::strings::seconds_to_time;

fn dz_type_name(kind: u8) -> &'static str {
    match kind {
        1 => "Expedition",
        2 => "Tutorial",
        3 => "Task",
        4 => "Mission",
        5 => "Quest",
        _ => "Unknown",
    }
}

fn hms(seconds: i64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn u(s: &str) -> u32 {
    s.trim().parse::<f64>().map_or(0, |v| v.max(0.0) as u32)
}

const INSTANCE_USAGE: [&str; 5] = [
    "Usage: #instance create [Zone ID|Zone Short Name] [Version] [Duration]",
    "Usage: #instance destroy [Instance ID]",
    "Usage: #instance add [Instance ID] [Name]",
    "Usage: #instance remove [Instance ID] [Name]",
    "Usage: #instance list [Name]",
];

impl Server {
    /// Database::GetCharacterID (the flush makes a character just created visible)
    async fn gm_character_id(&self, name: &str) -> u32 {
        if name.is_empty() {
            return 0;
        }
        self.char_info_by_name(name).await.map_or(0, |c| c.char_id)
    }

    /// The client targeted, else the caller (command_instance's `target`)
    fn gm_instance_target(&self, id: u16) -> u16 {
        self.entity
            .clients
            .get(&id)
            .and_then(|c| c.combat.target)
            .filter(|t| self.entity.clients.contains_key(t))
            .unwrap_or(id)
    }

    fn gm_target_description(&self, from: u16, t: u16) -> String {
        if t == from {
            return "yourself".into();
        }
        let n = self
            .entity
            .clients
            .get(&t)
            .map_or_else(String::new, |c| eq_db_repos::latin1_decode(&c.name));
        format!("{n} ({t})")
    }

    pub(crate) async fn cmd_instance(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Server| {
            for l in INSTANCE_USAGE {
                s.gm_msg(id, l);
            }
        };
        if sep.argnum == 0 {
            usage(self);
            return;
        }
        let target = self.gm_instance_target(id);
        let sub = sep.a(1).to_ascii_lowercase();
        match sub.as_str() {
            "add" | "remove" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, &format!("#instance {sub} [Instance ID] [Name]"));
                    return;
                }
                let instance_id = u(&sep.a(2)) as u16;
                let character_id = self.gm_character_id(&sep.a(3)).await;
                if instance_id == 0 || character_id == 0 {
                    self.gm_msg(id, "You must enter a valid Instance ID and player name.");
                    return;
                }
                if !self.db.check_instance_exists(instance_id).await {
                    self.gm_msg(id, &format!("Instance ID {instance_id} does not exist."));
                    return;
                }
                let who = self.gm_target_description(id, target);
                if sub == "remove" {
                    let ok = self
                        .db
                        .remove_client_from_instance(instance_id, character_id)
                        .await;
                    let m = if ok {
                        format!("Removed {who} from Instance ID {instance_id}.")
                    } else {
                        format!("Failed to remove {who} from Instance ID {instance_id}.")
                    };
                    self.gm_msg(id, &m);
                    return;
                }
                let zone_id = self.db.get_instance_zone_id(instance_id).await;
                let version = self.db.get_instance_version(instance_id).await;
                let current = self
                    .db
                    .get_instance_id(zone_id, character_id, i16::from(version))
                    .await;
                let m = if current == 0 {
                    if self
                        .db
                        .add_client_to_instance(instance_id, character_id)
                        .await
                    {
                        format!("Added {who} to Instance ID {instance_id}.")
                    } else {
                        format!("Failed to add {who} to Instance ID {instance_id}.")
                    }
                } else {
                    let same = if current != instance_id {
                        format!("which has the same zone and version as Instance ID {instance_id}")
                    } else {
                        String::new()
                    };
                    format!("Client was already saved to Instance ID {current}{same}.")
                };
                self.gm_msg(id, &m);
            }
            "create" => {
                if !sep.is_number(3) || !sep.is_number(4) {
                    self.gm_msg(id, INSTANCE_USAGE[0]);
                    return;
                }
                let zone_id = if sep.is_number(2) {
                    u(&sep.a(2))
                } else {
                    self.store.zone_id(&sep.a(2))
                };
                let (version, duration) = (u(&sep.a(3)), u(&sep.a(4)));
                if self.store.zone_name(zone_id).is_none_or(str::is_empty) {
                    self.gm_msg(
                        id,
                        &format!("Zone ID {zone_id} was not found by the server."),
                    );
                    return;
                }
                let Some(instance_id) = self.db.get_unused_instance_id(&self.rules).await else {
                    self.gm_msg(id, "Server was unable to find a free instance id.");
                    return;
                };
                if !self
                    .db
                    .create_instance(instance_id, zone_id, version, duration)
                    .await
                {
                    self.gm_msg(id, "Server was unable to create a new instance.");
                    return;
                }
                let long = self.store.zone_long_name(zone_id).unwrap_or("").to_string();
                let v = if version != 0 {
                    format!(" Version: {version}")
                } else {
                    String::new()
                };
                self.gm_msg(
                    id,
                    &format!("Instance {instance_id} Created | Zone: {long} ({zone_id}){v}"),
                );
                self.gm_msg(
                    id,
                    &format!(
                        "Instance {instance_id} Created |  Duration: {} ({duration})",
                        seconds_to_time(i64::from(duration))
                    ),
                );
            }
            "destroy" => {
                if !sep.is_number(2) {
                    self.gm_msg(id, "#instance destroy [Instance ID]");
                    return;
                }
                let instance_id = u(&sep.a(2)) as u16;
                if !self.db.check_instance_exists(instance_id).await {
                    self.gm_msg(id, &format!("Instance ID {instance_id} does not exist."));
                    return;
                }
                self.db.delete_instance(instance_id, &self.rules).await;
                self.gm_msg(id, &format!("Instance ID {instance_id} Deleted."));
            }
            "list" => {
                let mut character_id = self.gm_character_id(&sep.a(2)).await;
                if character_id == 0 {
                    character_id = self
                        .entity
                        .clients
                        .get(&target)
                        .map_or(0, |c| c.character_id);
                }
                self.cmd_instance_list(id, character_id).await;
            }
            // "help" and anything else
            _ => usage(self),
        }
    }

    /// ZoneDatabase::ListAllInstances
    async fn cmd_instance_list(&mut self, id: u16, character_id: u32) {
        let t = |n: &str| self.db.t(n);
        let rows = self
            .db
            .raw_ok(&format!(
                "SELECT {il}.id, zone, version, start_time, duration, never_expires FROM {il} \
                 JOIN {ilp} ON {il}.id = {ilp}.id WHERE {ilp}.charid = {character_id}",
                il = t("instance_list"),
                ilp = t("instance_list_player")
            ))
            .await;
        let Some(rows) = rows else { return };
        let name = self
            .db
            .raw(&format!(
                "SELECT name FROM {} WHERE id = {character_id}",
                self.db.t("character_data")
            ))
            .await
            .first()
            .and_then(|r| cell(r, 0))
            .unwrap_or_default();
        let same = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.character_id == character_id);
        if name.is_empty() {
            self.gm_msg(
                id,
                &format!("Character ID '{character_id}' does not exist."),
            );
            return;
        }
        let who = if same {
            "You are".to_string()
        } else {
            format!("{name} ({character_id}) is")
        };
        if rows.is_empty() {
            self.gm_msg(id, &format!("{who} not in any Instances."));
            return;
        }
        self.gm_msg(id, &format!("{who} in the following Instances."));
        let now = crate::unix_now();
        for r in rows {
            let n = |i: usize| cell(&r, i).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            let (iid, zone_id, version) = (n(0), n(1) as u32, n(2));
            let remaining = n(3) + n(4) - now;
            let left = if n(5) != 0 {
                "Never".to_string()
            } else if remaining > 0 {
                seconds_to_time(remaining)
            } else {
                "Already Expired".to_string()
            };
            let long = self.store.zone_long_name(zone_id).unwrap_or("").to_string();
            let v = if version != 0 {
                format!(" Version: {version}")
            } else {
                String::new()
            };
            self.gm_msg(id, &format!("Instance {iid} | Zone: {long} ({zone_id}){v}"));
            self.gm_msg(id, &format!("Instance {iid} | Expires: {left}"));
        }
    }

    pub(crate) async fn cmd_dz(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1).to_ascii_lowercase();
        let now = crate::unix_now();
        match sub.as_str() {
            "cache" if sep.a(2).eq_ignore_ascii_case("reload") => {
                self.dz_cache_all().await;
                let n = self.dzs.len();
                self.gm_msg(id, &format!("Reloaded [{n}] dynamic zone(s) from database"));
            }
            "cache" => {}
            "destroy" if sep.is_number(2) => {
                let dz_id = u(&sep.a(2));
                if let Some(name) = self.dzs.get(&dz_id).map(|d| d.name.clone()) {
                    self.gm_msg(id, &format!("Destroying dz [{dz_id}] ({name})"));
                    self.dz_remove_all_members(dz_id).await;
                } else {
                    self.gm_msg(id, &format!("Failed to destroy dz [{}]", sep.a(3)));
                }
            }
            "list" => {
                let mut all: Vec<_> = self.dzs.values().cloned().collect();
                all.sort_by_key(|d| d.id);
                self.gm_msg(id, &format!("Total Dynamic Zones (cache): [{}]", all.len()));
                for d in all {
                    self.gm_msg(
                        id,
                        &format!(
                            "id: [{}] - [{}] - zone: [{}:{}:{}] members: [{}] expires: [{}] leader: [{}]",
                            d.id,
                            dz_type_name(d.kind),
                            d.zone_id,
                            d.instance_id,
                            d.version,
                            d.members.len(),
                            hms(i64::from(d.seconds_remaining(now))),
                            d.leader.name
                        ),
                    );
                }
            }
            "listdb" => {
                let t = |n: &str| self.db.t(n);
                let rows = self
                    .db
                    .raw(&format!(
                        "SELECT dz.id, dz.type, il.id, il.zone, il.version, il.start_time, il.duration, \
                         COUNT(m.character_id) FROM {dz} dz INNER JOIN {il} il ON dz.instance_id = il.id \
                         LEFT JOIN {m} m ON dz.id = m.dynamic_zone_id GROUP BY il.id ORDER BY dz.id",
                        dz = t("dynamic_zones"),
                        il = t("instance_list"),
                        m = t("dynamic_zone_members")
                    ))
                    .await;
                self.gm_msg(
                    id,
                    &format!("Total Dynamic Zones (database): [{}]", rows.len()),
                );
                let all = sep.a(2).eq_ignore_ascii_case("all");
                for r in rows {
                    let n = |i: usize| cell(&r, i).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    let expire = n(5) + n(6);
                    let expired = now > expire;
                    if !expired || all {
                        self.gm_msg(
                            id,
                            &format!(
                                "id: [{}] - [{}] - zone: [{}:{}:{}] members: [{}] expires: [{}]",
                                n(0),
                                dz_type_name(n(1) as u8),
                                n(3),
                                n(2),
                                n(4),
                                n(7),
                                hms((expire - now).max(0))
                            ),
                        );
                    }
                }
            }
            "lockouts" if sep.a(2).eq_ignore_ascii_case("remove") && !sep.a(3).is_empty() => {
                let (name, exp, event) = (sep.a(3), sep.a(4), sep.a(5));
                if event.is_empty() {
                    self.gm_msg(
                        id,
                        &format!(
                            "Removing [{}] lockouts on [{name}].",
                            if exp.is_empty() { "all" } else { &exp }
                        ),
                    );
                } else {
                    self.gm_msg(
                        id,
                        &format!("Removing [{exp}]:[{event}] lockout on [{name}]."),
                    );
                }
                let cid = self.gm_character_id(&name).await;
                if cid != 0 {
                    self.db
                        .dz_remove_character_lockouts(cid, &exp, &event)
                        .await;
                    if let Some(c) = self.dz_client_by_char(cid) {
                        self.dz_send_lockout_timers(c).await;
                    }
                }
            }
            "makeleader" if sep.is_number(2) && !sep.a(3).is_empty() => {
                let dz_id = u(&sep.a(2));
                if self.dzs.contains_key(&dz_id) {
                    // FormatName
                    let raw = sep.a(3).to_lowercase();
                    let mut name = raw.clone();
                    if let Some(f) = name.get_mut(..1) {
                        f.make_ascii_uppercase();
                    }
                    self.gm_msg(
                        id,
                        &format!("Setting expedition [{dz_id}] leader to [{name}]"),
                    );
                    let member = self
                        .dzs
                        .get(&dz_id)
                        .and_then(|d| d.member_by_name(&name))
                        .map(|m| m.id);
                    if let Some(m) = member {
                        self.dz_set_leader(dz_id, m).await;
                    }
                } else {
                    self.gm_msg(id, &format!("Failed to find expedition [{dz_id}]"));
                }
            }
            "unlock" if sep.is_number(2) => {
                let dz_id = u(&sep.a(2));
                if self.dzs.contains_key(&dz_id) {
                    self.gm_msg(id, &format!("Unlocking expedition dz [{dz_id}]"));
                    self.dz_set_locked(dz_id, false).await;
                } else {
                    self.gm_msg(id, &format!("Failed to find dz [{}]", sep.a(2)));
                }
            }
            _ => {
                for l in [
                    "#dz usage:",
                    "#dz cache reload - reload current zone cache from db (also reloads expedition cache)",
                    "#dz destroy <dz_id> - destroy dz globally (must be in cache)",
                    "#dz list - list dynamic zones in current zone cache",
                    "#dz listdb [all] - list dynamic zones in database -- 'all' includes expired",
                    "#dz lockouts remove <char_name> - delete all of character's expedition lockouts",
                    "#dz lockouts remove <char_name> \"<expedition_name>\" - delete lockouts by expedition",
                    "#dz lockouts remove <char_name> \"<expedition_name>\" \"<event_name>\" - delete expedition event lockout",
                    "#dz makeleader <dz_id> <character_name> - set new expedition leader",
                    "#dz unlock <dz_id> - unlock expedition",
                ] {
                    self.gm_msg(id, l);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};
    use crate::dz_db::{Dz, DzLoc, DzMember};

    fn gm() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Admin".to_vec();
        c.admin = 255;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    fn dz() -> Dz {
        Dz {
            id: 9,
            kind: 1,
            name: "Test Exp".into(),
            zone_id: 2,
            instance_id: 35,
            leader: DzMember {
                id: 1,
                name: "Lead".into(),
                status: 1,
            },
            members: vec![DzMember {
                id: 1,
                name: "Lead".into(),
                status: 1,
            }],
            never_expires: true,
            locked: true,
            ..Default::default()
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn instance_prints_its_usage_and_checks_its_arguments() {
        let (mut s, id) = gm();
        assert_eq!(s.command_dispatch(id, b"#instance", false).await, 0);
        let m = said(&mut s, id);
        assert_eq!(m.len(), 5);
        assert_eq!(
            m[0],
            "Usage: #instance create [Zone ID|Zone Short Name] [Version] [Duration]"
        );
        s.command_dispatch(id, b"#instance create 1 0", false).await;
        assert_eq!(said(&mut s, id).len(), 1);
        // no zone 99999 (the test store is empty)
        s.command_dispatch(id, b"#instance create 99999 0 60", false)
            .await;
        assert_eq!(
            said(&mut s, id),
            ["Zone ID 99999 was not found by the server."]
        );
        s.command_dispatch(id, b"#instance add x Bob", false).await;
        assert_eq!(said(&mut s, id), ["#instance add [Instance ID] [Name]"]);
        s.command_dispatch(id, b"#instance destroy 5", false).await;
        assert_eq!(said(&mut s, id), ["Instance ID 5 does not exist."]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dz_lists_unlocks_and_prints_its_usage() {
        let (mut s, id) = gm();
        s.dzs.insert(9, dz());
        s.command_dispatch(id, b"#dz list", false).await;
        let m = said(&mut s, id);
        assert_eq!(m[0], "Total Dynamic Zones (cache): [1]");
        assert!(
            m[1].starts_with("id: [9] - [Expedition] - zone: [2:35:0] members: [1]"),
            "{}",
            m[1]
        );
        assert!(m[1].ends_with("leader: [Lead]"));
        s.command_dispatch(id, b"#dz unlock 8", false).await;
        assert_eq!(said(&mut s, id), ["Failed to find dz [8]"]);
        s.command_dispatch(id, b"#dz makeleader 8 Bob", false).await;
        assert_eq!(said(&mut s, id), ["Failed to find expedition [8]"]);
        s.command_dispatch(id, b"#dz destroy 8", false).await;
        assert_eq!(said(&mut s, id).len(), 1);
        s.command_dispatch(id, b"#dz", false).await;
        let m = said(&mut s, id);
        assert_eq!(m.len(), 10);
        assert_eq!(m[0], "#dz usage:");
    }

    /// Instance expiry: members go to the dynamic zone's safe return when it has one, else to the
    /// bind point (upstream's GoToDzSafeReturnOrBind; the safe return is only what a script set).
    #[test]
    fn members_leave_to_the_safe_return_else_the_bind() {
        let (mut s, id) = gm();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 35, 0, "qeynos2", 0, 0,
        ));
        s.entity.clients.get_mut(&id).unwrap().pp.binds[0].zone_id = 61;
        let mut d = dz();
        s.dzs.insert(9, d.clone());
        s.go_to_dz_safe_return_or_bind(id);
        assert_eq!(
            s.entity.clients[&id].zone_mode,
            crate::client::ZoneMode::GateToBindPoint
        );
        d.safe_return = DzLoc {
            zone_id: 202,
            x: 1.0,
            ..Default::default()
        };
        s.dzs.insert(9, d);
        s.entity.clients.get_mut(&id).unwrap().zone_mode = crate::client::ZoneMode::ZoneUnsolicited;
        s.go_to_dz_safe_return_or_bind(id);
        assert_ne!(
            s.entity.clients[&id].zone_mode,
            crate::client::ZoneMode::GateToBindPoint
        );
    }
}
