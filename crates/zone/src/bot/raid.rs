//! Bot raids: zone/bot_raid.cpp (`Raid::GetRaidGroupMembers`, `GetRaidBotMembers`, `GetRaidGroupBotMembers`,
//! `HandleBotGroupDisband`, `HandleOfflineBots`, `Bot::ProcessRaidInvite`, `CreateBotRaid`, `ProcessBotGroupAdd`,
//! `Client::SpawnRaidBotsOnConnect`) with the `Raid::AddBot` (raids.cpp:207) and `Bot::RemoveBotFromRaid`
//! (bot.cpp:7243) they use, on the raid model of raids.rs (names) and the group code (groups.rs).
//!
//! `Group::JoinRaidXTarget` needs no code here: the haters of a raid are worked out from its members by name
//! (`xtarget_haters`, xtargets.rs), so there is no manager to merge. `Raid::SendRaidGroupRemove` is not sent
//! (upstream builds its packet and never sends it).

use super::commands::db as bdb;
use crate::Server;
use crate::raids::{
    MAX_RAID_GROUPS, MAX_RAID_MEMBERS, OP_RAID_ADD, RAID_GROUPLESS, Raid, RaidMember,
};

/// `MAX_GROUP_MEMBERS`
const MAX_GROUP_MEMBERS: usize = 6;
/// `Chat::Red`
const RED: u32 = 13;
/// `RAID_IS_FULL`
const RAID_IS_FULL: u32 = 5048;

impl Server {
    /// `EntityList::GetBotByBotName(name)`: the entity id of the bot of this name in the zone.
    pub(crate) fn bot_entity_by_name(&self, name: &str) -> Option<u16> {
        self.entity
            .npcs
            .iter()
            .filter(|(_, n)| n.bot.is_some() && !n.p_depop)
            .find(|(_, n)| eq_db_repos::latin1_decode(&n.name).eq_ignore_ascii_case(name))
            .map(|(&id, _)| id)
    }

    /// `m.member`: the member is a client or a bot of this zone.
    fn raid_member_here(&self, name: &str) -> bool {
        self.entity.by_name(name.as_bytes()).is_some() || self.bot_entity_by_name(name).is_some()
    }

    fn bot_name(&self, bot: u16) -> String {
        self.entity
            .npcs
            .get(&bot)
            .map(|n| eq_db_repos::latin1_decode(&n.name))
            .unwrap_or_default()
    }

