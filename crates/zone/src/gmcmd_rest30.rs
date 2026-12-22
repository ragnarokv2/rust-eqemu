//! The last GM sub commands (W2d, upstream 1d9cb5c): `Corpse::QueryLoot` / `NPC::QueryLoot` (#corpse
//! inspectloot, #npcloot show) and `EntityList::MovePlayerCorpsesToGraveyard` (#corpse moveallgraveyard,
//! the instance shutdown). The moved corpse is sent to world with `SendWorldSpawnPlayerCorpseInZone`.

use crate::Server;
use crate::corpse::money;
use crate::gmcmd::Sep;

impl Server {
    /// The "Item n | link (id) Amount: c" lines of the C++ QueryLoot
    fn query_loot_lines(&self, items: &[crate::loot::LootItem]) -> Vec<String> {
        let mut out = vec![];
        for i in items {
            let Some(d) = self.get_item(i.item_id).filter(|_| i.item_id != 0) else {
                continue;
            };
            let amount = if i.charges > 1 {
                format!(" Amount: {}", i.charges)
            } else {
                String::new()
            };
            out.push(format!(
                "Item {} | {} ({}){amount}",
                out.len() + 1,
                crate::inventory::item_link_loot(Some(&d), i.augs),
                i.item_id
            ));
        }
        out
    }

    /// NPC::QueryLoot(to)
    pub(crate) fn query_loot_npc(&mut self, id: u16, npc: u16) {
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let (name, tid, lt, coin) = (
            self.gm_name(crate::gmcmd_cmds::Tgt::Npc(npc)),
            n.npc_type.npc_id,
            n.npc_type.loottable_id,
            n.loot_coin,
        );
        let items = self.query_loot_lines(&n.loot_items);
        if !n.loot_items.is_empty() {
            self.gm_msg(
                id,
                &format!("Loot | {name} ({npc}) ID: {tid} Loottable ID: {lt}"),
            );
            for l in items {
                self.gm_msg(id, &l);
            }
        }
        if !coin.is_empty() {
            self.gm_msg(id, &format!("Money | {}", money(coin)));
        }
    }

    /// Corpse::QueryLoot(to)
    pub(crate) fn query_loot_corpse(&mut self, id: u16, corpse: u16) {
        let Some(c) = self.entity.corpses.get(&corpse) else {
            return;
        };
        let name = String::from_utf8_lossy(&crate::pod::cstr(&c.spawn.spawn.name)).into_owned();
        let (tid, coin) = (c.loot.npc_type_id, c.loot.coin);
        let items = self.query_loot_lines(&c.loot.items);
        if !c.loot.items.is_empty() {
            self.gm_msg(id, &format!("Loot | Name: {name} ID: {tid}"));
            for l in items {
                self.gm_msg(id, &l);
            }
        }
        if !coin.is_empty() {
            self.gm_msg(id, &format!("Money | {}", money(coin)));
        }
    }

