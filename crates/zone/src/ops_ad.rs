//! Small client opcodes of upstream client_packet.cpp: the silent no-op arms, `Handle_OP_ClearSurname`,
//! `OP_SetRunMode`, `OP_ReloadUI`, `OP_YellForHelp`, `OP_PickZone`, `OP_BookButton`, `OP_FriendsWho`.
//! `OP_ChangePetName` is in pet_rename.rs, the aura opcodes in aura.rs.
use eq_rof2::EmuOp;
use eq_rof2::ops::*;

use crate::Server;

impl Server {
    /// The arms behind the main match. False = no handler (the caller logs it).
    pub(crate) async fn handle_ops_ad(&mut self, id: u16, op: EmuOp, d: &[u8]) -> bool {
        match op {
            // upstream returns at once
            OP_Heartbeat | OP_ClientTimeStamp | OP_CrashDump | OP_DumpName | OP_OpenInventory
            | OP_ItemViewUnknown | OP_WorldUnknown001 | OP_0x0193 | OP_GuildPeace | OP_GuildWar => {
            }
            OP_ClearSurname => self.change_last_name(id, ""),
            OP_FindPersonRequest => self.handle_find_person_request(id, d),
            OP_ChangePetName => self.handle_change_pet_name(id, d).await,
            OP_SetRunMode => {
                // size < sizeof(SetRunMode_Struct) (4)
                if d.len() < 4 {
                    crate::log!(
                        Error,
                        "Received invalid sized OP_SetRunMode: got [{}], expected [4]",
                        d.len()
                    );
                } else if let Some(c) = self.cl(id) {
                    c.runmode = d[0] != 0;
                }
            }
            OP_ReloadUI => self.handle_reload_ui(id).await,
            OP_YellForHelp => {
                self.entity.queue_close_clients(
                    id,
                    false,
                    100.0,
                    OP_YellForHelp,
                    &(id as u32).to_le_bytes(),
                );
            }
            // PickZone_Struct {int64 session_id; int32 selection_id}: upstream only checks the size
            OP_PickZone => {}
            OP_GuildLeader => self.handle_guild_leader(id, d).await,
            OP_GuildStatus => self.handle_guild_status(id, d),
            OP_GuildManageBanker => self.handle_guild_manage_banker(id, d).await,
            OP_BankerChange => self.handle_banker_change(id, d),
            OP_GuildBank => self.handle_guild_bank(id, d).await,
            OP_BookButton => self.handle_book_button(id, d).await,
            OP_FriendsWho => self.handle_friends_who(id, d),
            _ => return false,
        }
        true
    }

    /// Handle_OP_ReloadUI: a member gets the guild ranks, the members and the rank names again.
    async fn handle_reload_ui(&mut self, id: u16) {
        let Some((gid, name, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.name.clone(), c.is_in_a_guild()))
        else {
            return;
        };
        if !in_guild {
            return;
        }
        let name_str = String::from_utf8_lossy(&name).to_string();
        let members =
            crate::guilds::GuildManager::make_guild_members(&self.db, gid, &name_str).await;
        let ranks = self.guilds.make_guild_ranks_packets(gid, &name);
        let names = self.guilds.make_guild_rank_names_packets(gid);
        if let Some(c) = self.cl(id) {
            for (op, p) in ranks {
                c.queue(op, p);
            }
            // Client::SendGuildMembers: the list, world asked who is online, then the URL and
            // the channel again (the list clears them in the client)
            if let Some(m) = members {
                c.queue(OP_GuildMemberList, m);
            }
        }
        let char_id = self.cl(id).map_or(0, |c| c.character_id);
        crate::guilds::GuildManager::request_online_guild_members(&self.world, char_id, gid);
        let extra: Vec<Vec<u8>> = [true, false]
            .iter()
            .filter_map(|&url| self.guilds.url_channel_packet(gid, url))
            .collect();
        if let Some(c) = self.cl(id) {
            for p in extra {
                c.queue(OP_GuildUpdate, p);
            }
            for (op, p) in names {
                c.queue(op, p);
            }
        }
    }

