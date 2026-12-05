//! questmgr.cpp `QuestManager::spawn_from_spawn2` (`eq.spawn_from_spawn2(spawn2_id)`) and
//! `Zone::SendDiscordMessage(webhook_name, message)` (`eq.discord_send(webhook, message)`) - upstream 1d9cb5c.
//!
//! `spawn_from_spawn2` spawns the NPC of a spawn point of this zone at once, whatever its timer, enabled flag or
//! condition says (the condition only picks the NPC of the group): the spawn group is loaded when the zone
//! does not have it, the respawn time is cleared, and the NPC is made like the spawn point makes it (loot,
//! spells, roambox, grid). Nothing is spawned when the point is unknown, the group is empty, the NPC type is
//! missing, or its `unique_spawn_by_name` / `spawn_limit` is met. Not ported: the weighted random waypoint of a
//! `wp_spawns` group (the point's own position is used).

use crate::movement;
use crate::npc::Npc;
use crate::{Server, log};
use eq_map::Vec3;

/// `DiscordWebhookMessage_Struct`: the webhook id and a 2000 byte message
const DISCORD_MESSAGE_LEN: usize = 2000;
const OP_DISCORD_WEBHOOK_MESSAGE: u16 = 0x4008;

/// ServerOP_SpawnStatusChange
const OP_SPAWN_STATUS_CHANGE: u16 = 0x0040;

impl Server {
    /// `QuestManager::enable_spawn2` / `disable_spawn2`: the point's `spawn2_disabled` row of this instance
    /// (ZoneDatabase::UpdateSpawn2Status), then ServerOP_SpawnStatusChange to world, which every zone of the
    /// instance (this one too) applies.
    pub(crate) async fn quest_spawn2_status(&mut self, spawn2_id: u32, enabled: bool) {
        use eq_db_repos::tables::spawn2_disabled::Spawn2Disabled;
        let instance_id = self.zone.as_ref().map_or(0, |z| z.instance_id);
        if let Ok(mut c) = self.db.conn().await {
            let repo = self.db.repo::<Spawn2Disabled>();
            let rows = crate::db::ok(
                repo.get_where(
                    &mut c,
                    &format!("spawn2_id = {spawn2_id} and instance_id = {instance_id}"),
                )
                .await,
                "UpdateSpawn2Status",
            );
            let mut row = rows.into_iter().next().unwrap_or_default();
            // 1 = enabled 0 = disabled
            row.disabled = i16::from(!enabled);
            if row.id != 0 {
                crate::db::ok(repo.update_one(&mut c, &row).await, "UpdateSpawn2Status");
            } else {
                row.spawn2_id = spawn2_id as i32;
                row.instance_id = instance_id as i32;
                crate::db::ok(repo.insert_one(&mut c, row).await, "UpdateSpawn2Status");
            }
        }
        // ServerSpawnStatusChange_Struct { id u32, new_status u8, instance_id u32 }
        let mut b = spawn2_id.to_le_bytes().to_vec();
        b.extend([u8::from(enabled), 0, 0, 0]);
        b.extend(instance_id.to_le_bytes());
        self.world.send(OP_SPAWN_STATUS_CHANGE, &b);
    }