    /// The `graveyard` row of this zone (Zone::LoadZoneCFG): (zone id, x, y, z, heading)
    async fn zone_graveyard(&self) -> Option<(u32, [f32; 4])> {
        let gid = self.zone.as_ref()?.graveyard_id as u32;
        if gid == 0 {
            return None;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT zone_id, x, y, z, heading FROM {} WHERE id = {gid}",
                self.db.t("graveyard")
            ))
            .await;
        let r = rows.first()?;
        let f = |i: usize| -> f32 {
            r[i].as_ref()
                .and_then(|v| String::from_utf8_lossy(v).parse().ok())
                .unwrap_or(0.0)
        };
        let zid = f(0) as u32;
        (zid > 0).then(|| (zid, [f(1), f(2), f(3), f(4)]))
    }

    /// The per corpse part of `Corpse::MovePlayerCorpseToGraveyard` / `MovePlayerCorpseToNonInstance`:
    /// Corpse::Save, the row goes to the graveyard (or the non-instanced zone), world is told to spawn it
    /// there and the corpse leaves this zone.
    async fn send_corpse_to_graveyard(
        &mut self,
        id: u16,
        graveyard: Option<(u32, [f32; 4])>,
        zone_id: u32,
        instance_id: u32,
    ) -> bool {
        self.save_player_corpse(id).await;
        let (db_id, unsaved) = self
            .entity
            .corpses
            .get(&id)
            .and_then(|c| c.player.as_ref())
            .map_or((0, false), |p| (p.db_id, p.changed));
        // the save failed: taken out of the zone now, what it holds would be lost
        if unsaved {
            return false;
        }
        let t = self.db.t("character_corpses");
        let sql = match graveyard {
            Some((gz, p)) => format!(
                "UPDATE `{t}` SET `zone_id` = {gz}, `instance_id` = {}, `x` = {:.2}, `y` = {:.2}, `z` = {:.2}, `heading` = {:.2}, `was_at_graveyard` = 1 WHERE `id` = {db_id}",
                if gz == zone_id { instance_id } else { 0 },
                p[0],
                p[1],
                p[2],
                p[3]
            ),
            None => format!("UPDATE `{t}` SET `instance_id` = 0 WHERE `id` = {db_id}"),
        };
        if db_id != 0 {
            let db = self.db.clone();
            let moved = crate::db::retry!("MovePlayerCorpseToGraveyard", async {
                let mut c = db.conn().await?;
                eq_db_repos::repo::query_affected(&mut c, &sql).await
            });
            // the row still says this zone: it stays up here, or it would be up in both
            if moved.is_none() {
                return false;
            }
            // SendWorldSpawnPlayerCorpseInZone: the zone it now lies in puts it up
            let to = graveyard.map_or(zone_id, |g| g.0);
            let mut p = db_id.to_le_bytes().to_vec();
            p.extend_from_slice(&to.to_le_bytes());
            self.world.send(crate::worldops::OP_SPAWN_PLAYER_CORPSE, &p);
        }
        self.remove_entity(id, None);
        true
    }

    /// `Corpse::MovePlayerCorpseToGraveyard` for the corpse whose graveyard timer ran out: false when
    /// the zone has no graveyard (the timer keeps running, as upstream's does).
    pub(crate) async fn move_player_corpse_to_graveyard(&mut self, id: u16) -> bool {
        let Some((zone_id, instance_id)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
        else {
            return false;
        };
        let Some(graveyard) = self.zone_graveyard().await else {
            return false;
        };
        self.send_corpse_to_graveyard(id, Some(graveyard), zone_id, instance_id)
            .await
    }

    /// EntityList::MovePlayerCorpsesToGraveyard(force_move_from_instance): Corpse::Save, then the row goes to
    /// the graveyard (MovePlayerCorpseToGraveyard) or to the non-instanced zone (MovePlayerCorpseToNonInstance);
    /// the moved corpses leave the zone. Returns how many moved.
    pub(crate) async fn move_player_corpses_to_graveyard(
        &mut self,
        force_move_from_instance: bool,
    ) -> usize {
        let Some((zone_id, instance_id)) = self.zone.as_ref().map(|z| (z.zone_id, z.instance_id))
        else {
            return 0;
        };
        let graveyard = self.zone_graveyard().await;
        if graveyard.is_none() && !(force_move_from_instance && instance_id != 0) {
            return 0;
        }
        let ids: Vec<u16> = self
            .entity
            .corpses
            .iter()
            .filter(|(_, c)| c.is_player())
            .map(|(&i, _)| i)
            .collect();
        let mut moved = 0;
        for id in ids {
            if self
                .send_corpse_to_graveyard(id, graveyard, zone_id, instance_id)
                .await
            {
                moved += 1;
            }
        }
        moved
    }

    /// `#corpse moveallgraveyard`
    pub(crate) async fn corpse_move_all_graveyard(&mut self, id: u16, _sep: &Sep) {
        let moved = self.move_player_corpses_to_graveyard(true).await;
        if moved == 0 {
            self.gm_msg(id, "There are no player corpses to move to the graveyard.");
            return;
        }
        let zid = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let long = self
            .store
            .zone_long_name(zid)
            .unwrap_or_default()
            .to_string();
        let short = self.store.zone_name(zid).unwrap_or_default().to_string();
        self.gm_msg(
            id,
            &format!(
                "Moved {moved} player corpse{} to graveyard in {long} ({short}).",
                if moved != 1 { "s" } else { "" }
            ),
        );
    }

    /// `#ai consider [Mob Name]`: how the target NPC considers a mob
    pub(crate) fn ai_consider(&mut self, id: u16, npc: u16, sep: &Sep) {
        use crate::gmcmd_cmds::Tgt;
        if sep.argnum != 2 {
            self.gm_msg(
                id,
                "Usage: #ai consider [Mob Name] - Show how an NPC considers a mob",
            );
            return;
        }
        let Some(m) = self.mob_by_name(sep.a(2).as_bytes()) else {
            return;
        };
        let t = if self.entity.clients.contains_key(&m) {
            Tgt::Client(m)
        } else if self.entity.npcs.contains_key(&m) {
            Tgt::Npc(m)
        } else {
            return;
        };
        let level = self.reverse_faction_con(m, npc) as u8;
        let name = match crate::gmcmd_rest26::faction_value_name(i32::from(level)) {
            "Unknown" => "",
            n => n,
        };
        let (a, b) = (
            self.target_desc(id, Tgt::Npc(npc), false),
            self.target_desc(id, t, false),
        );
        self.gm_msg(id, &format!("{a} considers {b} as {name} ({level})."));
    }

    /// `#ai faction [Faction ID]`
    pub(crate) fn ai_faction(&mut self, id: u16, npc: u16, sep: &Sep) {
        if !sep.is_number(2) {
            self.gm_msg(
                id,
                "Usage: #ai faction [Faction ID] - Set an NPC's Faction ID",
            );
            return;
        }
        let f = crate::gmcmd::to_int(&sep.a(2)) as i32;
        self.quest_set_npc_faction(npc, f);
        let name = self
            .combat_data
            .faction_names
            .get(&f)
            .cloned()
            .unwrap_or_default();
        let d = self.target_desc(id, crate::gmcmd_cmds::Tgt::Npc(npc), false);
        let what = if name.is_empty() {
            f.to_string()
        } else {
            format!("{name} ({f})")
        };
        self.gm_msg(id, &format!("{d} is now on Faction {what}."));
    }

    /// `#ai spells [Spell List ID]`
    pub(crate) async fn ai_spells(&mut self, id: u16, npc: u16, sep: &Sep) {
        if !sep.is_number(2) {
            self.gm_msg(
                id,
                "Usage: #ai spells [Spell List ID] - Set an NPC's Spell List ID",
            );
            return;
        }
        let list = crate::gmcmd::to_int(&sep.a(2)) as u32;
        if let Some(mut n) = self.entity.npcs.remove(&npc) {
            std::sync::Arc::make_mut(&mut n.npc_type).npc_spells_id = list;
            self.npc_load_spell_list(&mut n).await;
            self.entity.npcs.insert(npc, n);
        }
        let d = self.target_desc(id, crate::gmcmd_cmds::Tgt::Npc(npc), false);
        self.gm_msg(id, &format!("{d} is now using Spell List {list}."));
    }

    /// Client::UncompleteTask: the `completed_tasks` rows and the in-memory list lose the task
    /// None when the row could not be deleted.
    pub(crate) async fn client_uncomplete_task(
        &mut self,
        client: u16,
        task_id: u32,
    ) -> Option<bool> {
        let Some(cid) = self.entity.clients.get(&client).map(|c| c.character_id) else {
            return Some(false);
        };
        let sql = format!(
            "DELETE FROM `{}` WHERE charid = {cid} AND taskid = {task_id}",
            self.db.t("completed_tasks")
        );
        if !self.db.wrote(&sql).await {
            return None;
        }
        let Some(c) = self.entity.clients.get_mut(&client) else {
            return Some(false);
        };
        let before = c.tasks.completed_tasks.len();
        c.tasks.completed_tasks.retain(|t| t.task_id != task_id);
        c.tasks.last_completed_task_loaded = c
            .tasks
            .last_completed_task_loaded
            .min(c.tasks.completed_tasks.len());
        Some(c.tasks.completed_tasks.len() != before)
    }

    /// `#task uncomplete|purgetimers|sharedpurge` (task_target: the targeted client, or the caller)
    pub(crate) async fn task_sub_rest(&mut self, id: u16, t: u16, sub: &str, sep: &Sep) {
        use crate::gmcmd_cmds::Tgt;
        let d = self.target_desc(id, Tgt::Client(t), false);
        match sub {
            "uncomplete" if sep.is_number(2) => {
                let task_id = crate::gmcmd::to_int(&sep.a(2)) as u32;
                if task_id == 0 {
                    self.gm_msg(id, "Invalid task ID specified.");
                    return;
                }
                let name = self.tasks.get_task_name(task_id);
                let Some(had) = self.client_uncomplete_task(t, task_id).await else {
                    self.gm_msg(
                        id,
                        "That failed: the database could not be written. See the server log.",
                    );
                    return;
                };
                if had {
                    self.gm_msg(
                        id,
                        &format!("Successfully uncompleted {name} (ID {task_id}) for {d}."),
                    );
                } else {
                    let you = self.target_desc(id, Tgt::Client(t), true);
                    self.gm_msg(
                        id,
                        &format!(
                            "{you} {} not completed {name} (ID {task_id}).",
                            if id == t { "have" } else { "has" }
                        ),
                    );
                }
            }
            "purgetimers" => {
                // Client::PurgeTaskTimers
                let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
                let sql = format!(
                    "DELETE FROM `{}` WHERE character_id = {cid}",
                    self.db.t("character_task_timers")
                );
                if !self.gm_write(id, &sql).await {
                    return;
                }
                self.gm_msg(id, &format!("Task timers have been purged for {d}."));
                if id != t
                    && let Some(c) = self.entity.clients.get_mut(&t)
                {
                    c.message(0, "Your task timers have been purged by a GM.");
                }
            }
            "sharedpurge" => {
                if sep.a(2).eq_ignore_ascii_case("confirm") {
                    self.world
                        .send(crate::shared_tasks::OP_SHARED_TASK_PURGE_ALL_COMMAND, &[]);
                    return;
                }
                self.gm_msg(
                    id,
                    "[WARNING] This will purge all active Shared Tasks [confirm (#task sharedpurge confirm)]?",
                );
            }
            _ => {}
        }
    }

    /// `#guild status [Character ID|Character Name]` (the target client, or the caller)
    pub(crate) fn guild_status(&mut self, id: u16) {
        use crate::gmcmd_cmds::Tgt;
        let t = match self.gm_target(id) {
            Some(Tgt::Client(t)) => t,
            _ => id,
        };
        let Some((gid, cid, rank)) = self
            .entity
            .clients
            .get(&t)
            .map(|c| (c.guild_id, c.character_id, c.guildrank))
        else {
            self.gm_msg(id, "You must target someone or specify a character name.");
            return;
        };
        let you = self.target_desc(id, Tgt::Client(t), true);
        let is = if id == t { "are" } else { "is" };
        let text = if gid == crate::guilds::GUILD_NONE {
            format!("{you} {is} not in a guild.")
        } else {
            let name = self
                .guilds
                .get_guild_name(gid)
                .unwrap_or_default()
                .to_string();
            if self
                .guilds
                .guilds
                .get(&gid)
                .is_some_and(|g| g.leader == cid)
            {
                format!("{you} {is} the leader of {name}.")
            } else {
                let r = self.guilds.get_rank_name(gid, rank);
                format!("{you} {is} a(n) {r} of {name}.")
            }
        };
        self.gm_msg(id, &text);
    }

    /// `#guild details [Guild ID]`. Kept from C++: the "Guild Functions" header line prints its `{db_id}` braces
    /// literally. Not ported: `GetGuildListDirty` (always false).
    pub(crate) async fn guild_details(&mut self, id: u16, sep: &Sep) {
        if !sep.is_number(2) {
            self.gm_msg(id, "Usage: #guild details [Guild ID]");
            return;
        }
        let gid = crate::gmcmd::to_int(&sep.a(2)) as u32;
        if !self.guilds.guild_exists(gid) {
            self.gm_msg(id, &format!("Guild ID {gid} could not be found."));
            return;
        }
        let Some(g) = self.guilds.guilds.get(&gid) else {
            return;
        };
        let mut lines = vec![
            format!("Guild ID:         {}.", sep.a(2)),
            format!("Guild Name:       {}.", g.name),
            format!("Guild Leader ID:  {}.", g.leader),
            format!("Guild MinStatus:  {}.", g.minstatus),
            format!("Guild MOTD:       {}.", g.motd),
            format!("Guild MOTD Setter:{}.", g.motd_setter),
            format!("Guild Channel:    {}.", g.channel),
            format!("Guild URL:        {}.", g.url),
        ];
        for (i, n) in g.rank_names.iter().enumerate().skip(1) {
            lines.push(format!("Guild Rank:       {i} - {n}."));
        }
        let t = &g.tribute;
        let tribute = [
            format!("Guild Tribute:  Favor     {}", t.favor),
            format!(
                "Guild Tribute:  Tribute 1 {}/{}   - Tribute 2 {}/{}",
                t.id_1, t.id_1_tier, t.id_2, t.id_2_tier
            ),
            format!(
                "Guild Tribute:  Time Remaining {} - Enabled {}",
                t.time_remaining, t.enabled
            ),
        ];
        // functions[perm_id] = the guild_permissions row (id, guild_id, perm_id, permission), zero when there is none
        let mut rows = [[0u32; 4]; 31];
        for r in self
            .db
            .raw(&format!(
                "SELECT id, perm_id, permission FROM {} WHERE guild_id = {gid}",
                self.db.t("guild_permissions")
            ))
            .await
        {
            let n = |i: usize| -> u32 {
                r.get(i)
                    .and_then(|c| c.as_ref())
                    .and_then(|b| String::from_utf8_lossy(b).trim().parse().ok())
                    .unwrap_or(0)
            };
            if let Some(slot) = rows.get_mut(n(1) as usize) {
                *slot = [n(0), gid, n(1), n(2)];
            }
        }
        lines.push("Guild Functions:   {db_id} - {guild_id} - {perm_id} - {perm_value}.".into());
        for r in &rows[1..=crate::guilds::GUILD_MAX_FUNCTIONS as usize] {
            lines.push(format!(
                "Guild Function:   {} - {} - {} - {}.",
                r[0], r[1], r[2], r[3]
            ));
        }
        lines.extend(tribute);
        for c in self.entity.clients.values().filter(|c| c.guild_id == gid) {
            lines.push(format!(
                "PlayerName: {} ID: {} Rank: {} OptIn: {} DirtyList: false.",
                eq_db_repos::latin1_decode(&c.name),
                c.guild_id,
                c.guildrank,
                c.guild_tribute_opt_in
            ));
        }
        for l in lines {
            if let Some(c) = self.cl(id) {
                c.message(15, &l);
            }
        }
    }

    /// Mob::GMMove for a client: the new place and the position update to every client (the mover too)
    pub(crate) fn gm_move_client(&mut self, id: u16, to: [f32; 4]) {
        use crate::client::{float_to_eq10, float_to_eq12, float_to_eq19};
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.position = to;
        let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct = crate::pod::zeroed();
        u.spawn_id = id;
        u.set_x_pos(float_to_eq19(to[0]));
        u.set_y_pos(float_to_eq19(to[1]));
        u.set_z_pos(float_to_eq19(to[2]));
        u.set_heading(float_to_eq12(to[3]));
        u.set_delta_heading(float_to_eq10(0.0));
        self.entity.queue_clients(
            None,
            false,
            eq_rof2::ops::OP_ClientUpdate,
            crate::pod::bytes(&u),
        );
    }

    /// Client::ResetLeadershipAA: the ranks, points and experience are zero and the saved row goes
    pub(crate) async fn reset_leadership_aa(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.queue(eq_rof2::ops::OP_ClearLeadershipAbilities, vec![]);
        c.pp.leader_abilities = crate::pod::zeroed();
        c.pp.group_leadership_points = 0;
        c.pp.raid_leadership_points = 0;
        c.pp.group_leadership_exp = 0;
        c.pp.raid_leadership_exp = 0;
        let sql = format!(
            "DELETE FROM `{}` WHERE id = {}",
            self.db.t("character_leadership_abilities"),
            c.character_id
        );
        if !self.gm_write(id, &sql).await {
            return;
        }
    }
}

