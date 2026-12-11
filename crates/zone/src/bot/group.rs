//! A bot in a client's group: `Bot::AddBotToGroup`, `Bot::ProcessBotGroupInvite`, `Bot::RemoveBotFromGroup`,
//! `Bot::ProcessBotGroupDisband`, `Bot::GroupHasBot` and `Bot::GetFirstBotInGroup` (zone/bot.cpp:3975, 4215, 4243,
//! 7183, 7228, 7297), on the name-based group of groups.rs and `group_add_npc_member` (group_npc.rs).

use crate::Server;
use crate::group_npc::GroupNpcKind;
use crate::groups::{Group, MAX_GROUP_MEMBERS};

/// `Chat::Red`, `Chat::LightGray`
const RED: u32 = 13;
const LIGHT_GRAY: u32 = 7;
/// `TARGET_ALREADY_IN_GROUP`
const TARGET_ALREADY_IN_GROUP: u32 = 12265;

impl Server {
    fn bot_group_id(&self, bot: u16) -> Option<u32> {
        let name = self.mob_latin1_name(bot).unwrap_or_default();
        self.groups.get_group_by_client_name(&name).map(|g| g.id)
    }

    /// `Bot::GetFirstBotInGroup(group)`: the first member of the group that is a bot in this zone.
    pub(crate) fn bot_first_in_group(&self, gid: u32) -> Option<u16> {
        self.groups
            .get_group(gid)?
            .members
            .iter()
            .find_map(|m| self.bot_entity_by_name(&m.name))
    }

    /// `Bot::GroupHasBot(group)`
    pub(crate) fn bot_group_has_bot(&self, gid: u32) -> bool {
        self.bot_first_in_group(gid).is_some()
    }

