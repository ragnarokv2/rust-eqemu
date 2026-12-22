//! #npcspawn (zone/gm_commands/npcspawn.cpp and ZoneDatabase::NPCSpawnDB): add, create, clone,
//! delete, remove and update the database rows of the targeted NPC's spawn.
//!
//! shortcut: `create` copies the stats the C++ copies from the live NPC out of the source
//! npc_types row (the stats a quest changed in memory are not copied).

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;

const SYNTAX: &str = "Command Syntax: #npcspawn [Add|Create|Delete|Remove|Update|Clone|Help]";

impl Server {
    /// The spawngroup id of a name just inserted (the pool gives no last insert id)
    async fn spawngroup_by_name(&self, name: &str) -> u32 {
        self.scalar(format!(
            "SELECT id FROM {} WHERE `name` = '{}' ORDER BY id DESC LIMIT 1",
            self.db.t("spawngroup"),
            eq_db_repos::escape(name)
        ))
        .await as u32
    }

    /// A spawn2 row of a spawngroup
    async fn insert_spawn2(
        &mut self,
        id: u16,
        zone: &str,
        version: u32,
        pos: [f32; 4],
        respawn: u32,
        sg: u32,
    ) -> bool {
        self.gm_write(id, &format!(
                "INSERT INTO {} (zone, version, x, y, z, respawntime, heading, spawngroupID) VALUES ('{}', {version}, {}, {}, {}, {respawn}, {}, {sg})",
                self.db.t("spawn2"),
                eq_db_repos::escape(zone),
                pos[0],
                pos[1],
                pos[2],
                pos[3]
            ))
            .await
    }