    pub(crate) fn bot_owner_cid(&self, bot: u16) -> u32 {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.owner_character_id)
    }

    /// `Raid::GetRaidGroupMembers(gid)`: the members of the raid group that are here.
    pub(crate) fn raid_group_members(&self, rid: u32, gid: u32) -> Vec<RaidMember> {
        let Some(r) = self.raids.raids.get(&rid) else {
            return vec![];
        };
        r.members
            .iter()
            .filter(|m| m.group == gid && self.raid_member_here(&m.name))
            .cloned()
            .collect()
    }

    /// `Raid::GetRaidBotMembers(owner)`: the bots of the raid that are here; `owner` (a character id, 0 for
    /// any) picks the bots of that owner.
    pub(crate) fn raid_bot_members(&self, rid: u32, owner: u32) -> Vec<u16> {
        let Some(r) = self.raids.raids.get(&rid) else {
            return vec![];
        };
        r.members
            .iter()
            .filter_map(|m| self.bot_entity_by_name(&m.name))
            .filter(|&b| owner == 0 || self.bot_owner_cid(b) == owner)
            .collect()
    }

    /// `Raid::GetRaidGroupBotMembers(gid)`: the bots of the raid group that are here, each twice (upstream
    /// pushes every bot twice).
    pub(crate) fn raid_group_bot_members(&self, rid: u32, gid: u32) -> Vec<u16> {
        let Some(r) = self.raids.raids.get(&rid) else {
            return vec![];
        };
        r.members
            .iter()
            .filter(|m| m.group == gid)
            .filter_map(|m| self.bot_entity_by_name(&m.name))
            .flat_map(|b| [b, b])
            .collect()
    }

    /// `Raid::AddBot(b, group, raid_leader, group_leader, looter)` (raids.cpp:207)
    pub(crate) async fn raid_add_bot(
        &mut self,
        rid: u32,
        bot: u16,
        group: u32,
        raid_leader: bool,
        group_leader: bool,
        looter: bool,
    ) {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return;
        };
        let Some(bot_id) = n.bot.as_deref().map(|b| b.bot_id) else {
            return;
        };
        let m = RaidMember {
            name: eq_db_repos::latin1_decode(&n.name),
            character_id: 0,
            bot_id,
            group,
            class: n.class_,
            level: n.level,
            is_group_leader: group_leader,
            is_raid_leader: raid_leader,
            is_looter: looter,
            ..Default::default()
        };
        let Some(r) = self.raids.raids.get_mut(&rid) else {
            return;
        };
        // REPLACE INTO raid_members: the same name is replaced
        r.members.retain(|o| !o.name.eq_ignore_ascii_case(&m.name));
        r.members.push(m.clone());
        if raid_leader {
            r.leader = m.name.clone();
        }
        self.raid_db_save_member(rid, &m).await;
        // GroupUpdate(group), or for a groupless bot the owner's leadership AAs
        if group < MAX_RAID_GROUPS {
            self.raid_group_update(rid, group, false);
        } else if let Some(owner) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        {
            self.send_group_leadership_aa_to(rid, owner, RAID_GROUPLESS);
        }
        self.send_raid_add_all(rid, &m.name);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.raid.grouped = true;
        }
        self.raid_world_send(OP_RAID_ADD, rid, group, &m.name);
    }

    /// The bot side of `Raid::RemoveMember`: the bot follows its owner again and forgets the raid.
    pub(crate) fn bot_left_raid(&mut self, name: &str) {
        if !self.rules.b("Bots:Enabled") {
            return;
        }
        let Some(bot) = self.bot_entity_by_name(name) else {
            return;
        };
        let owner = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner);
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            if let Some(o) = owner {
                n.follow_id = o;
            }
            n.combat.target = None;
            if let Some(b) = n.bot.as_deref_mut() {
                b.raid = Default::default();
            }
        }
    }

    /// `Bot::RemoveBotFromRaid(bot)` (bot.cpp:7243). `RemoveMember` here also does the group update and the
    /// disband of an empty raid that upstream does after it.
    pub(crate) async fn bot_remove_from_raid(&mut self, bot: u16) {
        let name = self.bot_name(bot);
        if let Some(rid) = self.raid_id_of(&name) {
            // SendRaidGroupRemove builds its packet and drops it
            Box::pin(self.raid_remove_member(rid, &name)).await;
        }
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.raid = Default::default();
        }
    }

    /// `Raid::HandleBotGroupDisband(owner, gid)`: the bots of the group (or, for no group, of the owner) leave
    /// the raid; a bot group whose leader is among them goes whole.
    pub(crate) async fn raid_handle_bot_group_disband(&mut self, rid: u32, owner: u32, gid: u32) {
        let bots = if gid != RAID_GROUPLESS {
            self.raid_group_bot_members(rid, gid)
        } else {
            self.raid_bot_members(rid, owner)
        };
        for b in bots {
            let name = self.bot_name(b);
            let leads = self
                .raids
                .raids
                .get(&rid)
                .is_some_and(|r| r.member(&name).is_some_and(|m| m.is_group_leader));
            if gid != RAID_GROUPLESS && leads {
                let group = self
                    .raids
                    .raids
                    .get(&rid)
                    .map_or(RAID_GROUPLESS, |r| r.group_of(&name));
                for m in self.raid_group_members(rid, group) {
                    if let Some(mb) = self.bot_entity_by_name(&m.name) {
                        self.bot_remove_from_raid(mb).await;
                    }
                }
            } else {
                self.bot_remove_from_raid(b).await;
            }
        }
    }

    /// `Raid::HandleOfflineBots(owner)`: the bots of the owner that are members of the raid (camped or not
    /// here) are removed.
    pub(crate) async fn raid_handle_offline_bots(&mut self, rid: u32, owner: u32) {
        let Some(list) = bdb::load_bots_list(&self.db, owner, "", false).await else {
            return;
        };
        for b in list {
            let Some(r) = self.raids.raids.get(&rid) else {
                return;
            };
            if r.member(&b.name).is_none() {
                continue;
            }
            let names: Vec<String> = r
                .members
                .iter()
                .filter(|m| m.bot_id != 0 && m.name == b.name)
                .map(|m| m.name.clone())
                .collect();
            for name in names {
                // RemoveMember, GroupUpdate and DisbandRaid of an empty raid
                Box::pin(self.raid_remove_member(rid, &name)).await;
            }
        }
    }

    /// `Bot::ProcessRaidInvite(invitee, invitor, group_invite)`: `invitee` is a bot or a client.
    pub(crate) async fn bot_process_raid_invite(
        &mut self,
        invitee: u16,
        invitor: u16,
        group_invite: bool,
    ) {
        if !self.entity.clients.contains_key(&invitor) || self.entity.mob_ref(invitee).is_none() {
            return;
        }
        let inv_name = self.name_of(invitor);
        let bot_owner = self
            .entity
            .npcs
            .get(&invitee)
            .and_then(|n| n.bot.as_deref())
            .map(|b| (b.owner, b.owner_character_id));
        if let Some((owner, owner_cid)) = bot_owner {
            let invitor_raid = self.raid_id_of(&inv_name);
            let owner_name = owner.map(|o| self.name_of(o));
            let owner_in_invitor_raid = invitor_raid.is_some_and(|rid| {
                owner_name.as_ref().is_some_and(|n| {
                    self.raid_id_of(n).is_some()
                        && self
                            .raids
                            .raids
                            .get(&rid)
                            .is_some_and(|r| r.member(n).is_some())
                })
            });
            if !owner_in_invitor_raid {
                let invitor_cid = self
                    .entity
                    .clients
                    .get(&invitor)
                    .map_or(0, |c| c.character_id);
                if owner_cid != invitor_cid {
                    let who = self.bot_name(invitee);
                    if let Some(c) = self.entity.clients.get_mut(&invitor) {
                        c.message(
                            RED,
                            &format!(
                                "{who}'s owner needs to be in your raid to be able to invite them."
                            ),
                        );
                    }
                    return;
                }
            }
        }
        let raid = self.raid_id_of(&inv_name);
        if raid.is_some_and(|rid| {
            self.raids
                .raids
                .get(&rid)
                .is_some_and(|r| r.count() >= MAX_RAID_MEMBERS)
        }) {
            if let Some(c) = self.entity.clients.get_mut(&invitor) {
                c.message_string(RED, RAID_IS_FULL);
            }
            return;
        }
        self.bot_create_raid(invitee, invitor, group_invite, raid)
            .await;
    }

    /// `Bot::CreateBotRaid(invitee, invitor, group_invite, raid)`
    async fn bot_create_raid(
        &mut self,
        invitee: u16,
        invitor: u16,
        group_invite: bool,
        raid: Option<u32>,
    ) {
        let invitee_name = self.mob_latin1_name(invitee).unwrap_or_default();
        let inv_name = self.name_of(invitor);
        let g_invitee = self.groups.get_group_by_client_name(&invitee_name).cloned();
        let g_invitor = self.groups.get_group_by_client_name(&inv_name).cloned();
        if let Some(g) = &g_invitee
            && !g.is_leader(&invitee_name)
        {
            let text = if g.leader_name.is_empty() {
                "You can only invite group leaders or ungrouped bots.".to_string()
            } else {
                format!(
                    "You can only invite group leaders or ungrouped bots. Try {} instead.",
                    String::from_utf8_lossy(&crate::chat::clean_mob_name(g.leader_name.as_bytes()))
                )
            };
            if let Some(c) = self.entity.clients.get_mut(&invitor) {
                c.message(RED, &text);
            }
            return;
        }
        let (rid, new_raid) = match raid {
            Some(r) => (r, false),
            None => {
                // new Raid(invitor), AddRaid, SetRaidDetails
                let rid = self.raids.next_id().max(self.raid_db_next_id().await);
                let r = Raid::new(rid, &inv_name);
                self.raids.raids.insert(rid, r.clone());
                self.raid_db_save_details(&r).await;
                (rid, true)
            }
        };
        if new_raid {
            if let Some(g) = &g_invitor {
                self.bot_process_group_add(Some(g), rid, None, true).await;
            } else {
                // SendRaidCreate, AddMember(invitor, 0xFFFFFFFF, true, false, true) (which sends the leader and lock)
                self.raid_add_member_and_window(rid, invitor, RAID_GROUPLESS, true, false, true)
                    .await;
            }
        }
        if let Some(g) = &g_invitee {
            self.bot_process_group_add(Some(g), rid, None, false).await;
        } else if self.entity.clients.contains_key(&invitee) {
            self.bot_process_group_add(None, rid, Some(invitee), false)
                .await;
        } else {
            let gid = self
                .raids
                .raids
                .get(&rid)
                .map_or(RAID_GROUPLESS, |r| r.group_of(&inv_name));
            let into_group = group_invite
                && self
                    .raids
                    .raids
                    .get(&rid)
                    .is_some_and(|r| r.group_count(gid) < MAX_GROUP_MEMBERS);
            if into_group {
                self.raid_add_bot(rid, invitee, gid, false, false, false)
                    .await;
            } else {
                self.raid_add_bot(rid, invitee, RAID_GROUPLESS, false, false, false)
                    .await;
            }
        }
    }

    /// `Bot::ProcessBotGroupAdd(group, raid, client, new_raid, initial)`: a group (bots and clients) moves into a
    /// free raid group and is disbanded, or one client joins the raid ungrouped.
    async fn bot_process_group_add(
        &mut self,
        group: Option<&crate::groups::Group>,
        rid: u32,
        client: Option<u16>,
        new_raid: bool,
    ) {
        let free = self
            .raids
            .raids
            .get(&rid)
            .map_or(RAID_GROUPLESS, Raid::free_group);
        if let Some(g) = group {
            for m in &g.members {
                let first = self
                    .raids
                    .raids
                    .get(&rid)
                    .is_some_and(|r| r.group_count(free) == 0);
                if let Some(b) = self.bot_entity_by_name(&m.name) {
                    self.raid_add_bot(rid, b, free, false, first, false).await;
                } else if let Some(c) = self.entity.by_name(m.name.as_bytes()) {
                    // upstream passes `new_raid` as the raid leader flag
                    self.raid_add_member_and_window(rid, c, free, new_raid, first, false)
                        .await;
                    self.send_bulk_raid(rid, c);
                }
            }
            self.disband_group(g.id, true).await;
        } else if let Some(c) = client {
            self.raid_add_member_and_window(rid, c, RAID_GROUPLESS, false, false, true)
                .await;
            self.send_bulk_raid(rid, c);
        }
        if free < MAX_RAID_GROUPS {
            self.raid_group_update(rid, free, false);
        }
    }

    /// `Handle_OP_RaidCommand` raidDisband of a bot (`b_to_disband`): a bot that leads its group (or is alone in it)
    /// takes its bot group out; a bot of the raid leaves; a member of a bot-led group is told to disband the leader.
    pub(crate) async fn raid_disband_bot(&mut self, rid: u32, from: u16, bot: u16) {
        let name = self.bot_name(bot);
        let (gid, leads, count, group_leader_is_bot) = {
            let Some(r) = self.raids.raids.get(&rid) else {
                return;
            };
            let gid = r.group_of(&name);
            (
                gid,
                r.member(&name).is_some_and(|m| m.is_group_leader),
                r.group_count(gid),
                r.group_leader(gid).map(|m| m.bot_id != 0),
            )
        };
        if gid < MAX_RAID_GROUPS && (leads || count < 2) {
            let owner = self.bot_owner_cid(bot);
            self.raid_remove_delegates(rid, &name).await;
            self.update_raid_xtargets(rid);
            self.raid_handle_bot_group_disband(rid, owner, gid).await;
        } else if self
            .raids
            .raids
            .get(&rid)
            .is_some_and(|r| r.member(&name).is_some())
        {
            self.raid_remove_delegates(rid, &name).await;
            self.update_raid_xtargets(rid);
            self.bot_remove_from_raid(bot).await;
        } else if gid < MAX_RAID_GROUPS && group_leader_is_bot == Some(true) {
            let leader = self
                .raids
                .raids
                .get(&rid)
                .and_then(|r| r.group_leader(gid).map(|m| m.name.clone()))
                .unwrap_or_default();
            if let Some(c) = self.entity.clients.get_mut(&from) {
                c.message(
                    14,
                    &format!(
                        "{name} is in a Bot Group.  Please disband {leader} instead to remove the entire Bot group."
                    ),
                );
            }
        }
    }

    /// `Client::SpawnRaidBotsOnConnect(raid)`: the bots of the client that are members of the raid are spawned
    /// (`^spawn <name> silent`) and linked to it.
    pub(crate) async fn bot_spawn_raid_bots_on_connect(&mut self, id: u16, rid: u32) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let Some(list) = bdb::load_bots_list(&self.db, cid, "", false).await else {
            return;
        };
        if list.is_empty() {
            return;
        }
        let members: Vec<String> = self
            .raids
            .raids
            .get(&rid)
            .map(|r| r.members.iter().map(|m| m.name.clone()).collect())
            .unwrap_or_default();
        for m in members.iter().filter(|m| !m.is_empty()) {
            for b in list.iter().filter(|b| b.name == *m) {
                let cmd = format!("^spawn {m} silent");
                Box::pin(self.bot_command_dispatch(id, cmd.as_bytes())).await;
                if let Some(bot) = self.bot_entity_by_name(m)
                    && let Some(s) = self
                        .entity
                        .npcs
                        .get_mut(&bot)
                        .and_then(|n| n.bot.as_deref_mut())
                {
                    s.raid.grouped = true;
                    s.raid.stored_raid = Some(rid);
                    s.raid.verified = false;
                }
                let _ = b;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;

    /// bot_raid.cpp: inviting a bot of your own makes the raid (the owner leads it, the bot is a member with its
    /// `bot_id`, grouped); a bot of another owner is refused; the bots of an owner and of a group are listed (the
    /// group's twice); a removed bot follows its owner again and forgets the raid; the owner's other bots go with
    /// `HandleBotGroupDisband`.
    #[tokio::test]
    async fn a_bot_is_invited_into_a_raid_and_removed() {
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        // somebody else's bot is refused
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner_character_id = 99;
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.bot_process_raid_invite(bot, owner, false).await;
        assert!(s.raid_id_of("Owner").is_none());
        let said = s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(10).any(|w| w == b"s owner ne"));
        assert!(said);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner_character_id = 42;

        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.bot_process_raid_invite(bot, owner, false).await;
        // the groupless bot sent its owner the leadership AAs (raidSetLeaderAbilities)
        assert!(
            s.entity.clients[&owner]
                .outbox
                .iter()
                .any(|(_, b)| b.len() == 388 && b[..4] == 14u32.to_le_bytes())
        );
        let rid = s.raid_id_of("Owner").expect("the invitor has a raid");
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let r = &s.raids.raids[&rid];
        assert_eq!(r.leader, "Owner");
        let m = r.member(&name).expect("the bot is a member");
        assert_eq!((m.bot_id, m.character_id, m.group), (7, 0, RAID_GROUPLESS));
        assert!(s.entity.npcs[&bot].bot.as_deref().unwrap().raid.grouped);
        assert_eq!(s.raid_bot_members(rid, 0), vec![bot]);
        assert_eq!(s.raid_bot_members(rid, 42), vec![bot]);
        assert!(s.raid_bot_members(rid, 43).is_empty());
        s.raids
            .raids
            .get_mut(&rid)
            .unwrap()
            .member_mut(&name)
            .unwrap()
            .group = 0;
        assert_eq!(s.raid_group_bot_members(rid, 0), vec![bot, bot]);
        assert_eq!(s.raid_group_members(rid, 0).len(), 1);

        // the owner's bots leave with HandleBotGroupDisband(owner)
        s.raids
            .raids
            .get_mut(&rid)
            .unwrap()
            .member_mut(&name)
            .unwrap()
            .group = RAID_GROUPLESS;
        s.raid_handle_bot_group_disband(rid, 42, RAID_GROUPLESS)
            .await;
        assert!(s.raids.raids[&rid].member(&name).is_none());
        let b = s.entity.npcs[&bot].bot.as_deref().unwrap();
        assert!(!b.raid.grouped && b.raid.stored_raid.is_none());
        assert_eq!(s.entity.npcs[&bot].follow_id, owner);

        // a second invite after the removal works again, and a raid of 72 refuses another member
        s.bot_process_raid_invite(bot, owner, false).await;
        assert!(s.raids.raids[&rid].member(&name).is_some());
        for i in 0..MAX_RAID_MEMBERS {
            s.raids
                .raids
                .get_mut(&rid)
                .unwrap()
                .members
                .push(RaidMember {
                    name: format!("Filler{i}"),
                    ..Default::default()
                });
        }
        s.bot_remove_from_raid(bot).await;
        s.raids
            .raids
            .get_mut(&rid)
            .unwrap()
            .members
            .truncate(MAX_RAID_MEMBERS);
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.bot_process_raid_invite(bot, owner, false).await;
        assert!(
            s.raids.raids[&rid].member(&name).is_none(),
            "the raid is full"
        );
    }
    /// bot_raid.cpp `HandleOfflineBots`: a bot of the owner that is in the raid but not in the zone (camped) is
    /// taken out of it; another owner's bot and a client stay.
    #[tokio::test]
    async fn the_offline_bots_of_an_owner_leave_the_raid() {
        let tables: &[(&str, &str)] = &[
            ("raid_members", ""),
            ("raid_details", ""),
            ("raid_leaders", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let mut c = db.conn().await.unwrap();
            for (id, owner, name) in [(8u32, 42u32, "Camped"), (9, 43, "Other")] {
                db.repo::<eq_db_repos::tables::bot_data::BotData>()
                    .insert_one(
                        &mut c,
                        eq_db_repos::tables::bot_data::BotData {
                            bot_id: id,
                            owner_id: owner,
                            name: name.into(),
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap();
            }
            drop(c);
            let (mut s, _bot, _npc, _owner) = world().await;
            s.db = db.clone();
            let mut r = Raid::new(1, "Owner");
            for (name, bot_id) in [("Owner", 0), ("Camped", 8), ("Other", 9)] {
                r.members.push(RaidMember {
                    name: name.into(),
                    bot_id,
                    group: RAID_GROUPLESS,
                    ..Default::default()
                });
            }
            s.raids.raids.insert(1, r);
            s.raid_handle_offline_bots(1, 42).await;
            let r = &s.raids.raids[&1];
            assert!(r.member("Camped").is_none());
            assert!(r.member("Other").is_some() && r.member("Owner").is_some());
        })
        .await;
    }
    /// client_packet.cpp:7495: a raid-grouped client that invites a bot (OP_GroupInvite) takes it into its raid
    /// group; a bot that is in a raid already is refused (ALREADY_IN_RAID).
    #[tokio::test]
    async fn a_raid_grouped_client_group_invites_a_bot_into_its_raid_group() {
        use eq_rof2::structs::emu::GroupGeneric_Struct;
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let mut r = Raid::new(1, "Owner");
        r.members.push(RaidMember {
            name: "Owner".into(),
            group: 0,
            is_group_leader: true,
            is_raid_leader: true,
            ..Default::default()
        });
        s.raids.raids.insert(1, r);
        let mut gg: GroupGeneric_Struct = crate::pod::zeroed();
        crate::pod::strcpy(&mut gg.name1, name.as_bytes());
        crate::pod::strcpy(&mut gg.name2, b"Owner");
        let d = crate::pod::bytes(&gg).to_vec();
        s.handle_group_invite(owner, eq_rof2::ops::OP_GroupInvite, &d)
            .await;
        let m = s.raids.raids[&1]
            .member(&name)
            .expect("the bot joined the raid")
            .clone();
        // group_invite: into the inviter's raid group
        assert_eq!((m.bot_id, m.group), (7, 0));
        // GatherSpellTargets (bot.cpp:12824): the raid group's members here
        let mut t = s.bot_gather_spell_targets(bot, false, None, false, false);
        t.sort_unstable();
        let mut want = vec![bot, owner];
        want.sort_unstable();
        assert_eq!(t, want);
        // a bot in a raid is refused
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.handle_group_invite(owner, eq_rof2::ops::OP_GroupInvite, &d)
            .await;
        assert_eq!(s.raids.raids[&1].count(), 2);
        assert!(!s.entity.clients[&owner].outbox.is_empty());
    }
    /// bot.cpp CreateBotRaid: a bot that is in a group and does not lead it cannot be invited alone.
    #[tokio::test]
    async fn a_grouped_bot_that_does_not_lead_is_not_invited_alone() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let mut g = crate::groups::Group::new(3, "Owner".into());
        g.add_member("Owner".into(), 42, false);
        g.add_member(name.clone(), 0, false);
        s.groups.groups.insert(3, g);
        s.bot_process_raid_invite(bot, owner, false).await;
        assert!(s.raid_id_of("Owner").is_none());
        assert!(s.raid_id_of(&name).is_none());
    }
    /// Raid::SetNewRaidLeader: a bot never becomes the raid leader when the leader leaves.
    #[tokio::test]
    async fn a_bot_never_inherits_the_raid() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        // Pal is a client of this zone (`SetNewRaidLeader` picks members of the zone only)
        let mut pal = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        pal.name = b"Pal".to_vec();
        s.entity.add_client(pal);
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let mut r = Raid::new(1, "Owner");
        for (n, bot_id, gl, rl) in [
            ("Owner", 0, false, true),
            (name.as_str(), 7, true, false),
            ("Pal", 0, false, false),
        ] {
            r.members.push(RaidMember {
                name: n.into(),
                bot_id,
                group: 0,
                is_group_leader: gl,
                is_raid_leader: rl,
                ..Default::default()
            });
        }
        s.raids.raids.insert(1, r);
        s.raid_remove_member(1, "Owner").await;
        assert_eq!(s.raids.raids[&1].leader, "Pal");
    }

    /// A client of this zone that leaves the raid with bots enabled takes its bots along, after the new raid leader is
    /// picked and before its own row goes (client_packet.cpp:12818-12832): the whole of it is in `raid_remove_member`, not in
    /// the command that calls it.
    #[tokio::test]
    async fn a_leaving_owner_takes_its_bots_out_of_the_raid() {
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let mut pal = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        pal.name = b"Pal".to_vec();
        s.entity.add_client(pal);
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let mut r = Raid::new(1, "Owner");
        for (n, bot_id, rl) in [
            ("Owner", 0, true),
            (name.as_str(), 7, false),
            ("Pal", 0, false),
        ] {
            r.members.push(RaidMember {
                name: n.into(),
                bot_id,
                group: RAID_GROUPLESS,
                is_raid_leader: rl,
                ..Default::default()
            });
        }
        s.raids.raids.insert(1, r);
        s.raid_remove_member(1, "Owner").await;
        let r = &s.raids.raids[&1];
        assert_eq!(r.leader, "Pal");
        assert!(r.member(&name).is_none(), "its bot left with it");
        assert!(r.member("Owner").is_none());
    }

    /// `Raid::AddBot` / `RaidMembers` row of a bot: the raid member row has the bot id and no character, and the bot
    /// leaving takes it away. Real database (skips without `EQEMU_SERVER_DIR`).
    #[tokio::test]
    async fn the_raid_row_of_a_bot_has_its_bot_id() {
        let tables: &[(&str, &str)] = &[
            ("raid_members", ""),
            ("raid_details", ""),
            ("raid_leaders", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let (mut s, bot, _npc, owner) = world().await;
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.writer.set_sync(true);
            s.rules.set("Bots:Enabled", "true");
            s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
            let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
            let mut r = Raid::new(1, "Owner");
            r.members.push(RaidMember {
                name: "Owner".into(),
                group: RAID_GROUPLESS,
                is_raid_leader: true,
                ..Default::default()
            });
            s.raids.raids.insert(1, r);
            s.bot_process_raid_invite(bot, owner, false).await;
            let m = s.raids.raids[&1]
                .member(&name)
                .expect("the bot is in the raid")
                .clone();
            assert_eq!(m.bot_id, 7);
            use mysql_async::prelude::Queryable;
            let mut c = db.conn().await.unwrap();
            let rows: Vec<(String, i32, i32)> = c
                .query(format!(
                    "SELECT name, charid, bot_id FROM {} WHERE raidid = 1",
                    db.t("raid_members")
                ))
                .await
                .unwrap();
            assert!(
                rows.iter().any(|r| r.0 == name && r.1 == 0 && r.2 == 7),
                "{rows:?}"
            );
        })
        .await;
    }

    /// A bot leaves a raid at its owner's word, not at that of another plain member.
    #[tokio::test]
    async fn a_bot_is_not_disbanded_by_a_member_who_does_not_own_it() {
        use eq_rof2::structs::emu::RaidGeneral_Struct;
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let mut other = crate::client::Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
        (other.character_id, other.name) = (43, b"Stranger".to_vec());
        let other = s.entity.add_client(other);
        s.bot_process_raid_invite(bot, owner, false).await;
        let rid = s.raid_id_of("Owner").expect("a raid");
        // somebody who is not here leads it: the owner is a plain member of it, as the stranger is
        let r = s.raids.raids.get_mut(&rid).unwrap();
        for name in ["Stranger", "Chief"] {
            r.members.push(RaidMember {
                name: name.into(),
                group: RAID_GROUPLESS,
                ..Default::default()
            });
        }
        r.leader = "Chief".into();
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let mut g: RaidGeneral_Struct = crate::pod::zeroed();
        g.action = crate::raids::CMD_DISBAND;
        crate::pod::strcpy(&mut g.leader_name, name.as_bytes());
        let d = crate::pod::to_vec(&g);
        s.handle_raid_command(other, &d).await;
        assert!(s.raids.raids[&rid].member(&name).is_some(), "not its owner");
        s.handle_raid_command(owner, &d).await;
        assert!(s.raids.raids[&rid].member(&name).is_none());
    }
}
