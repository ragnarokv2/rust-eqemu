//! `Bot::LoadAndSpawnAllZonedBots` (zone/bot.cpp:3903) and `BotDatabase::LoadGroupedBotsByGroupID`
//! (bot_database.cpp): the bots of the owner's group come into the zone with the owner.
//!
//! Not yet: the `LoadOwnerOptions` read that precedes it in `Handle_Connect_OP_ZoneEntry`
//! (client_packet.cpp:1643), raid bots (B7), and `Group::UpdatePlayer(bot)` beyond resending the group
//! packet to the members that are clients.

use eq_db_repos::tables::group_id::GroupId;

use crate::Server;

impl Server {
    /// `BotDatabase::LoadGroupedBotsByGroupID`: the ids of the group's members that are bots of `owner_id`.
    async fn bot_grouped_ids(&self, owner_id: u32, group_id: u32) -> Option<Vec<u32>> {
        if group_id == 0 || owner_id == 0 {
            return None;
        }
        let mut c = self.db.conn().await.ok()?;
        let rows = self
            .db
            .repo::<GroupId>()
            .get_where(
                &mut c,
                &format!(
                    "`group_id` = {group_id} AND `bot_id` != 0 AND `name` IN (SELECT `name` FROM `{}` WHERE `owner_id` = {owner_id})",
                    self.db.t("bot_data")
                ),
            )
            .await
            .ok()?;
        Some(rows.into_iter().map(|r| r.bot_id).collect())
    }

    /// `Bot::LoadAndSpawnAllZonedBots(bot_owner)`: spawns the owner's grouped bots, up to the spawn limits;
    /// a bot over a limit leaves the group.
    pub async fn bot_load_and_spawn_zoned(&mut self, owner: u16) {
        let Some((name, cid)) = self.entity.clients.get(&owner).map(|c| {
            (
                String::from_utf8_lossy(&c.name).into_owned(),
                c.character_id,
            )
        }) else {
            return;
        };
        let Some(gid) = self.groups.get_group_by_client_name(&name).map(|g| g.id) else {
            return;
        };
        // one limit per class (1..=16) and the total
        let mut class_limits = [0i64; 16];
        for (i, l) in class_limits.iter_mut().enumerate() {
            *l = self.bot_spawn_limit(owner, i as u8 + 1).await;
        }
        let total_limit = self.bot_spawn_limit(owner, 0).await;
        let Some(ids) = self.bot_grouped_ids(cid, gid).await else {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(0, "Failed to load grouped bots by group ID.");
            }
            return;
        };
        let (mut spawned, mut by_class) = (0i64, [0i64; 16]);
        for bot_id in ids {
            let Some(npc) = self.bot_load(bot_id).await else {
                continue;
            };
            let bot_name = String::from_utf8_lossy(&npc.name).into_owned();
            let ci = usize::from(npc.class_.clamp(1, 16)) - 1;
            if (total_limit >= 0 && spawned >= total_limit)
                || (class_limits[ci] >= 0 && by_class[ci] >= class_limits[ci])
            {
                self.remove_group_member(gid, &bot_name).await;
                continue;
            }
            let Some(id) = self.bot_spawn(npc, owner).await else {
                continue;
            };
            spawned += 1;
            by_class[ci] += 1;
            // g->UpdatePlayer(b): the group's clients get the member list again
            if let Some(g) = self.groups.get_group(gid).cloned() {
                let members: Vec<u16> = self
                    .entity
                    .clients
                    .iter()
                    .filter(|(_, c)| g.has_member(&String::from_utf8_lossy(&c.name)))
                    .map(|(&i, _)| i)
                    .collect();
                for m in members {
                    if let Some(c) = self.entity.clients.get_mut(&m) {
                        crate::groups::send_group_update_packet(c, &g);
                    }
                }
                // b->SetFollowID(owner) when the owner and the bot are both members
                if g.has_member(&name)
                    && g.has_member(&bot_name)
                    && let Some(n) = self.entity.npcs.get_mut(&id)
                {
                    n.follow_id = owner;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::client::Client;
    use crate::groups::Group;
    use crate::itest;

    /// bot.cpp:3903-3911: only an owner in a group spawns bots; with no database reachable the read fails
    /// and nothing spawns (bot.cpp:3921-3924).
    #[tokio::test]
    async fn nothing_spawns_without_a_group_or_a_database() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 42;
        c.name = b"Owner".to_vec();
        let owner = s.entity.add_client(c);
        s.bot_load_and_spawn_zoned(owner).await;
        assert!(s.entity.npcs.is_empty());
        let mut g = Group::new(5, "Owner".into());
        g.add_member("Owner".into(), 42, false);
        s.groups.groups.insert(5, g);
        s.bot_load_and_spawn_zoned(owner).await;
        assert!(s.entity.npcs.is_empty());
    }
}
