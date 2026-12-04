//! What a group, or a raid group, sees of a member: its health, mana and endurance percent
//! (zone/groups.cpp, zone/raids.cpp and the group and raid half of `Mob::SendHPUpdate`).
//!
//! The C++ zone never gives another client the real numbers ("they don't need to know the real hp"):
//! only the own client gets OP_HPUpdate.

use eq_rof2::EmuOp;
use eq_rof2::ops::{
    OP_EnduranceUpdate, OP_ManaUpdate, OP_MobEnduranceUpdate, OP_MobHealth, OP_MobManaUpdate,
};

use crate::Server;
use crate::vitals::{PARTY_END, PARTY_MANA, percent};

/// `MobManaUpdate_Struct` / `MobEnduranceUpdate_Struct` {spawn_id u16, percent u8}
fn short(id: u16, pct: u8) -> Vec<u8> {
    let [lo, hi] = id.to_le_bytes();
    vec![lo, hi, pct]
}

impl Server {
    /// The other clients in the zone that share the raid group of client `id` (`Raid::GetGroup`: the
    /// members outside the raid's groups share one), else its group.
    pub(crate) fn party_of(&self, id: u16) -> Vec<u16> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let name = eq_db_repos::latin1_decode(&c.name);
        let in_zone = |n: &str| self.entity.by_name(n.as_bytes()).filter(|&m| m != id);
        if let Some(r) = self.raids.by_member(&name) {
            let gid = r.group_of(&name);
            r.members
                .iter()
                .filter(|m| m.group == gid)
                .filter_map(|m| in_zone(&m.name))
                .collect()
        } else if let Some(g) = self.groups.get_group_by_client_name(&name) {
            g.members.iter().filter_map(|m| in_zone(&m.name)).collect()
        } else {
            vec![]
        }
    }

    /// `Mob::CreateHPPacket` and the two percent packets of client `of`
    fn party_packets(&self, of: u16) -> Option<[(EmuOp, Vec<u8>); 3]> {
        let c = self.entity.clients.get(&of)?;
        Some([
            (
                OP_MobHealth,
                crate::combat::mob_health(of, c.combat_hp(), c.max_hp),
            ),
            (OP_MobManaUpdate, short(of, percent(c.mana, c.max_mana))),
            (
                OP_MobEnduranceUpdate,
                short(of, percent(c.endurance, c.max_end)),
            ),
        ])
    }

    /// `Group::SendHPPacketsFrom` and `Raid::SendHPManaEndPacketsFrom`: the party of client `id` gets
    /// its health, mana and endurance percent (`Mob::SendHPUpdate` when the health percent changed,
    /// whatever changed it).
    pub(crate) fn send_hp_packets_from(&mut self, id: u16) {
        let party = self.party_of(id);
        if party.is_empty() {
            return;
        }
        let Some(packets) = self.party_packets(id) else {
            return;
        };
        for other in party {
            if let Some(c) = self.entity.clients.get_mut(&other) {
                for (op, body) in &packets {
                    c.queue_connected(*op, body.clone());
                }
            }
        }
    }

    /// `Group::SendHPManaEndPacketsTo` and `Raid::SendHPManaEndPacketsTo`: client `id` gets the three
    /// percents of every member of its party (a member joined, zoned in or changed its raid group).
    pub(crate) fn send_hp_mana_end_packets_to(&mut self, id: u16) {
        let packets: Vec<_> = self
            .party_of(id)
            .into_iter()
            .filter_map(|o| self.party_packets(o))
            .flatten()
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for (op, body) in packets {
                c.queue_connected(op, body);
            }
        }
    }

    /// What `Client::CheckManaEndUpdate` tells others when the mana or endurance percent of client `id`
    /// changed (`due`: `PARTY_MANA`, `PARTY_END`): `Raid::SendManaPacketFrom`,
    /// `Raid::SendEndurancePacketFrom`, `Group::SendManaPacketFrom` and
    /// `Group::SendEndurancePacketFrom` give the percent to its party, and `QueueClientsByXTarget` gives
    /// the numbers to whoever holds the client in an extended target slot.
    pub(crate) fn send_mana_end_to_others(&mut self, id: u16, due: u8) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let stats = [
            (
                PARTY_MANA,
                OP_MobManaUpdate,
                OP_ManaUpdate,
                c.mana,
                c.max_mana,
            ),
            (
                PARTY_END,
                OP_MobEnduranceUpdate,
                OP_EnduranceUpdate,
                c.endurance,
                c.max_end,
            ),
        ];
        let party = self.party_of(id);
        for (bit, to_party, to_xtarget, cur, max) in stats {
            if due & bit == 0 {
                continue;
            }
            // ManaUpdate_Struct / EnduranceUpdate_Struct {cur u32, max u32, spawn_id u16}
            let mut full = (cur as u32).to_le_bytes().to_vec();
            full.extend((max as u32).to_le_bytes());
            full.extend(id.to_le_bytes());
            for (other, c) in self.entity.clients.iter_mut().filter(|(o, _)| **o != id) {
                if party.contains(other) {
                    c.queue_connected(to_party, short(id, percent(cur, max)));
                }
                if c.xt.has(id) {
                    c.queue_connected(to_xtarget, full.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::{Group, GroupMember};

    fn world(names: &[&str]) -> (Server, Vec<u16>) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut ids = vec![];
        for name in names {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.character_id = ids.len() as u32 + 1;
            c.max_hp = 200;
            c.set_combat_hp(200);
            c.max_mana = 100;
            c.max_end = 100;
            ids.push(s.entity.add_client(c));
        }
        (s, ids)
    }

    /// what a client got, the own-stat packets aside
    fn got(s: &mut Server, id: u16) -> Vec<(EmuOp, Vec<u8>)> {
        std::mem::take(&mut s.cl(id).unwrap().outbox)
            .into_iter()
            .filter(|(op, _)| {
                [
                    OP_MobHealth,
                    OP_MobManaUpdate,
                    OP_MobEnduranceUpdate,
                    OP_ManaUpdate,
                    OP_EnduranceUpdate,
                    eq_rof2::ops::OP_HPUpdate,
                ]
                .contains(op)
            })
            .collect()
    }

    /// A group member's bars follow its health, mana and endurance percent, whatever changed them
    /// (before: the real hit points, and only when the member was hit; mana and endurance never), a
    /// client that holds the member in an extended target slot gets the mana numbers, and nobody but
    /// the member itself gets OP_HPUpdate.
    #[test]
    fn the_group_sees_a_members_health_mana_and_endurance_percent() {
        let (mut s, ids) = world(&["Aay", "Bee", "Cee"]);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let mut g = Group::new(1, "Aay".into());
        for (i, n) in ["Aay", "Bee"].iter().enumerate() {
            g.members.push(GroupMember {
                name: (*n).into(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        s.cl(c).unwrap().xt.slots[0].id = a;
        let [alo, ahi] = a.to_le_bytes();
        // healed from 100 to 150 of 200: the percent, with mana and endurance
        s.cl(a).unwrap().set_combat_hp(100);
        let _ = s.cl(a).unwrap().send_hp_update(false);
        s.cl(a).unwrap().set_combat_hp(150);
        let health = s.cl(a).unwrap().send_hp_update(false);
        assert!(health.is_some());
        for id in [a, b, c] {
            got(&mut s, id);
        }
        s.send_health_to_targeters(a, health);
        assert_eq!(
            got(&mut s, b),
            vec![
                (OP_MobHealth, vec![alo, ahi, 75]),
                (OP_MobManaUpdate, vec![alo, ahi, 0]),
                (OP_MobEnduranceUpdate, vec![alo, ahi, 0]),
            ]
        );
        // the extended targeter gets the health like anybody who watches the member
        assert_eq!(got(&mut s, c), vec![(OP_MobHealth, vec![alo, ahi, 75])]);
        // mana to 40 of 100: the percent to the group, the numbers to the extended targeter
        s.cl(a).unwrap().set_mana(40);
        let due = std::mem::take(&mut s.cl(a).unwrap().vitals.others_due);
        assert_eq!(due & PARTY_MANA, PARTY_MANA);
        for id in [a, b, c] {
            got(&mut s, id);
        }
        s.send_mana_end_to_others(a, due);
        assert_eq!(got(&mut s, b), vec![(OP_MobManaUpdate, vec![alo, ahi, 40])]);
        let mut full = 40u32.to_le_bytes().to_vec();
        full.extend(100u32.to_le_bytes());
        full.extend(a.to_le_bytes());
        assert_eq!(got(&mut s, c), vec![(OP_ManaUpdate, full)]);
        assert!(got(&mut s, a).is_empty());
        // a member who joins gets the others' three percents
        s.send_hp_mana_end_packets_to(b);
        assert_eq!(
            got(&mut s, b),
            vec![
                (OP_MobHealth, vec![alo, ahi, 75]),
                (OP_MobManaUpdate, vec![alo, ahi, 40]),
                (OP_MobEnduranceUpdate, vec![alo, ahi, 0]),
            ]
        );
    }

    /// In a raid the members of the same raid group get them, another raid group does not.
    #[test]
    fn a_raid_group_sees_its_own_members_only() {
        let (mut s, ids) = world(&["Aay", "Bee", "Cee"]);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let mut r = crate::raids::Raid::new(3, "Aay");
        for (n, group) in [("Aay", 0), ("Bee", 0), ("Cee", 1)] {
            r.members.push(crate::raids::RaidMember {
                name: n.into(),
                group,
                ..Default::default()
            });
        }
        s.raids.raids.insert(3, r);
        assert_eq!(s.party_of(a), vec![b]);
        assert!(s.party_of(c).is_empty());
        s.cl(a).unwrap().set_endurance(25);
        let due = std::mem::take(&mut s.cl(a).unwrap().vitals.others_due);
        for id in [a, b, c] {
            got(&mut s, id);
        }
        s.send_mana_end_to_others(a, due);
        let [alo, ahi] = a.to_le_bytes();
        assert_eq!(
            got(&mut s, b),
            vec![(OP_MobEnduranceUpdate, vec![alo, ahi, 25])]
        );
        assert!(got(&mut s, c).is_empty());
    }
}