impl Server {
    /// `Client::GotoPlayer`: a character that logged in within ten minutes, wherever it is (the rows are read,
    /// no world server involved)
    pub(crate) async fn client_goto_player(&mut self, id: u16, name: &str) -> bool {
        self.writer.flush_all().await;
        let rows = self
            .db
            .raw(&format!(
                "SELECT zone_id, zone_instance, x, y, z, heading FROM `{}` WHERE name = '{}' AND last_login > (UNIX_TIMESTAMP() - 600) LIMIT 1",
                self.db.t("character_data"),
                eq_db_repos::escape(name)
            ))
            .await;
        let Some(r) = rows.first() else {
            return false;
        };
        let f = |i: usize| -> f64 {
            r[i].as_ref()
                .and_then(|v| String::from_utf8_lossy(v).trim().parse().ok())
                .unwrap_or(0.0)
        };
        let (zone, inst) = (f(0) as u32, f(1) as u32);
        if inst > 0 {
            if !self.db.check_instance_exists(inst as u16).await {
                if let Some(c) = self.cl(id) {
                    c.message(15, "Instance no longer exists...");
                }
                return false;
            }
            let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
            self.db.add_client_to_instance(inst as u16, cid).await;
        }
        let to = [f(2) as f32, f(3) as f32, f(4) as f32, f(5) as f32];
        self.zone_pc(
            id,
            zone,
            inst,
            to,
            0,
            crate::client::ZoneMode::ZoneSolicited,
        );
        true
    }