    /// Handle_OP_BookButton: BookButton_Struct {int16 invslot; int32 target_id} (6 bytes). A recipe book
    /// teaches its recipes and is used up.
    async fn handle_book_button(&mut self, id: u16, d: &[u8]) {
        if d.len() != 6 {
            crate::log!(
                Error,
                "Size mismatch in OP_BookButton. expected [6] got [{}]",
                d.len()
            );
            return;
        }
        let slot = i16::from_le_bytes([d[0], d[1]]);
        let item_id = self
            .cl(id)
            .and_then(|c| c.items.inv.get(slot))
            .map(|i| i.item.ID);
        if let Some(item_id) = item_id {
            self.scribe_recipes(id, item_id).await;
            self.delete_item_in_inventory(id, slot, 1, true, true).await;
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_FinishWindow, vec![]);
        }
    }

    /// Client::FriendsWho: ServerFriendsWho_Struct {u32 FromID; char FromName[64]; char FriendsString[]}.
    fn handle_friends_who(&mut self, id: u16, d: &[u8]) {
        let Some(name) = self.cl(id).map(|c| c.name.clone()) else {
            return;
        };
        // world answers name by name: no more than a friends list holds (100 names of 64 bytes)
        let end = d.iter().position(|&b| b == 0).unwrap_or(d.len()).min(6500);
        let names: Vec<&[u8]> = d[..end].split(|&b| b == b',').take(100).collect();
        let mut p = vec![0u8; 68];
        p[0..4].copy_from_slice(&(id as u32).to_le_bytes());
        let n = name.len().min(63);
        p[4..4 + n].copy_from_slice(&name[..n]);
        p.extend_from_slice(&names.join(&b','));
        p.push(0);
        self.world.send(crate::servertalk::OP_FRIENDS_WHO, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    /// Handle_OP_ReloadUI -> Client::SendGuildMembers: after the member list, world is asked
    /// who is online and the URL and channel are sent again. Before, neither followed and the
    /// reloaded window showed every member offline and no URL or channel.
    #[tokio::test]
    async fn reload_ui_asks_world_and_resends_url_and_channel() {
        let (mut s, id) = fixture();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        s.guilds.guilds.insert(
            5,
            crate::guilds::Guild {
                id: 5,
                ..Default::default()
            },
        );
        s.cl(id).unwrap().guild_id = 5;
        s.handle_ops_ad(id, OP_ReloadUI, &[]).await;
        let ops: Vec<u16> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|f| u16::from_le_bytes([f[9], f[10]]))
            .collect();
        assert_eq!(ops, [crate::servertalk::OP_REQUEST_ONLINE_GUILD_MEMBERS]);
        let ups: Vec<u32> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_GuildUpdate)
            .map(|(_, d)| u32::from_le_bytes(d[..4].try_into().unwrap()))
            .filter(|a| *a <= 1)
            .collect();
        // between the ranks (5) and the rank names (4)
        assert_eq!(
            ups,
            [
                crate::guilds::GUILD_UPDATE_URL,
                crate::guilds::GUILD_UPDATE_CHANNEL
            ]
        );
    }

    #[tokio::test]
    async fn quiet_arms_run_mode_and_hostile_sizes() {
        let (mut s, id) = fixture();
        for op in [
            OP_Heartbeat,
            OP_ClientTimeStamp,
            OP_GuildPeace,
            OP_GuildWar,
            OP_PickZone,
        ] {
            assert!(s.handle_ops_ad(id, op, &[1, 2, 3]).await);
        }
        assert!(!s.handle_ops_ad(id, OP_Jump, &[]).await);
        // too short: the mode stays; any non-zero mode runs
        s.handle_ops_ad(id, OP_SetRunMode, &[1, 0]).await;
        assert!(!s.entity.clients[&id].runmode);
        s.handle_ops_ad(id, OP_SetRunMode, &[1, 0, 0, 0]).await;
        assert!(s.entity.clients[&id].runmode);
        s.handle_ops_ad(id, OP_SetRunMode, &[0, 9, 9, 9]).await;
        assert!(!s.entity.clients[&id].runmode);
        // not in a guild: ReloadUI sends nothing; wrong BookButton size does nothing, no window
        s.handle_ops_ad(id, OP_ReloadUI, &[]).await;
        s.handle_ops_ad(id, OP_BookButton, &[0; 5]).await;
        assert!(s.entity.clients[&id].outbox.is_empty());
        // a book button for an empty slot still closes the window
        s.handle_ops_ad(id, OP_BookButton, &[9, 0, 0, 0, 0, 0])
            .await;
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(o, _)| *o == OP_FinishWindow)
        );
        // a friends string without a terminator or an empty packet never panics
        s.handle_ops_ad(id, OP_FriendsWho, b"abc").await;
        s.handle_ops_ad(id, OP_FriendsWho, &[]).await;
    }
}
