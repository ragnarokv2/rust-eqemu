//! GM commands main's files do not have (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher
//! of gmcmd_cmds.rs, which tries `run_command_gap_a` for a command no other handler knows; each command
//! keeps the upstream usage text and answers.
//!
//! petitems (the items a pet carries), flagedit (the flag a zone asks for and the zone flags of a
//! character), corpsefix (the NPC corpses nearby are put on the ground), refreshgroup (a client is sent
//! its group again, from the database).
//!
//! The `EntityList::` and `ZoneDatabase::` functions only these commands use are ported here next to them
//! (`CorpseFix`, `RefreshGroupFromDB`).

use eq_rof2::ops::*;

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_gap_a(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_petitems" => self.cmd_petitems(id).await,
            "command_flagedit" => self.cmd_flagedit(id, sep).await,
            "command_corpsefix" => self.cmd_corpsefix(id),
            "command_refreshgroup" => self.cmd_refreshgroup(id).await,
            _ => return false,
        }
        true
    }

    // ---- pets ---------------------------------------------------------------------------

    /// The owner of an NPC that `Mob::IsPet` holds for (a swarm pet has no owner id upstream).
    pub(crate) fn pet_owner_of(&self, npc: u16) -> Option<u16> {
        self.entity
            .npcs
            .get(&npc)
            .and_then(|n| n.pet.as_ref())
            .filter(|p| p.pet_type != crate::pets::pet_type::SWARM)
            .map(|p| p.owner)
    }

    /// command_petitems (gm_commands/petitems.cpp) with NPC::QueryLoot(c, true): the items the caller's
    /// pet (or the targeted pet, when it is the caller's) carries. The bot owner check has no bots to
    /// apply to; the item links carry no augments.
    async fn cmd_petitems(&mut self, id: u16) {
        let mut t = self.pet_of(id);
        if let Some(Tgt::Npc(n)) = self.gm_npc_target(id) {
            t = Some(n);
        }
        let Some((t, owner)) = t.and_then(|t| Some((t, self.pet_owner_of(t)?))) else {
            self.gm_msg(
                id,
                "You must have a pet or target a bot's pet to use this command.",
            );
            return;
        };
        let pet_owner = if self.entity.clients.contains_key(&owner) {
            if owner != id {
                self.gm_msg(id, "You do not own the targeted pet.");
                return;
            }
            "Your".to_string()
        } else if self.entity.npcs.contains_key(&owner) {
            // an owner that is not a client is named as a bot by the upstream text
            let name = self.gm_name(Tgt::Npc(owner));
            format!(
                "Your bot {name}{}",
                if name.ends_with('s') { "'" } else { "'s" }
            )
        } else {
            self.gm_msg(id, "Invalid owner for pet.");
            return;
        };
        let items: Vec<(u32, u16)> = self.entity.npcs.get(&t).map_or(vec![], |n| {
            n.loot_items
                .iter()
                .map(|l| (l.item_id, l.charges))
                .collect()
        });
        self.load_items(items.iter().map(|i| i.0).collect()).await;
        let mut number = 0;
        for &(item_id, charges) in &items {
            let Some(item) = self.get_item(item_id).filter(|_| item_id != 0) else {
                crate::log!(Error, "Database error, invalid item.");
                continue;
            };
            number += 1;
            let link = crate::inventory::item_link(Some(&item));
            let amount = if charges > 1 {
                format!(" Amount: {charges}")
            } else {
                String::new()
            };
            self.gm_msg(id, &format!("Item {number} | {link} ({item_id}){amount}"));
        }
        let n = items.len();
        self.gm_msg(
            id,
            &format!(
                "{pet_owner} pet has {n} item{}.",
                if n != 1 { "s" } else { "" }
            ),
        );
    }

    // ---- zone flags ---------------------------------------------------------------------

    /// The zone a #flagedit argument names (an id or a short name), with its long name. None for
    /// zone 0 and for a zone whose short name is unknown (or holds "unknown", as upstream tests it).
    fn flagedit_zone(&self, sep: &Sep) -> Option<(u32, String)> {
        let zone_id = if sep.is_number(2) {
            crate::strings::to_unsigned_int(&sep.a(2))
        } else {
            self.store.zone_id(&sep.a(2))
        };
        let short = self
            .store
            .zone_name(zone_id)
            .unwrap_or("UNKNOWN")
            .to_lowercase();
        if zone_id == 0 || short.contains("unknown") {
            return None;
        }
        let long = self.store.zone_long_name(zone_id).unwrap_or_default();
        Some((zone_id, long.to_string()))
    }

    /// command_flagedit (gm_commands/flagedit.cpp): the flag a zone asks for (lock, unlock, list) and
    /// the zone flags of the caller or its player target (give, take). An unknown zone is answered with
    /// nothing, as upstream. The #flags saylink of the usage text is plain text.
    async fn cmd_flagedit(&mut self, id: u16, sep: &Sep) {
        const LOCK_USAGE: &str = "Usage: #flagedit lock [Zone ID|Zone Short Name] [Flag Name] - Set the specified flag name on the zone, locking the zone";
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || !["give", "list", "lock", "take", "unlock"].contains(&sub.as_str()) {
            for line in [
                LOCK_USAGE,
                "Usage: #flagedit unlock [Zone ID|Zone Short Name] - Removes the flag requirement from the specified zone",
                "Usage: #flagedit list - List all zones which require a flag, and their flag's name",
                "Usage: #flagedit give [Zone ID|Zone Short Name] - Give your target the zone flag for the specified zone.",
                "Usage: #flagedit take [Zone ID|Zone Short Name] - Take the zone flag for the specified zone away from your target",
                "Note: Use #flags to view the flags a player has.",
            ] {
                self.gm_msg(id, line);
            }
            return;
        }
        if sub == "list" {
            let sql = format!(
                "SELECT long_name, zoneidnumber, version, flag_needed FROM {} WHERE flag_needed != '' ORDER BY long_name ASC",
                self.db.t("zone")
            );
            let Some(rows) = self.db.raw_ok(&sql).await else {
                return;
            };
            let mut text = String::from("<table><tr><td>Zone</td><td>Flag Required</td></tr>");
            for r in &rows {
                let cell = |i: usize| crate::db::cell(r, i).unwrap_or_default();
                let version = cell(2);
                text += &format!(
                    "<tr><td>{} ({}){}</td><td>{}</td></tr>",
                    cell(0),
                    cell(1),
                    if to_int(&version) != 0 {
                        format!("[Version {version}]")
                    } else {
                        String::new()
                    },
                    cell(3)
                );
            }
            text += "</table>";
            self.send_popup(id, "Zone Flags", &text);
            return;
        }
        let Some((zone_id, long)) = self.flagedit_zone(sep) else {
            return;
        };
        let version = self.zone.as_ref().map_or(0, |z| z.instance_version);
        match sub.as_str() {
            "give" | "take" => {
                let give = sub == "give";
                let t = self.client_target(id);
                // Client::SetZoneFlag / ClearZoneFlag
                self.quest_do(crate::quest::HostAction::ZoneFlag {
                    client: u32::from(t),
                    zone: zone_id,
                    set: give,
                })
                .await;
                let d = self.target_desc(id, Tgt::Client(t), true);
                let has = if t == id { "have" } else { "has" };
                self.gm_msg(
                    id,
                    &if give {
                        format!("{d} now {has} the flag for {long} ({zone_id}).")
                    } else {
                        format!("{d} no longer {has} the flag for {long} ({zone_id}).")
                    },
                );
            }
            "lock" | "unlock" => {
                let lock = sub == "lock";
                if lock && sep.argnum < 3 {
                    self.gm_msg(id, LOCK_USAGE);
                    return;
                }
                // the answer shows the escaped name, as upstream
                let flag = if lock {
                    eq_db_repos::escape(&sep.plus(3))
                } else {
                    String::new()
                };
                let sql = format!(
                    "UPDATE {} SET flag_needed = '{flag}' WHERE zoneidnumber = {zone_id} AND version = {version}",
                    self.db.t("zone")
                );
                if self.db.raw_ok(&sql).await.is_none() {
                    self.gm_msg(
                        id,
                        &format!("Error updating zone flag for {long} ({zone_id})."),
                    );
                    return;
                }
                self.gm_msg(
                    id,
                    &if lock {
                        format!("{long} ({zone_id}) now requires a flag, named {flag}.")
                    } else {
                        format!("{long} ({zone_id}) no longer requires a flag.")
                    },
                );
            }
            _ => {}
        }
    }

    // ---- corpses ------------------------------------------------------------------------

    /// Mob::GetFixedZ(destination, 5) of a corpse: the ground under `dest` plus the corpse's Z offset
    /// (`dest`'s own Z without a map, or when the corpse lies in water).
    fn corpse_fixed_z(&self, corpse: u16, dest: [f32; 4]) -> f32 {
        let (Some(c), Some(z)) = (self.entity.corpses.get(&corpse), self.zone.as_ref()) else {
            return dest[2];
        };
        let Some(map) = z.spawns.map.as_ref() else {
            return dest[2];
        };
        let at = eq_map::Vec3::new(c.position[0], c.position[1], c.position[2]);
        if z.spawns.water.as_ref().is_some_and(|w| w.in_liquid(&at)) {
            return dest[2];
        }
        // Mob::GetZOffset
        let s = &c.spawn.spawn;
        let (size, race, gender) = (s.size, s.race, s.gender);
        let size = if size > 0.0 {
            size
        } else {
            crate::npc::race_gender_default_height(race as i32, i32::from(gender))
        };
        let offset =
            (0.2 * f64::from(size) * f64::from(crate::npc::z_offset_factor(race as u16))) as f32;
        let mut d = eq_map::Vec3::new(dest[0], dest[1], dest[2] + (-offset / 2.0) + 5.0);
        let mut new_z = map.find_best_z(&mut d, None);
        if new_z != eq_map::BEST_Z_INVALID {
            new_z += offset;
            if new_z < -2000.0 {
                new_z = c.position[2];
            }
        }
        new_z
    }

    /// command_corpsefix (gm_commands/corpsefix.cpp), EntityList::CorpseFix: every NPC corpse within
    /// 100 units is put on the ground found under the caller (upstream looks the Z up at the caller's
    /// place, not the corpse's) and turned to the caller's heading.
    fn cmd_corpsefix(&mut self, id: u16) {
        let Some(me) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let mut near: Vec<u16> = self
            .entity
            .corpses
            .iter()
            .filter(|(_, c)| {
                let (dx, dy) = (c.position[0] - me[0], c.position[1] - me[1]);
                !c.is_player() && (dx * dx + dy * dy).sqrt() < 100.0
            })
            .map(|(i, _)| *i)
            .collect();
        near.sort_unstable();
        for &corpse in &near {
            let z = self.corpse_fixed_z(corpse, me);
            let Some(c) = self.entity.corpses.get_mut(&corpse) else {
                continue;
            };
            let name = crate::chat::clean_mob_name(&crate::pod::cstr(&c.spawn.spawn.name));
            let (x, y) = (c.position[0], c.position[1]);
            c.position[3] = me[3];
            self.gm_msg(
                id,
                &format!("Attempting to fix {}.", eq_db_repos::latin1_decode(&name)),
            );
            self.gm_move_corpse(corpse, [x, y, z]);
        }
        if near.is_empty() {
            self.gm_msg(id, "There were no nearby NPC corpses to fix.");
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Fixed {} nearby NPC corpse{}.",
                near.len(),
                if near.len() != 1 { "s" } else { "" }
            ),
        );
    }

    // ---- groups -------------------------------------------------------------------------

    /// ZoneDatabase::RefreshGroupFromDB: the client is sent its group again as the database has it
    /// (the leader and the leader's abilities, the other members), then the roles, the marks and
    /// the role targets. Upstream copies a sixth name past the five the packet holds; here the list
    /// stops at five. The zone's own writes to the group tables are queued, so a group it holds is read from
    /// memory (`refresh_group_from_memory`: upstream's writes are synchronous, its read sees them at once).
    pub(crate) async fn refresh_group_from_db(&mut self, id: u16, gid: u32) {
        use eq_rof2::structs::emu::{GroupLeadershipAA_Struct, GroupUpdate2_Struct};

        if self.refresh_group_from_memory(id, gid) {
            return;
        }
        let Some(name) = self.entity.clients.get(&id).map(|c| c.name.clone()) else {
            return;
        };
        let mut gu: GroupUpdate2_Struct = crate::pod::zeroed();
        gu.action = crate::groups::GROUP_ACT_UPDATE;
        crate::pod::strcpy(&mut gu.yourname, &name);
        // GetGroupLeadershipInfo
        match crate::groups::db_get_leader_row(&self.db, gid).await {
            Some(row) => {
                crate::pod::strcpy(&mut gu.leadersname, row.leadername.as_bytes());
                gu.leader_aas = GroupLeadershipAA_Struct {
                    ranks: crate::leadership::decode_group_aas(&row.leadershipaa),
                };
            }
            None => crate::pod::strcpy(&mut gu.leadersname, b"UNKNOWN"),
        }
        gu.NPCMarkerID = self.group_roles(gid).map_or(0, |r| u32::from(r.marker_id));
        let rows = self
            .db
            .raw(&format!(
                "SELECT name FROM {} WHERE group_id = {gid}",
                self.db.t("group_id")
            ))
            .await;
        let me = eq_db_repos::latin1_decode(&name);
        let others: Vec<String> = rows
            .iter()
            .filter_map(|r| crate::db::cell(r, 0))
            .filter(|n| *n != me)
            .collect();
        self.send_group_refresh(id, gid, gu, &others);
    }

    /// The refresh for a group this zone holds. False when it does not hold it.
    pub(crate) fn refresh_group_from_memory(&mut self, id: u16, gid: u32) -> bool {
        use eq_rof2::structs::emu::{GroupLeadershipAA_Struct, GroupUpdate2_Struct};
        let Some(name) = self.entity.clients.get(&id).map(|c| c.name.clone()) else {
            return false;
        };
        let Some(g) = self.groups.get_group(gid) else {
            return false;
        };
        let mut gu: GroupUpdate2_Struct = crate::pod::zeroed();
        gu.action = crate::groups::GROUP_ACT_UPDATE;
        crate::pod::strcpy(&mut gu.yourname, &name);
        crate::pod::strcpy(&mut gu.leadersname, g.leader_name.as_bytes());
        gu.leader_aas = GroupLeadershipAA_Struct {
            ranks: g.leader_aas,
        };
        gu.NPCMarkerID = self.group_roles(gid).map_or(0, |r| u32::from(r.marker_id));
        let me = eq_db_repos::latin1_decode(&name);
        let others: Vec<String> = g
            .members
            .iter()
            .map(|m| m.name.clone())
            .filter(|n| *n != me)
            .collect();
        self.send_group_refresh(id, gid, gu, &others);
        true
    }

    fn send_group_refresh(
        &mut self,
        id: u16,
        gid: u32,
        mut gu: eq_rof2::structs::emu::GroupUpdate2_Struct,
        others: &[String],
    ) {
        use crate::group_roles::Role;
        for (slot, member) in gu.membername.iter_mut().zip(others) {
            crate::pod::strcpy(slot, member.as_bytes());
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_GroupUpdate, crate::pod::to_vec(&gu));
        }
        self.notify_role(gid, id, Role::Tank, 1);
        self.notify_role(gid, id, Role::Puller, 1);
        self.notify_role(gid, id, Role::Assist, 1);
        self.notify_mark_npc(gid, id);
        self.notify_assist_target(gid, id);
        self.notify_role_target(gid, id, Role::Tank);
        self.notify_role_target(gid, id, Role::Puller);
        self.group_send_marked_to_member(gid, id, false);
    }

    /// command_refreshgroup (gm_commands/refreshgroup.cpp): sends the caller or its player target
    /// its group again, from the database.
    async fn cmd_refreshgroup(&mut self, id: u16) {
        let t = self.client_target(id);
        let Some(gid) = self.group_id_of_client(t) else {
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!("{d} {} not in a group.", if t == id { "are" } else { "is" }),
            );
            return;
        };
        self.refresh_group_from_db(t, gid).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Group has been refreshed for {d}."));
        if t != id {
            let me = self
                .entity
                .clients
                .get(&id)
                .map_or_else(String::new, |c| eq_db_repos::latin1_decode(&c.name));
            self.gm_msg(t, &format!("Your group has been refreshed by {me}."));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_data::{DbItems, ItemData};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// A server in a zone with a status 255 GM client ("Admin") and a player ("Other").
    fn gm() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mk = |s: &mut Server, name: &[u8], admin: i16| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.to_vec();
            c.admin = admin;
            c.class_ = 1;
            c.level = 30;
            c.items.loaded = true;
            s.entity.add_client(c)
        };
        let a = mk(&mut s, b"Admin", 255);
        let b = mk(&mut s, b"Other", 0);
        (s, a, b)
    }

    /// The text of the OP_SpecialMesg lines the client got (the other packets are dropped).
    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        s.command_dispatch(id, line.as_bytes(), false).await;
        said(s, id)
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    fn count(s: &Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    fn npc(s: &mut Server, name: &str) -> u16 {
        let t = std::sync::Arc::new(NpcType {
            name: name.into(),
            level: 5,
            max_hp: 50,
            current_hp: 50,
            ..Default::default()
        });
        s.add_npc(Npc::new(t, 0, [1.0, 0.0, 0.0, 0.0], None))
    }

    #[tokio::test]
    async fn petitems_lists_what_the_pet_carries() {
        let (mut s, a, b) = gm();
        let no_pet = "You must have a pet or target a bot's pet to use this command.";
        assert_eq!(run(&mut s, a, "#petitems").await, [no_pet]);
        // somebody else's pet
        let theirs = npc(&mut s, "Gobaner");
        s.entity.npcs.get_mut(&theirs).unwrap().pet =
            Some(crate::pets::PetState::new(b, b"Other".to_vec(), 2, 0, 0));
        target(&mut s, a, theirs);
        assert_eq!(
            run(&mut s, a, "#petitems").await,
            ["You do not own the targeted pet."]
        );
        // a plain NPC
        let rat = npc(&mut s, "a_rat");
        target(&mut s, a, rat);
        assert_eq!(run(&mut s, a, "#petitems").await, [no_pet]);
        // the caller's own pet, found without a target
        let mine = npc(&mut s, "Kebartik");
        s.entity.npcs.get_mut(&mine).unwrap().pet =
            Some(crate::pets::PetState::new(a, b"Admin".to_vec(), 2, 0, 0));
        s.cl(a).unwrap().combat.target = None;
        assert_eq!(run(&mut s, a, "#petitems").await, ["Your pet has 0 items."]);
        let mut src = DbItems::default();
        let mut sword: ItemData = eq_rof2::pod::zeroed();
        sword.ID = 1001;
        src.insert(sword);
        s.items.source = Box::new(src);
        {
            let n = s.entity.npcs.get_mut(&mine).unwrap();
            let mut arrows = crate::loot::LootItem::new(1001);
            arrows.charges = 20;
            n.loot_items.push(arrows);
            // an item that is not in the database is skipped but counted
            n.loot_items.push(crate::loot::LootItem::new(4242));
        }
        let out = run(&mut s, a, "#petitems").await;
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(
            out[0].starts_with("Item 1 | ") && out[0].ends_with(" (1001) Amount: 20"),
            "{out:?}"
        );
        assert_eq!(out[1], "Your pet has 2 items.");
        // the caller's own pet, targeted
        target(&mut s, a, mine);
        assert_eq!(run(&mut s, a, "#petitems").await, out);
    }

    #[tokio::test]
    async fn flagedit_gives_takes_and_locks() {
        let (mut s, a, b) = gm();
        let usage = run(&mut s, a, "#flagedit").await;
        assert_eq!(usage.len(), 6);
        assert_eq!(
            usage[0],
            "Usage: #flagedit lock [Zone ID|Zone Short Name] [Flag Name] - Set the specified flag name on the zone, locking the zone"
        );
        assert_eq!(usage[5], "Note: Use #flags to view the flags a player has.");
        assert_eq!(run(&mut s, a, "#flagedit grant 2").await, usage);
        // an unknown zone: nothing happens and nothing is said
        assert_eq!(
            run(&mut s, a, "#flagedit give nowhere").await,
            Vec::<String>::new()
        );
        assert_eq!(
            run(&mut s, a, "#flagedit give 999").await,
            Vec::<String>::new()
        );
        assert_eq!(
            run(&mut s, a, "#flagedit give qeynos2").await,
            ["You now have the flag for North Qeynos (2)."]
        );
        assert!(s.entity.clients[&a].zone_flags.contains(&2));
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#flagedit GIVE 2").await,
            [format!(
                "Other ({b}) now has the flag for North Qeynos (2)."
            )]
        );
        assert!(s.entity.clients[&b].zone_flags.contains(&2));
        assert_eq!(
            run(&mut s, a, "#flagedit take 2").await,
            [format!(
                "Other ({b}) no longer has the flag for North Qeynos (2)."
            )]
        );
        assert!(!s.entity.clients[&b].zone_flags.contains(&2));
        assert!(s.entity.clients[&a].zone_flags.contains(&2));
        // the zone row cannot be written without a database
        assert_eq!(run(&mut s, a, "#flagedit lock 2").await, [usage[0].clone()]);
        assert_eq!(
            run(&mut s, a, "#flagedit lock 2 Key of Qeynos").await,
            ["Error updating zone flag for North Qeynos (2)."]
        );
        assert_eq!(
            run(&mut s, a, "#flagedit unlock qeynos2").await,
            ["Error updating zone flag for North Qeynos (2)."]
        );
        // the list query fails: no window
        s.command_dispatch(a, b"#flagedit list", false).await;
        assert_eq!(count(&s, a, OP_OnLevelMessage), 0);
    }

    #[tokio::test]
    async fn corpsefix_grounds_the_npc_corpses_nearby() {
        use crate::death::Corpse;
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#corpsefix").await,
            ["There were no nearby NPC corpses to fix."]
        );
        s.entity.clients.get_mut(&a).unwrap().position = [0.0, 0.0, 3.0, 128.0];
        let mut corpse = |id: u16, name: &[u8], at: [f32; 4], player: bool| {
            let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
            crate::pod::strcpy(&mut spawn.spawn.name, name);
            s.entity.corpses.insert(
                id,
                Corpse {
                    position: at,
                    spawn,
                    decay: crate::timer::Timer::new(1000),
                    loot: crate::corpse::CorpseLoot::empty(1, 1000),
                    player: player
                        .then(|| crate::player_corpse::PlayerCorpseData::for_test(7, b"Other")),
                },
            );
        };
        corpse(900, b"a_rat`s_corpse900", [60.0, 60.0, 50.0, 0.0], false);
        corpse(901, b"a_bat`s_corpse901", [90.0, 90.0, 50.0, 0.0], false);
        corpse(902, b"Other's corpse902", [5.0, 5.0, 50.0, 0.0], true);
        // 60, 60 is 84.9 away and 90, 90 is 127.3 away; the player's corpse is left alone. Without
        // a map the fixed Z is the caller's own.
        assert_eq!(
            run(&mut s, a, "#corpsefix").await,
            [
                "Attempting to fix a rat`s corpse.",
                "Fixed 1 nearby NPC corpse."
            ]
        );
        assert_eq!(s.entity.corpses[&900].position, [60.0, 60.0, 3.0, 128.0]);
        assert_eq!(s.entity.corpses[&901].position, [90.0, 90.0, 50.0, 0.0]);
        assert_eq!(s.entity.corpses[&902].position, [5.0, 5.0, 50.0, 0.0]);
    }

    #[tokio::test]
    async fn refreshgroup_sends_the_group_again() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#refreshgroup").await,
            ["You are not in a group."]
        );
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#refreshgroup").await,
            [format!("Other ({b}) is not in a group.")]
        );
        let mut g = crate::groups::Group::new(1, "Other".into());
        g.add_member("Other".into(), 2, false);
        g.roles.main_tank = "Other".into();
        s.groups.groups.insert(1, g);
        said(&mut s, b);
        assert_eq!(
            run(&mut s, a, "#refreshgroup").await,
            [format!("Group has been refreshed for Other ({b}).")]
        );
        // GroupUpdate2_Struct: action 7 (update), the member's own name and, the group being held in memory (the
        // zone's group writes are queued, so the database may not have them yet), the leader it has there; then the
        // main tank role
        let c = &s.entity.clients[&b];
        let update = c
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_GroupUpdate)
            .map(|(_, d)| d.clone())
            .expect("a group update");
        assert_eq!(update.len(), 772);
        assert_eq!(update[..4], 7u32.to_le_bytes());
        assert_eq!(&update[4..10], b"Other\0");
        assert_eq!(&update[388..394], b"Other\0");
        assert_eq!(count(&s, b, OP_GroupRoles), 1);
        assert_eq!(said(&mut s, b), ["Your group has been refreshed by Admin."]);
    }
}