    /// `#summon [Character Name]` of a character that is not in this zone: ServerOP_ZonePlayer to world
    /// (`ignorerestrictions` 2, this zone and place)
    pub(crate) fn summon_offline_player(&mut self, id: u16, name: &str) {
        if !self.world.connected() {
            self.gm_msg(id, "World server is currently disconnected.");
            return;
        }
        let Some((short, inst)) = self
            .zone
            .as_ref()
            .map(|z| (z.short_name.clone(), z.instance_id))
        else {
            return;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut szp: crate::structs::emu::ServerZonePlayer_Struct = crate::pod::zeroed();
        crate::pod::strn0cpy(&mut szp.adminname, &c.name);
        szp.adminrank = c.admin;
        crate::pod::strn0cpy(&mut szp.name, name.as_bytes());
        crate::pod::strn0cpy(&mut szp.zone, short.as_bytes());
        szp.ignorerestrictions = 2;
        szp.instance_id = inst;
        szp.x_pos = c.position[0];
        szp.y_pos = c.position[1];
        szp.z_pos = c.position[2];
        self.world
            .send(crate::servertalk::OP_ZONE_PLAYER, crate::pod::bytes(&szp));
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;
    use crate::gmcmd_rest::tests::{gm, run};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn npc(s: &mut Server, name: &str) -> u16 {
        let t = std::sync::Arc::new(NpcType {
            name: name.into(),
            level: 5,
            max_hp: 50,
            current_hp: 50,
            ..Default::default()
        });
        s.add_npc(Npc::new(t, 0, [1.0, 2.0, 3.0, 4.0], None))
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    #[tokio::test]
    async fn ai_faction_and_spells_change_the_npc() {
        let (mut s, a, _) = gm();
        let n = npc(&mut s, "a_rat");
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#ai faction 77").await,
            ["a rat (".to_string() + &n.to_string() + ") is now on Faction 77."]
        );
        assert_eq!(s.entity.npcs[&n].npc_type.combat.faction, 77);
        assert_eq!(
            run(&mut s, a, "#ai spells x").await,
            ["Usage: #ai spells [Spell List ID] - Set an NPC's Spell List ID"]
        );
        // no database: the list is not found, the NPC has none
        let said = run(&mut s, a, "#ai spells 12").await;
        assert!(said[0].ends_with("is now using Spell List 12."), "{said:?}");
        assert_eq!(s.entity.npcs[&n].npc_type.npc_spells_id, 12);
        assert!(s.entity.npcs[&n].spell_ai.is_none());
        assert_eq!(
            run(&mut s, a, "#ai consider").await,
            ["Usage: #ai consider [Mob Name] - Show how an NPC considers a mob"]
        );
        let c = run(&mut s, a, "#ai consider Admin").await;
        assert!(c[0].contains(" considers yourself as "), "{c:?}");
    }

    #[tokio::test]
    async fn npcloot_show_and_corpse_inspectloot_list_the_loot() {
        let (mut s, a, _) = gm();
        let n = npc(&mut s, "a_rat");
        s.entity.npcs.get_mut(&n).unwrap().loot_coin.platinum = 5;
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#npcloot show").await,
            ["Money | 5 platinum"]
        );
        assert_eq!(
            run(&mut s, a, "#corpse inspectloot").await,
            ["You must target a corpse to use this command."]
        );
        assert_eq!(
            run(&mut s, a, "#corpse moveallgraveyard").await,
            ["There are no player corpses to move to the graveyard."]
        );
    }

    #[tokio::test]
    async fn nudge_moves_a_player_and_resetaa_leadership_clears_the_points() {
        let (mut s, a, b) = gm();
        s.cl(b).unwrap().position = [10.0, 20.0, 30.0, 40.0];
        target(&mut s, a, b);
        let said = run(&mut s, a, "#nudge x=1 h=2").await;
        assert!(
            said[0]
                .ends_with("to 11.00, 20.00, 30.00, 42.00 with offsets of 1.00, 0.00, 0.00, 2.00."),
            "{said:?}"
        );
        assert_eq!(s.entity.clients[&b].position, [11.0, 20.0, 30.0, 42.0]);
        s.cl(b).unwrap().pp.group_leadership_points = 3;
        let said = run(&mut s, a, "#resetaa leadership").await;
        assert!(
            said[0].starts_with("Successfully reset all Leadership AAs for "),
            "{said:?}"
        );
        assert_eq!({ s.entity.clients[&b].pp.group_leadership_points }, 0);
    }

    #[tokio::test]
    async fn uncomplete_removes_the_completed_task_and_guild_status_answers() {
        let (mut s, a, _) = gm();
        let c = s.cl(a).unwrap();
        c.tasks
            .completed_tasks
            .push(crate::tasks::CompletedTaskInformation {
                task_id: 7,
                completed_time: 1,
                activity_done: [false; crate::tasks::MAXACTIVITIESPERTASK],
            });
        assert_eq!(s.client_uncomplete_task(a, 7).await, Some(true));
        assert_eq!(s.client_uncomplete_task(a, 7).await, Some(false));
        s.cl(a).unwrap().guild_id = crate::guilds::GUILD_NONE;
        assert_eq!(
            run(&mut s, a, "#guild status").await,
            ["You are not in a guild."]
        );
        assert_eq!(
            run(&mut s, a, "#guild details x").await,
            ["Usage: #guild details [Guild ID]"]
        );
        assert_eq!(
            run(&mut s, a, "#guild details 9").await,
            ["Guild ID 9 could not be found."]
        );
    }
}