    pub(crate) async fn cmd_npcspawn(&mut self, id: u16, sep: &Sep) {
        let Some(nid) = self.target_npc(id) else {
            return;
        };
        if sep.argnum == 0 {
            self.gm_msg(id, SYNTAX);
            return;
        }
        let sub = sep.a(1).to_ascii_lowercase();
        if sub == "help" {
            for l in [
                "Command Syntax: #npcspawn [Add|Create|Delete|Remove|Update|Clone|Help] [optional 3rd parameter]",
                "Usage: #npcspawn add [respawntime] - Using the same targeted NPC ID, creates new spawn2 and spawngroup entries",
                "Usage: #npcspawn clone [respawntime] - Copies targeted NPC and spawngroup, creating only a spawn2 entry at the current client location",
                "Usage: #npcspawn create [respawntime] - Creates new NPC type copying the data from the targeted NPC, with new spawn2 and spawngroup entries",
                "Usage: #npcspawn delete - Deletes the spawn2, spawngroup, spawnentry and npc_types rows for targeted NPC",
                "Usage: #npcspawn remove [remove_spawngroups] - Deletes the spawn2 row for targeted NPC, also delete spawngroup and spawnentry rows if remove_spawngroups is > 0",
                "Usage: #npcspawn update - Updates NPC appearance in database",
            ] {
                self.gm_msg(id, l);
            }
            return;
        }
        if !matches!(
            sub.as_str(),
            "add" | "clone" | "create" | "delete" | "remove" | "update"
        ) {
            self.gm_msg(id, SYNTAX);
            return;
        }
        let Some((short, version)) = self
            .zone
            .as_ref()
            .map(|z| (z.short_name.clone(), u32::from(z.instance_version)))
        else {
            return;
        };
        let zone_id = self.zone_id_here();
        let n = &self.entity.npcs[&nid];
        let (npc_type_id, sg_id, spawn2, name_raw, pos) = (
            n.npc_type.npc_id,
            n.spawn_group_id,
            n.spawn2_id,
            String::from_utf8_lossy(&n.name).into_owned(),
            n.position,
        );
        let snap = (
            n.level,
            n.race,
            n.class_,
            n.max_hp,
            n.gender,
            n.texture,
            n.helmtexture,
            n.size,
            n.npc_type.loottable_id,
            n.npc_type.merchanttype,
            n.npc_type.runspeed,
            n.bodytype,
        );
        let name =
            String::from_utf8_lossy(&crate::npc::remove_numbers(name_raw.as_bytes())).into_owned();
        let me = self
            .entity
            .clients
            .get(&id)
            .map_or([0.0; 4], |c| c.position);
        let extra = if sep.is_number(2) {
            to_int(&sep.a(2))
        } else {
            -1
        };
        let (sg_t, s2_t, se_t, nt_t) = (
            self.db.t("spawngroup"),
            self.db.t("spawn2"),
            self.db.t("spawnentry"),
            self.db.t("npc_types"),
        );
        let sg_name = format!("{short}_{}_{}", name_raw, crate::unix_now());
        let respawn = if extra > 0 { extra as u32 } else { 1200 };
        let esc_short = eq_db_repos::escape(&short);
        match sub.as_str() {
            // ZoneDatabase::AddNewNPCSpawnGroupCommand
            "add" => {
                // a new group and spawn2 for the same NPC type
                // (a second group of the same second fails on its name and takes the first one, as before)
                self.db
                    .raw(&format!(
                        "INSERT INTO {sg_t} (`name`) VALUES ('{}')",
                        eq_db_repos::escape(&sg_name)
                    ))
                    .await;
                let sg = self.spawngroup_by_name(&sg_name).await;
                if sg == 0 {
                    return;
                }
                if !self
                    .insert_spawn2(id, &short, version, pos, respawn, sg)
                    .await
                {
                    return;
                }
                if !self.gm_write(id, &format!(
                        "INSERT INTO {se_t} (spawngroupID, npcID, chance) VALUES ({sg}, {npc_type_id}, 100)"
                    )).await {
                    return;
                }
            }
            // ZoneDatabase::CreateNewNPCCommand
            "create" => {
                // a new npc_types row (the ids of the zone's range), a group and a spawn2
                let (min, max) = (zone_id * 1000, zone_id * 1000 + 999);
                let top = self
                    .scalar(format!(
                        "SELECT MAX(id) FROM {nt_t} WHERE id BETWEEN {min} AND {max}"
                    ))
                    .await;
                let new_id = if top > 0 { top as u32 + 1 } else { 0 };
                if new_id == 0 || new_id >= max {
                    return;
                }
                let (level, race, class, hp, gender, tex, helm, size, loot, merch, run, body) =
                    snap;
                if !self.gm_write(id, &format!(
                        "INSERT INTO {nt_t} (id, name, level, race, class, hp, gender, texture, helmtexture, size, loottable_id, merchant_id, runspeed, bodytype) \
                         VALUES ({new_id}, '{}', {level}, {race}, {class}, {hp}, {gender}, {tex}, {helm}, {size}, {loot}, {merch}, {run}, {body})",
                        eq_db_repos::escape(&name)
                    )).await {
                    return;
                }
                let copy = [
                    "mana",
                    "npc_faction_id",
                    "aggroradius",
                    "assistradius",
                    "AC",
                    "ATK",
                    "STR",
                    "STA",
                    "AGI",
                    "DEX",
                    "WIS",
                    "_INT",
                    "CHA",
                    "PR",
                    "MR",
                    "DR",
                    "FR",
                    "CR",
                    "Corrup",
                    "PhR",
                    "Accuracy",
                    "slow_mitigation",
                    "mindmg",
                    "maxdmg",
                    "hp_regen_rate",
                    "hp_regen_per_second",
                    "spellscale",
                    "healscale",
                    "Avoidance",
                    "heroic_strikethrough",
                    "see_hide",
                    "see_improved_hide",
                    "see_invis",
                    "see_invis_undead",
                    "npc_tint_id",
                    "prim_melee_type",
                    "sec_melee_type",
                    "walkspeed",
                ]
                .iter()
                .map(|c| format!("dst.`{c}` = src.`{c}`"))
                .collect::<Vec<_>>()
                .join(", ");
                if !self.gm_write(id, &format!(
                        "UPDATE {nt_t} dst JOIN {nt_t} src ON src.id = {npc_type_id} SET {copy} WHERE dst.id = {new_id}"
                    )).await {
                    return;
                }
                // (a second group of the same second fails on its name and takes the first one, as before)
                self.db
                    .raw(&format!(
                        "INSERT INTO {sg_t} (`name`) VALUES ('{}')",
                        eq_db_repos::escape(&sg_name)
                    ))
                    .await;
                let sg = self.spawngroup_by_name(&sg_name).await;
                if sg == 0 {
                    return;
                }
                // `n->SetSpawnGroupId(sg.id); n->SetNPCTypeID(e.id)`: a later #npcspawn delete takes the new rows
                if let Some(n) = self.entity.npcs.get_mut(&nid) {
                    n.spawn_group_id = sg;
                    std::sync::Arc::make_mut(&mut n.npc_type).npc_id = new_id;
                }
                if !self
                    .insert_spawn2(id, &short, version, pos, respawn, sg)
                    .await
                {
                    return;
                }
                if !self.gm_write(id, &format!(
                        "INSERT INTO {se_t} (spawngroupID, npcID, chance) VALUES ({sg}, {new_id}, 100)"
                    )).await {
                    return;
                }
            }
            "clone" => {
                // a spawn2 of the same group where the GM stands
                if !self
                    .insert_spawn2(id, &short, version, me, respawn, sg_id)
                    .await
                {
                    return;
                }
            }
            // ZoneDatabase::UpdateNPCTypeAppearance
            "update" => {
                let (level, race, class, hp, gender, tex, helm, size, loot, merch, _, _) = snap;
                if !self.gm_write(id, &format!(
                        "UPDATE {nt_t} SET name = '{}', level = {level}, race = {race}, class = {class}, hp = {hp}, gender = {gender}, \
                         texture = {tex}, helmtexture = {helm}, size = {size}, loottable_id = {loot}, merchant_id = {merch} WHERE id = {npc_type_id}",
                        eq_db_repos::escape(&name)
                    )).await {
                    return;
                }
            }
            // ZoneDatabase::DeleteSpawnLeaveInNPCTypeTable
            "remove" => {
                let found = if spawn2 == 0 {
                    0
                } else {
                    self.scalar(format!(
                        "SELECT COUNT(*) FROM {s2_t} WHERE `id` = {spawn2} AND `zone` = '{esc_short}' AND `spawngroupID` = {sg_id}"
                    ))
                    .await
                };
                if found > 0 {
                    if !self
                        .gm_write(id, &format!("DELETE FROM {s2_t} WHERE id = {spawn2}"))
                        .await
                    {
                        return;
                    }
                    if extra > 0 {
                        if !self
                            .gm_write(id, &format!("DELETE FROM {sg_t} WHERE id = {sg_id}"))
                            .await
                        {
                            return;
                        }
                        if !self
                            .gm_write(
                                id,
                                &format!("DELETE FROM {se_t} WHERE spawngroupID = {sg_id}"),
                            )
                            .await
                        {
                            return;
                        }
                    }
                }
            }
            _ => {
                // ZoneDatabase::DeleteSpawnRemoveFromNPCTypeTable
                // delete: the group's first spawn2 of this zone and version, the group, the
                // entries and the NPC type
                let found = self
                    .scalar(format!(
                        "SELECT COUNT(*) FROM {s2_t} WHERE `zone` = '{esc_short}' AND (`version` = {version} OR `version` = -1) AND `spawngroupID` = {sg_id}"
                    ))
                    .await;
                if found > 0 {
                    if !self.gm_write(id, &format!(
                            "DELETE FROM {s2_t} WHERE `zone` = '{esc_short}' AND (`version` = {version} OR `version` = -1) AND `spawngroupID` = {sg_id} ORDER BY id LIMIT 1"
                        )).await {
                        return;
                    }
                    if !self
                        .gm_write(id, &format!("DELETE FROM {sg_t} WHERE id = {sg_id}"))
                        .await
                    {
                        return;
                    }
                    if !self
                        .gm_write(
                            id,
                            &format!("DELETE FROM {se_t} WHERE spawngroupID = {sg_id}"),
                        )
                        .await
                    {
                        return;
                    }
                    if !self
                        .gm_write(id, &format!("DELETE FROM {nt_t} WHERE id = {npc_type_id}"))
                        .await
                    {
                        return;
                    }
                }
            }
        }
        let done = match sub.as_str() {
            "add" => "Added",
            "create" => "Created",
            "clone" => "Cloned",
            "delete" => "Deleted",
            "remove" => "Removed",
            _ => "Updated",
        };
        let d = self.target_desc(id, Tgt::Npc(nid), false);
        self.gm_msg(id, &format!("Spawn {done} | Name: {d}"));
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::client::{Client, ClientState, ConnState};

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

    #[tokio::test(flavor = "current_thread")]
    async fn npcspawn_needs_an_npc_and_a_known_sub_command() {
        let (mut s, id) = gm();
        s.command_dispatch(id, b"#npcspawn add", false).await;
        assert_eq!(
            said(&mut s, id),
            ["You must target an NPC to use this command."]
        );
        // an NPC in the zone, targeted
        let nid = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType::default()),
            0,
            [1.0, 2.0, 3.0, 4.0],
            None,
        ));
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(nid);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.command_dispatch(id, b"#npcspawn", false).await;
        assert_eq!(said(&mut s, id), [super::SYNTAX]);
        s.command_dispatch(id, b"#npcspawn nope", false).await;
        assert_eq!(said(&mut s, id), [super::SYNTAX]);
        s.command_dispatch(id, b"#npcspawn help", false).await;
        assert_eq!(said(&mut s, id).len(), 7);
        s.command_dispatch(id, b"#npcspawn update", false).await;
        assert!(said(&mut s, id)[0].starts_with("Spawn Updated | Name: "));
    }
}
