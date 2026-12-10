//! `Group::AddMember(Mob*)` for a member that is an NPC of this zone: a `Merc` or a `Bot`
//! (zone/groups.cpp:223, `AddToGroup` 2631, `SendHPPacketsFrom` 428). The group keeps names (groups.rs),
//! so the member is a name in the list and the clients of the group are told about it.

use eq_rof2::ops::*;
use eq_rof2::structs::emu::GroupJoin_Struct;

use crate::Server;
use crate::groups::{GROUP_ACT_JOIN, MAX_GROUP_MEMBERS};
use crate::pod::{self, strcpy, to_vec};
use crate::servertalk::OP_GROUP_JOIN;

/// What `AddToGroup` writes to `group_id` besides the name: a merc's `mercs.MercID`, a bot's
/// `bot_data.bot_id`; a client's `character_id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupNpcKind {
    /// `merc_id` is `Merc::GetMercenaryID()` (the `mercs` row), `owner_character_id` the owner's
    /// character id (`GetMercenaryOwner()->CharacterID()`, 0 without an owner in the zone)
    Merc {
        merc_id: u32,
        owner_character_id: u32,
    },
    Bot {
        bot_id: u32,
    },
}

impl Server {
    /// `Group::AddMember(new_member)` for the NPC `npc` of this zone: false when the group is full, has
    /// the name already, or does not exist.
    ///
    /// A merc gets its `group_id` row (`AddToGroup`, upstream only for a merc with an owner in the zone and
    /// for a client); a bot's row is the bot code's own (`group_add_to_group_row`). Every client of the group
    /// is told (OP_GroupUpdate join) and gets the member's health, mana and endurance percent
    /// (`SendHPPacketsFrom`). Not done: `Bot::UpdateGroupCastingRoles` (bots).
    pub async fn group_add_npc_member(&mut self, gid: u32, npc: u16, kind: GroupNpcKind) -> bool {
        let Some(n) = self.entity.npcs.get(&npc) else {
            return false;
        };
        let name = String::from_utf8_lossy(&crate::chat::clean_mob_name(&n.name)).into_owned();
        let (character_id, is_merc) = match kind {
            GroupNpcKind::Merc {
                owner_character_id, ..
            } => (owner_character_id, true),
            GroupNpcKind::Bot { .. } => (0, false),
        };
        let Some(g) = self.groups.get_group_mut(gid) else {
            return false;
        };
        if g.count() >= MAX_GROUP_MEMBERS || !g.add_member(name.clone(), character_id, is_merc) {
            return false;
        }
        let (count, leader_aas) = (g.count(), g.leader_aas);
        let member_names: Vec<String> = g.members.iter().map(|m| m.name.clone()).collect();
        // the template join packet, once per client already in the group
        for m in member_names
            .iter()
            .filter(|m| !m.eq_ignore_ascii_case(&name))
        {
            let Some(cid) = self.entity.by_name(m.as_bytes()) else {
                continue;
            };
            let Some(c) = self.cl(cid) else { continue };
            let mut gj: GroupJoin_Struct = pod::zeroed();
            gj.action = GROUP_ACT_JOIN;
            strcpy(&mut gj.yourname, &c.name.clone());
            strcpy(&mut gj.membername, name.as_bytes());
            gj.leader_aas = eq_rof2::structs::emu::GroupLeadershipAA_Struct { ranks: leader_aas };
            c.queue(OP_GroupUpdate, to_vec(&gj));
            // put the new member into the client's list
            if let Some(slot) = c.pp.groupMembers.get_mut(count - 1) {
                *slot = [0; 64];
                strcpy(slot, name.as_bytes());
            }
        }
        if let GroupNpcKind::Merc { merc_id, .. } = kind
            && character_id != 0
        {
            // AddToGroup(Mob*) leaves character_id 0 for a merc
            self.group_add_to_group_row(gid, &name, 0, 0, merc_id).await;
        }
        self.group_send_npc_hp_packets_from(gid, npc);
        true
    }

    /// `database.SetGroupLeaderName(gid, name)`
    pub async fn group_set_leader_row(&mut self, gid: u32, leader: &str) {
        self.q_set_leader(gid, leader).await;
    }

    /// `Group::SendGroupJoinOOZ(member)` (zone/groups.cpp): world tells the zones of the other members.
    pub fn group_send_join_ooz(&mut self, gid: u32, member_name: &[u8]) {
        let (zid, inst) = self
            .zone
            .as_ref()
            .map_or((0, 0), |z| (z.zone_id, z.instance_id as u16));
        let mut sj: crate::groups::ServerGroupJoin_Struct = pod::zeroed();
        sj.zoneid = zid;
        sj.instance_id = inst;
        sj.gid = gid;
        strcpy(&mut sj.member_name, member_name);
        self.world.send(OP_GROUP_JOIN, pod::bytes(&sj));
    }

