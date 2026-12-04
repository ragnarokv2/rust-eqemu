//! #guild (zone/gm_commands/guild.cpp, upstream 1d9cb5c). create, delete, info, set, setleader and setrank
//! are the handler of chat.rs (`handle_gm_guild_command`); help, list, search and rename are here with the
//! upstream answers, as are status and details. test does nothing (its C++ body is commented out).

use crate::Server;
use crate::gmcmd::{Sep, to_int};

const USAGE: [&str; 12] = [
    "#guild create [Character ID|Character Name] [Guild Name]",
    "#guild delete [Guild ID]",
    "#guild details [Guild ID]",
    "#guild help",
    "#guild info [Guild ID]",
    "#guild list",
    "#guild rename [Guild ID] [New Name]",
    "#guild search [Search Criteria]",
    "#guild set [Character ID|Character Name] [Guild ID] (Guild ID 0 is Guildless)",
    "#guild setleader [Guild ID] [Character ID|Character Name]",
    "#guild setrank [Character ID|Character Name] [Rank]",
    "#guild status [Character ID|Character Name]",
];

impl Server {
    pub(crate) async fn run_command_rest11(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_guild" => self.cmd_guild(id, sep).await,
            _ => return false,
        }
        true
    }

    async fn cmd_guild(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1).to_lowercase();
        let known = [
            "create",
            "delete",
            "help",
            "info",
            "list",
            "rename",
            "search",
            "set",
            "setleader",
            "setrank",
            "status",
            "details",
            "test",
        ];
        if sep.argnum == 0 || !known.contains(&sub.as_str()) || sub == "help" {
            for m in USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        match sub.as_str() {
            "list" => self.guild_list(id, "").await,
            "search" => {
                let crit = sep.plus(2);
                if crate::gmcmd::is_number(&sep.a(2)) {
                    self.guild_describe_one(id, to_int(&sep.a(2)) as u32).await;
                } else {
                    self.guild_list(id, &crit).await;
                }
            }
            "rename" => self.guild_rename(id, sep).await,
            "status" => self.guild_status(id),
            "details" => self.guild_details(id, sep).await,
            // the C++ body of test is commented out
            "test" if !sep.is_number(2) => self.gm_msg(id, "Usage: #guild test [Guild ID]"),
            "test" => {}
            _ => {
                let rest = sep.plus(1);
                self.handle_gm_guild_command(id, &rest).await;
            }
        }
    }

    async fn guild_leader_text(&self, leader: u32) -> String {
        let name = self.char_name_by_id(leader).await;
        if name.is_empty() {
            String::new()
        } else {
            format!("Leader: {name} ({leader}) ")
        }
    }

    /// ZoneGuildManager::ListGuilds(client, guild id)
    async fn guild_describe_one(&mut self, id: u16, guild_id: u32) {
        if self.guilds.guilds.is_empty() {
            self.gm_msg(id, "There are no Guilds to list.");
            return;
        }
        let Some((gid, leader, name)) = self
            .guilds
            .guilds
            .get(&guild_id)
            .map(|g| (g.id, g.leader, g.name.clone()))
        else {
            self.gm_msg(
                id,
                &format!("Guild ID {guild_id} does not exist or is invalid."),
            );
            return;
        };
        let l = self.guild_leader_text(leader).await;
        self.gm_msg(id, &format!("Guild {gid} | {l}Name: {name}"));
    }

    /// ZoneGuildManager::ListGuilds(client, search criteria)
    async fn guild_list(&mut self, id: u16, crit: &str) {
        let rows: Vec<(u32, u32, String)> = self
            .guilds
            .guilds
            .iter()
            .map(|(k, g)| (*k, g.leader, g.name.clone()))
            .collect();
        if rows.is_empty() {
            self.gm_msg(id, "There are no Guilds to list.");
            return;
        }
        if crit.is_empty() {
            self.gm_msg(
                id,
                &format!(
                    "Listing {} Guild{}.",
                    rows.len(),
                    if rows.len() != 1 { "s" } else { "" }
                ),
            );
        }
        let lc = crit.to_lowercase();
        let mut found = 0;
        for (gid, leader, name) in rows {
            if !lc.is_empty() && !name.to_lowercase().contains(&lc) {
                continue;
            }
            let l = self.guild_leader_text(leader).await;
            self.gm_msg(id, &format!("Guild {gid} | {l}Name: {name}"));
            found += 1;
        }
        let m = if crit.is_empty() {
            String::new()
        } else {
            format!(" matching '{crit}'")
        };
        self.gm_msg(
            id,
            &format!(
                "Found {found} Guild{}{m}.",
                if found != 1 { "s" } else { "" }
            ),
        );
    }

    async fn guild_rename(&mut self, id: u16, sep: &Sep) {
        if !sep.is_number(2) {
            self.gm_msg(id, "Usage: #guild rename [Guild ID] [New Guild Name]");
            return;
        }
        let gid = to_int(&sep.a(2)) as u32;
        if !self.guilds.guild_exists(gid) {
            self.gm_msg(id, &format!("Guild ID {gid} could not be found."));
            return;
        }
        let new_name = sep.plus(3);
        let sql = format!(
            "UPDATE {} SET `name` = '{}' WHERE `id` = {gid}",
            self.db.t("guilds"),
            crate::gmcmd_cmds::escape(&new_name)
        );
        let ok = self.db.raw_ok(&sql).await.is_some();
        if ok {
            self.guilds.refresh_guild(&self.db, gid).await;
            crate::guilds::GuildManager::send_guild_refresh(
                &self.world,
                gid,
                true,
                false,
                false,
                false,
            );
        }
        self.gm_msg(
            id,
            &format!(
                "Guild {} Renamed | Name: {new_name} ({gid})",
                if ok { "Successfully" } else { "Unsuccessfully" }
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn guild_help_list_search_and_rename() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#guild").await.len(), 12);
        assert_eq!(run(&mut s, a, "#guild help").await.len(), 12);
        assert_eq!(
            run(&mut s, a, "#guild list").await,
            ["There are no Guilds to list."]
        );
        assert_eq!(
            run(&mut s, a, "#guild rename x").await,
            ["Usage: #guild rename [Guild ID] [New Guild Name]"]
        );
        assert_eq!(
            run(&mut s, a, "#guild rename 5 Foo").await,
            ["Guild ID 5 could not be found."]
        );
        assert_eq!(
            run(&mut s, a, "#guild status").await,
            ["You are not in a guild."]
        );
    }
}