    /// `QuestManager::spawn_from_spawn2`: the entity id of the NPC made.
    pub(crate) async fn quest_spawn_from_spawn2(&mut self, spawn2_id: u32) -> Option<u16> {
        let z = self.zone.as_ref()?;
        let idx = z
            .spawns
            .spawn2_list
            .iter()
            .position(|s| s.spawn2_id == spawn2_id)?;
        let gid = z.spawns.spawn2_list[idx].spawngroup_id;
        if !z.spawns.spawn_group_list.contains_key(&gid) {
            let mut list = std::mem::take(&mut self.zone.as_mut()?.spawns.spawn_group_list);
            self.db.load_spawn_groups_by_id(gid as i32, &mut list).await;
            self.zone.as_mut()?.spawns.spawn_group_list = list;
        }
        let tod = self.tod();
        let sp = &mut self.zone.as_mut()?.spawns;
        let group = sp.spawn_group_list.get(&gid)?.clone();
        let cond = sp.spawn2_list[idx].condition_id;
        let condition_value = if cond > 0 {
            sp.conditions.get_local(cond) as u16
        } else {
            1
        };
        let npcid =
            group.get_npc_type(condition_value, &self.npcs.limits, &tod, sp.random.as_mut());
        if npcid == 0 {
            return None;
        }
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let mut table = std::mem::take(&mut sp.npctable);
        let tmp = self
            .db
            .load_npc_types_data(&mut table, npcid, None, disable_last)
            .await;
        self.zone.as_mut()?.spawns.npctable = table;
        let tmp = tmp?;
        if tmp.unique_spawn_by_name
            && self
                .entity
                .npcs
                .values()
                .any(|n| n.npc_type.name.eq_ignore_ascii_case(&tmp.name))
        {
            return None;
        }
        if tmp.spawn_limit > 0
            && !crate::spawngroup::limit_check_type(
                &self.npcs.limits,
                npcid,
                tmp.spawn_limit as i32,
            )
        {
            return None;
        }
        self.update_respawn_time(spawn2_id, 0).await;
        let sp = &mut self.zone.as_mut()?.spawns;
        let s = &mut sp.spawn2_list[idx];
        s.current_npc_id = npcid;
        let (loc, anim) = ([s.x, s.y, s.z, s.heading], s.anim);
        let tmp = match self.npc_hooks.npc_type(&self.rules, &tmp) {
            Some(t) => std::sync::Arc::new(t),
            None => tmp,
        };
        let sp = &mut self.zone.as_mut()?.spawns;
        let level_roll = (tmp.maxlevel > tmp.level)
            .then(|| sp.random.int(tmp.level as i32, tmp.maxlevel as i32) as u8);
        let mut npc = Npc::new(tmp, spawn2_id, loc, level_roll);
        movement::send_to(
            sp.map.as_ref(),
            sp.water.as_ref(),
            &self.rules,
            &mut npc,
            Vec3::new(loc[0], loc[1], loc[2]),
        );
        npc.guard_point = npc.position;
        if npc.guard_point[3] == 0.0 {
            npc.guard_point[3] = 0.0001;
        }
        self.npc_add_loot_table(&mut npc).await;
        self.npc_add_spells(&mut npc).await;
        self.npc_add_extra_spells(&mut npc).await;
        npc.spawn_group_id = gid;
        npc.guard_anim = anim;
        npc.appearance = anim;
        let nid = self.add_npc(npc);
        self.zone.as_mut()?.spawns.spawn2_list[idx].npc = Some(nid);
        self.npcs.limits.insert(nid, (gid, npcid));
        if group.roamdist > 0.0
            && let Some(n) = self.entity.npcs.get_mut(&nid)
        {
            movement::ai_set_roambox(
                n,
                group.roamdist,
                group.roambox[0],
                group.roambox[1],
                group.roambox[2],
                group.roambox[3],
                group.delay as u32,
                group.min_delay as u32,
            );
        }
        // InstantGrids
        if !self.zone.as_ref()?.spawns.initgrids_timer.enabled() {
            self.spawn2_load_grid(idx, 0);
        }
        Some(nid)
    }

    /// `Zone::SendDiscordMessage(webhook_name, message)`: every webhook of that name gets the message (and a
    /// newline) through the world server; none by that name is logged.
    pub(crate) fn send_discord_message(&mut self, webhook_name: &str, message: &str) {
        let mut found = false;
        for w in eq_log::instance()
            .webhooks()
            .iter()
            .filter(|w| w.webhook_name == webhook_name)
        {
            found = true;
            let mut p = (w.id as u32).to_le_bytes().to_vec();
            let text = format!("{message}\n");
            let mut b = text.into_bytes();
            // strn0cpy(q->message, message, 2000): at most 1999 bytes and a terminator
            b.truncate(DISCORD_MESSAGE_LEN - 1);
            b.resize(DISCORD_MESSAGE_LEN, 0);
            p.extend(b);
            self.world.send(OP_DISCORD_WEBHOOK_MESSAGE, &p);
        }
        if !found {
            log!(
                Discord,
                "Did not find valid webhook by webhook name [{webhook_name}]"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Server;

    /// A message to a webhook name nobody has goes nowhere (and does not panic); a spawn point the zone does
    /// not have spawns nothing.
    #[tokio::test]
    async fn unknown_webhook_and_unknown_spawn_point_do_nothing() {
        let (mut s, _): (Server, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.send_discord_message("no-such-webhook", "hello");
        assert_eq!(s.quest_spawn_from_spawn2(424242).await, None);
    }

    /// eq.disable_spawn2 / enable_spawn2: world hears ServerOP_SpawnStatusChange {id, status, instance}; the
    /// point here changes only when world sends it back (as in the C++).
    #[tokio::test]
    async fn spawn2_status_goes_through_world() {
        let (mut s, _): (Server, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world
            .on_event(&crate::servertalk::LinkEvent::Connected(tx));
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 7, 0, "qeynos2", 0, 0,
        ));
        s.quest_spawn2_status(55, false).await;
        let f = rx.try_recv().expect("a packet to world");
        assert_eq!(
            u16::from_le_bytes([f[9], f[10]]),
            super::OP_SPAWN_STATUS_CHANGE
        );
        let inst = s.zone.as_ref().unwrap().instance_id;
        let mut want = 55u32.to_le_bytes().to_vec();
        want.extend([0, 0, 0, 0]);
        want.extend(inst.to_le_bytes());
        assert_eq!(&f[11..], &want[..]);
    }
}