    /// `Group::AddToGroup(AddToGroupRequest)` (zone/groups.cpp:2631): the `group_id` row of a member.
    pub async fn group_add_to_group_row(
        &mut self,
        gid: u32,
        name: &str,
        character_id: u32,
        bot_id: u32,
        merc_id: u32,
    ) {
        self.group_log.note(gid, character_id, name);
        let name = name.to_string();
        self.writer
            .submit(crate::groups::GROUP_KEY, move |db| {
                let name = name.clone();
                async move {
                    let Some(pool) = &db.pool else { return };
                    let Ok(mut conn) = pool.get_conn().await else {
                        return;
                    };
                    let row = eq_db_repos::tables::group_id::GroupId {
                        group_id: gid,
                        name,
                        character_id,
                        bot_id,
                        merc_id,
                    };
                    let _ = db
                        .repo::<eq_db_repos::tables::group_id::GroupId>()
                        .replace_one(&mut conn, &row)
                        .await;
                }
            })
            .await;
    }

    /// `Group::SendHPPacketsFrom(member)` for an NPC member: the health packet, then (SoD and later,
    /// which every client here is) the mana and endurance percent, to each client of the group.
    pub fn group_send_npc_hp_packets_from(&mut self, gid: u32, npc: u16) {
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let pct = |cur: i64, max: i64| crate::vitals::percent(cur, max);
        let short = |v: u8| {
            let [lo, hi] = npc.to_le_bytes();
            vec![lo, hi, v]
        };
        let packets = [
            (
                OP_MobHealth,
                crate::combat::mob_health(npc, n.current_hp, n.max_hp),
            ),
            (OP_MobManaUpdate, short(pct(n.mana, n.max_mana))),
            (OP_MobEnduranceUpdate, short(pct(n.endurance, n.max_end))),
        ];
        let Some(g) = self.groups.get_group(gid) else {
            return;
        };
        let clients: Vec<u16> = g
            .members
            .iter()
            .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
            .collect();
        for cid in clients {
            if let Some(c) = self.cl(cid) {
                for (op, body) in &packets {
                    c.queue_connected(*op, body.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::Group;
    use crate::itest;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    fn client(s: &mut Server, name: &[u8]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.to_vec();
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, name: &str) -> u16 {
        let t = NpcType {
            current_hp: 50,
            max_hp: 100,
            ..Default::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.name = name.as_bytes().to_vec();
        n.current_hp = 50;
        n.max_hp = 100;
        let id = s.entity.get_free_id();
        n.id = id;
        s.entity.npcs.insert(id, n);
        id
    }

    /// zone/groups.cpp:223-345 `Group::AddMember(Mob*)` for a merc: the name joins the list, each client
    /// of the group gets the join packet and the member's health, mana and endurance percent
    /// (`SendHPPacketsFrom`, 428); a name already in the group, or a full group, is refused.
    #[tokio::test]
    async fn an_npc_joins_a_group() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let host = client(&mut s, b"Host");
        let mut g = Group::new(5, "Host".into());
        g.add_member("Host".into(), 42, false);
        s.groups.groups.insert(5, g);
        let m = npc(&mut s, "Soldier_Rok");
        let kind = GroupNpcKind::Merc {
            merc_id: 9,
            owner_character_id: 42,
        };
        assert!(s.group_add_npc_member(5, m, kind).await);
        let g = s.groups.get_group(5).unwrap();
        assert_eq!(g.members[1].name, "Soldier Rok");
        assert!(g.members[1].is_merc && g.members[1].character_id == 42);
        let ops: Vec<_> = s.cl(host).unwrap().outbox.iter().map(|o| o.0).collect();
        assert_eq!(
            ops,
            [
                OP_GroupUpdate,
                OP_MobHealth,
                OP_MobManaUpdate,
                OP_MobEnduranceUpdate
            ]
        );
        assert_eq!(
            s.cl(host).unwrap().outbox[1].1,
            [m as u8, (m >> 8) as u8, 50]
        );
        // already a member
        assert!(!s.group_add_npc_member(5, m, kind).await);
        // a full group
        for i in 0..4 {
            let n = npc(&mut s, &format!("Fill{}", ["A", "B", "C", "D"][i]));
            let ok = s
                .group_add_npc_member(5, n, GroupNpcKind::Bot { bot_id: 1 })
                .await;
            assert!(
                ok,
                "fill {i}, count {}",
                s.groups.get_group(5).unwrap().count()
            );
        }
        let n = npc(&mut s, "TooMany");
        assert_eq!(s.groups.get_group(5).unwrap().count(), 6);
        assert!(
            !s.group_add_npc_member(5, n, GroupNpcKind::Bot { bot_id: 1 })
                .await
        );
    }
}