    /// `Bot::AddBotToGroup(bot, group)`: false for a full group or a member the group refuses.
    pub(crate) async fn bot_add_to_group(&mut self, bot: u16, gid: u32) -> bool {
        let Some(bot_id) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.bot_id)
        else {
            return false;
        };
        if self
            .groups
            .get_group(gid)
            .is_none_or(|g| g.count() >= MAX_GROUP_MEMBERS)
        {
            return false;
        }
        if !self
            .group_add_npc_member(gid, bot, GroupNpcKind::Bot { bot_id })
            .await
        {
            return false;
        }
        let Some(g) = self.groups.get_group(gid).cloned() else {
            return true;
        };
        // sent once, when a group with a bot is formed, so that the client knows it leads
        if g.count() == 2
            && let Some(leader) = self.entity.by_name(g.leader_name.as_bytes())
        {
            self.group_aas_changed(gid).await;
            if let Some(c) = self.cl(leader) {
                crate::groups::send_group_update_packet(c, &g);
            }
        }
        self.group_send_join_ooz(
            gid,
            &crate::chat::clean_mob_name(&self.entity.npcs[&bot].name),
        );
        true
    }

    /// `Bot::ProcessBotGroupInvite(c, botName)`: a client without a raid invites a bot into its group (a new group
    /// when it has none). The bot's owner has to be the client, or in the client's group with the bot ungrouped.
    pub(crate) async fn bot_process_group_invite(&mut self, id: u16, bot_name: &str) {
        let c_name = self.name_of(id);
        if self.raid_id_of(&c_name).is_some() {
            return;
        }
        let Some(bot) = self.bot_entity_by_name(bot_name) else {
            return;
        };
        let (owner_cid, owner, bot_id) = {
            let Some(b) = self.entity.npcs.get(&bot).and_then(|n| n.bot.as_deref()) else {
                return;
            };
            (b.owner_character_id, b.owner, b.bot_id)
        };
        let Some(c_cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let bot_clean = self.mob_latin1_name(bot).unwrap_or_default();
        let c_group = self.groups.get_group_by_client_name(&c_name).map(|g| g.id);
        let bot_group = self.bot_group_id(bot);
        if owner_cid != c_cid {
            let owner_group = owner
                .map(|o| self.name_of(o))
                .and_then(|n| self.groups.get_group_by_client_name(&n).map(|g| g.id));
            let same_group = c_group.is_some()
                && bot_group.is_none()
                && owner_group.is_some()
                && c_group == owner_group;
            if !same_group {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(
                        RED,
                        &format!("{bot_clean}'s owner needs to be in your group to be able to invite them."),
                    );
                }
                return;
            }
        }
        // !HasRaid() was checked for the client; the bot's own raid
        if bot_group.is_none() && self.raid_id_of(&bot_clean).is_none() {
            match c_group {
                None => {
                    // new Group(c): the client leads, AddBotToGroup, then AddGroup and the rows
                    let gid = self.groups.next_group_id(&mut self.world);
                    if gid == 0 {
                        return;
                    }
                    let mut g = Group::new(gid, c_name.clone());
                    g.add_member(c_name.clone(), c_cid, false);
                    self.groups.groups.insert(gid, g);
                    if self.bot_add_to_group(bot, gid).await {
                        self.group_set_leader_row(gid, &c_name).await;
                        self.group_aas_changed(gid).await;
                        self.group_add_to_group_row(gid, &c_name, c_cid, 0, 0).await;
                        self.group_add_to_group_row(gid, &bot_clean, 0, bot_id, 0)
                            .await;
                    } else {
                        // delete g
                        self.groups.remove_group(gid);
                    }
                }
                Some(gid) => {
                    if self.bot_add_to_group(bot, gid).await {
                        self.group_add_to_group_row(gid, &bot_clean, 0, bot_id, 0)
                            .await;
                    }
                }
            }
        } else if bot_group.is_some()
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.message_string_args(LIGHT_GRAY, TARGET_ALREADY_IN_GROUP, &[bot_clean.as_bytes()]);
        }
    }

    /// `Bot::RemoveBotFromGroup(bot, group)`: a bot that is not the leader leaves (and a group of two or fewer is
    /// disbanded); the leader takes the whole group with it. False for a bot with no group.
    pub(crate) async fn bot_remove_from_group(&mut self, bot: u16, gid: u32) -> bool {
        let name = self.mob_latin1_name(bot).unwrap_or_default();
        let Some(bot_id) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.bot_id)
        else {
            return false;
        };
        let Some(g) = self.groups.get_group(gid).cloned() else {
            return false;
        };
        if !g.has_member(&name) {
            return false;
        }
        if !g.is_leader(&name) {
            if let Some(n) = self.entity.npcs.get_mut(&bot) {
                n.follow_id = 0;
            }
            // DelMember, DelMemberOOZ, RemoveFromGroup, and the disband of a group under two
            self.remove_group_npc_member(gid, &name, bot_id, 0).await;
        } else {
            for m in &g.members {
                if let Some(n) = self
                    .bot_entity_by_name(&m.name)
                    .and_then(|i| self.entity.npcs.get_mut(&i))
                {
                    n.follow_id = 0;
                }
            }
            self.disband_group(gid, true).await;
        }
        true
    }

    /// `Bot::ProcessBotGroupDisband(c, botName)`: the named bot of the client (the first bot of its group for no
    /// name) leaves the client's group.
    pub(crate) async fn bot_process_group_disband(&mut self, id: u16, bot_name: &str) {
        let c_name = self.name_of(id);
        let c_cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        let gid = self.groups.get_group_by_client_name(&c_name).map(|g| g.id);
        let bot = if bot_name.is_empty() {
            gid.and_then(|g| self.bot_first_in_group(g))
        } else {
            // GetBotByBotClientOwnerAndBotName
            self.bot_entity_by_name(bot_name)
                .filter(|&b| self.bot_owner_character_id(b) == c_cid)
        };
        if let (Some(bot), Some(gid)) = (bot, gid) {
            self.bot_remove_from_group(bot, gid).await;
        }
    }

    pub(crate) fn bot_owner_character_id(&self, bot: u16) -> u32 {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.owner_character_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;

    /// bot.cpp:7183-7226, 4215-4263: a client invites its own bot (a new group led by the client), another owner's
    /// bot is refused, a grouped bot is refused with TARGET_ALREADY_IN_GROUP, a client that is in a raid does
    /// nothing; the bot leaves again with the group (two members) disbanded.
    #[tokio::test]
    async fn a_client_invites_its_bot_into_a_group_and_the_bot_leaves() {
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let set_owner = |s: &mut Server, cid: u32| {
            s.entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .owner_character_id = cid;
        };
        // another owner's bot, the client alone in no group
        set_owner(&mut s, 99);
        s.bot_process_group_invite(owner, &name).await;
        assert!(s.groups.get_group_by_client_name("Owner").is_none());
        set_owner(&mut s, 42);
        // a client in a raid does not invite
        s.raids.raids.insert(1, {
            let mut r = crate::raids::Raid::new(1, "Owner");
            r.members.push(crate::raids::RaidMember {
                name: "Owner".into(),
                ..Default::default()
            });
            r
        });
        s.bot_process_group_invite(owner, &name).await;
        assert!(s.groups.get_group_by_client_name("Owner").is_none());
        s.raids.raids.clear();

        s.bot_process_group_invite(owner, &name).await;
        let g = s
            .groups
            .get_group_by_client_name("Owner")
            .expect("a group")
            .clone();
        assert_eq!(g.leader_name, "Owner");
        assert_eq!(g.count(), 2);
        assert!(g.has_member(&name));
        assert_eq!(s.bot_first_in_group(g.id), Some(bot));
        assert!(s.bot_group_has_bot(g.id));
        // a grouped bot: told so (LightGray; not added again)
        s.bot_process_group_invite(owner, &name).await;
        assert_eq!(s.groups.get_group(g.id).unwrap().count(), 2);

        // the bot leaves: a group of one is disbanded
        assert!(s.bot_remove_from_group(bot, g.id).await);
        assert!(s.groups.get_group(g.id).is_none());
        assert!(!s.bot_remove_from_group(bot, g.id).await);
    }

    /// bot.cpp:4243: a full group takes no bot.
    #[tokio::test]
    async fn a_full_group_takes_no_bot() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let mut g = Group::new(5, "Owner".into());
        for i in 0..MAX_GROUP_MEMBERS {
            g.add_member(
                if i == 0 {
                    "Owner".into()
                } else {
                    format!("M{i}")
                },
                0,
                false,
            );
        }
        s.groups.groups.insert(5, g);
        assert!(!s.bot_add_to_group(bot, 5).await);
        assert!(!s.bot_add_to_group(bot, 6).await);
    }

    /// bot_command.h:114-330: `ownergroup`, `ownerraid`, `targetgroup` and `namesgroup` pick the owner's bots of its
    /// group (or raid group), its raid, the target's group and the named bot's group.
    #[tokio::test]
    async fn the_group_and_raid_actionables_pick_the_owners_bots() {
        use crate::raids::{RAID_GROUPLESS, Raid, RaidMember};
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let pick =
            |s: &mut Server, arg: &str| s.bot_populate_sbl(owner, arg, u32::MAX, Some(&name), 0).1;
        // no group, no raid: none
        for arg in ["ownergroup", "ownerraid", "namesgroup"] {
            assert!(pick(&mut s, arg).is_empty(), "{arg}");
        }
        s.bot_process_group_invite(owner, &name).await;
        s.entity.clients.get_mut(&owner).unwrap().combat.target = Some(bot);
        for arg in ["ownergroup", "targetgroup", "namesgroup"] {
            assert_eq!(pick(&mut s, arg), vec![bot], "{arg}");
        }
        assert!(pick(&mut s, "ownerraid").is_empty());
        // no target: none for `targetgroup`
        s.entity.clients.get_mut(&owner).unwrap().combat.target = None;
        assert!(pick(&mut s, "targetgroup").is_empty());

        // in a raid: the raid group of the owner (or target, or named bot), the whole raid for `ownerraid`
        let mut r = Raid::new(1, "Owner");
        for (n, bot_id, group) in [("Owner", 0, 3), (name.as_str(), 7, 3)] {
            r.members.push(RaidMember {
                name: n.into(),
                bot_id,
                group,
                ..Default::default()
            });
        }
        s.raids.raids.insert(1, r);
        for arg in ["ownergroup", "ownerraid", "namesgroup"] {
            assert_eq!(pick(&mut s, arg), vec![bot], "{arg}");
        }
        s.entity.clients.get_mut(&owner).unwrap().combat.target = Some(bot);
        assert_eq!(pick(&mut s, "targetgroup"), vec![bot]);
        // the owner in no raid group selects none for `ownergroup`, the raid still has the bot
        s.raids
            .raids
            .get_mut(&1)
            .unwrap()
            .member_mut("Owner")
            .unwrap()
            .group = RAID_GROUPLESS;
        assert!(pick(&mut s, "ownergroup").is_empty());
        assert_eq!(pick(&mut s, "ownerraid"), vec![bot]);
    }

    /// bot.cpp:7943 `RaidGroupSay`: the clients of the bot's raid (stored raid first) or group hear it, else the owner.
    #[tokio::test]
    async fn a_bot_says_it_to_its_raid_or_group() {
        use crate::raids::{Raid, RaidMember};
        let (mut s, bot, _npc, owner) = world().await;
        s.rules.set("Bots:Enabled", "true");
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
        let heard = |s: &mut Server| {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            let n = c.outbox.len();
            c.outbox.clear();
            n
        };
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        // no group: the owner
        s.bot_raid_group_say(bot, "hello");
        assert_eq!(heard(&mut s), 1);
        // a group with the owner in it
        s.bot_process_group_invite(owner, &name).await;
        heard(&mut s);
        s.bot_raid_group_say(bot, "hello");
        assert_eq!(heard(&mut s), 1);
        // raid grouped: the clients of the stored raid; one of other names only is not heard here
        let mut r = Raid::new(1, "Elsewhere");
        r.members.push(RaidMember {
            name: "Elsewhere".into(),
            ..Default::default()
        });
        s.raids.raids.insert(1, r);
        {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.raid.grouped = true;
            b.raid.stored_raid = Some(1);
        }
        s.bot_raid_group_say(bot, "hello");
        assert_eq!(heard(&mut s), 0);
        s.raids.raids.get_mut(&1).unwrap().members.push(RaidMember {
            name: "Owner".into(),
            ..Default::default()
        });
        s.bot_raid_group_say(bot, "hello");
        assert_eq!(heard(&mut s), 1);
    }

    /// `Group::AddMember` / `DelMember` / `DisbandGroup` for a bot: the `group_id` row of a bot has its `bot_id` and
    /// no character, the leader has a `group_leaders` row; the bot leaving a group of two takes both away. Real database
    /// (skips without `EQEMU_SERVER_DIR`).
    #[tokio::test]
    async fn the_group_rows_of_a_bot_follow_the_invite_and_the_disband() {
        let tables: &[(&str, &str)] = &[("group_id", ""), ("group_leaders", "")];
        crate::itest::with_scratch(tables, |db| async move {
            let (mut s, bot, _npc, owner) = world().await;
            s.db = db.clone();
            // the rows go through the write-behind queue: its jobs run inline here
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.writer.set_sync(true);
            s.rules.set("Bots:Enabled", "true");
            s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
            let name = String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned();
            s.bot_process_group_invite(owner, &name).await;
            let gid = s
                .groups
                .get_group_by_client_name("Owner")
                .expect("the group")
                .id;
            let mut c = db.conn().await.unwrap();
            use mysql_async::prelude::Queryable;
            let rows: Vec<(String, u32, u32)> = c
                .query(format!(
                    "SELECT name, character_id, bot_id FROM {} WHERE group_id = {gid} ORDER BY name",
                    db.t("group_id")
                ))
                .await
                .unwrap();
            assert_eq!(rows.len(), 2, "{rows:?}");
            assert!(
                rows.iter().any(|r| r.0 == name && r.1 == 0 && r.2 == 7),
                "the bot has its bot id and no character: {rows:?}"
            );
            assert!(rows.iter().any(|r| r.0 == "Owner" && r.2 == 0), "{rows:?}");
            let leader: Option<String> = c
                .query_first(format!(
                    "SELECT leadername FROM {} WHERE gid = {gid}",
                    db.t("group_leaders")
                ))
                .await
                .unwrap();
            assert_eq!(leader.as_deref(), Some("Owner"));
            drop(c);
            s.bot_process_group_disband(owner, &name).await;
            let mut c = db.conn().await.unwrap();
            let left: Vec<(String,)> = c
                .query(format!(
                    "SELECT name FROM {} WHERE group_id = {gid}",
                    db.t("group_id")
                ))
                .await
                .unwrap();
            assert!(left.is_empty(), "the group of two is gone: {left:?}");
            let leader: Option<String> = c
                .query_first(format!(
                    "SELECT leadername FROM {} WHERE gid = {gid}",
                    db.t("group_leaders")
                ))
                .await
                .unwrap();
            assert!(leader.is_none(), "the leader row went with the group");
        })
        .await;
    }
}
