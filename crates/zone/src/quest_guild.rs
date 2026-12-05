//! `eq.create_guild(name, leader)` and `eq.set_guild(guild_id, rank)` (`QuestManager::CreateGuild` / `SetGuild`).
//!
//! Kept as upstream: `CreateGuild` puts the *initiator* into the new guild as its leader (not the named leader),
//! and tells the world "Guild Created | ..." as a Yellow emote to the quest troupe (status 80). Shortcut: `set_guild`
//! only joins (a guild that exists); leaving (`GUILD_NONE`) is not ported.

use crate::Server;
use crate::guilds::{
    APPEARANCE_GUILD_ID, APPEARANCE_GUILD_RANK, APPEARANCE_GUILD_SHOW, GUILD_LEADER,
    GUILD_MAX_RANK, GUILD_RANK_NONE, GUILD_RECRUIT,
};

const QUEST_TROUPE: i16 = 80;
const YELLOW: u32 = 15;

impl Server {
    fn guild_error(&mut self, msg: &str) {
        self.send_emote_message_min(None, 0, QUEST_TROUPE, YELLOW, msg);
    }

    /// ZoneGuildManager::SetGuild(client, guild_id, rank) for a guild that exists: a rank above
    /// the last is refused, rank 0 is a recruit, the same guild again changes nothing, and the
    /// old guild (the row is replaced) learns of the leave with the char refresh.
    pub(crate) async fn quest_set_guild(&mut self, id: u16, gid: u32, rank: u8) {
        let Some((char_id, current)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.character_id, c.guild_id))
        else {
            return;
        };
        if rank > GUILD_MAX_RANK || self.guilds.get_guild_name(gid).is_none() {
            return;
        }
        let rank = if rank == GUILD_RANK_NONE {
            GUILD_RECRUIT
        } else {
            rank
        };
        if current == gid {
            return;
        }
        let old = if current == crate::guilds::GUILD_NONE {
            0
        } else {
            current
        };
        self.guilds.set_guild(&self.db, char_id, gid, rank).await;
        if let Some(c) = self.cl(id) {
            c.guild_id = gid;
            c.guildrank = rank;
            c.guild_show = true;
        }
        self.send_appearance(id, APPEARANCE_GUILD_ID, gid, true);
        self.send_appearance(id, APPEARANCE_GUILD_RANK, u32::from(rank), true);
        self.send_appearance(id, APPEARANCE_GUILD_SHOW, 1, true);
        crate::guilds::GuildManager::send_char_refresh(&self.world, old, gid, char_id);
    }

    pub(crate) async fn quest_create_guild(&mut self, initiator: u16, name: &str, leader: &str) {
        let character_id = self.character_id_by_name(leader).await;
        if character_id == 0 {
            self.guild_error("Guild Error | Guild leader not found.");
            return;
        }
        if let Some(existing) = self.guilds.find_guild_by_leader(character_id) {
            let gname = self
                .guilds
                .get_guild_name(existing)
                .unwrap_or("Unknown")
                .to_string();
            self.guild_error(&format!(
                "Guild Error | {leader} already is the leader of {gname} ({existing})."
            ));
            return;
        }
        match self.guilds.create_guild(&self.db, name, character_id).await {
            Err(_) => self.guild_error("Guild Error | Guild creation failed."),
            Ok(gid) => {
                self.guild_error(&format!(
                    "Guild Created | Leader: {leader} ({character_id}) ID: {gid}"
                ));
                crate::guilds::GuildManager::send_guild_refresh(
                    &self.world,
                    gid,
                    true,
                    true,
                    true,
                    true,
                );
                crate::guilds::GuildManager::send_to_world_send_guild_list(&self.world);
                if self.entity.clients.contains_key(&initiator) {
                    self.quest_set_guild(initiator, gid, GUILD_LEADER).await;
                } else {
                    self.guild_error(
                        "Unable to set guild leader's guild in the database. Use #guild set.",
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn a_missing_leader_is_told_to_the_quest_troupe_and_a_missing_guild_changes_nothing() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut gm = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        gm.admin = 80;
        let a = s.entity.add_client(gm);
        let plain = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let b = s.entity.add_client(plain);
        s.quest_create_guild(a, "Name", "Nobody").await;
        let lines = |s: &mut crate::Server, id| s.entity.clients.get_mut(&id).unwrap().outbox.len();
        assert!(lines(&mut s, a) > 0, "the troupe hears of it");
        assert_eq!(lines(&mut s, b), 0, "a player does not");
        s.quest_set_guild(b, 77, 3).await;
        assert_ne!(s.entity.clients[&b].guild_id, 77);
    }

    /// ZoneGuildManager::SetGuild: rank 0 joins as a recruit, a rank above 8 is refused, the
    /// same guild again keeps the rank. Before, any rank was taken and a rejoin reset it.
    #[tokio::test]
    async fn set_guild_clamps_and_refuses_like_the_guild_manager() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.guilds.guilds.insert(
            5,
            crate::guilds::Guild {
                id: 5,
                name: "Five".into(),
                ..Default::default()
            },
        );
        let c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        s.quest_set_guild(id, 5, 9).await;
        assert_ne!(s.entity.clients[&id].guild_id, 5, "rank 9 is refused");
        s.quest_set_guild(id, 5, 0).await;
        let c = &s.entity.clients[&id];
        assert_eq!((c.guild_id, c.guildrank), (5, crate::guilds::GUILD_RECRUIT));
        s.quest_set_guild(id, 5, 2).await;
        assert_eq!(
            s.entity.clients[&id].guildrank,
            crate::guilds::GUILD_RECRUIT,
            "same guild: no change"
        );
    }
}
