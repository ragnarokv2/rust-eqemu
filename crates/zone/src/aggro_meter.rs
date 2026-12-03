//! The aggro meter of the RoF2 client: zone/aggromanager.h (`AggroMeter`), client.cpp
//! `Client::ProcessAggroMeter`, client_packet.cpp `Handle_OP_AggroMeterLockTarget`, hate_list.cpp
//! `HateList::GetHateRatio` - upstream 1d9cb5c.
//!
//! Once a second (and when the client locks a target) the client is told whose hate the meter shows
//! (`OP_AggroMeterTargetInfo`) and the percentages that changed (`OP_AggroMeterUpdate`): its own hate
//! against the NPC's current target, the second on the list, the others of its group, and its extended
//! targets.
//!
//! Difference from upstream: the second on the hate list (`Mob::GetSecondaryHate`) is the entry with
//! the most hate after the client itself; upstream runs its target selection (range and the
//! `Aggro:SmartAggroList` bonuses) with the client skipped.

use eq_rof2::ops::{OP_AggroMeterTargetInfo, OP_AggroMeterUpdate};

use crate::Server;
use crate::hate_list::HateList;
use crate::timer::Timer;

/// `AggroMeter::AggroTypes`
pub const AT_PLAYER: usize = 0;
pub const AT_SECONDARY: usize = 1;
pub const AT_GROUP1: usize = 2;
pub const AT_GROUP5: usize = 6;
pub const AT_XTARGET1: usize = 7;
pub const AT_MAX: usize = 27;

/// `AGGRO_METER_UPDATE_MS` (common/features.h)
const UPDATE_MS: u32 = 1000;

/// `AggroMeter`: what the client was last told.
pub struct AggroMeter {
    pct: [i32; AT_MAX],
    /// the spawn the client locked the meter on (0: none)
    lock_id: u32,
    /// the client's target, or the target of the player it targets
    target_id: u32,
    /// the second on the list when the client has aggro, else the one who has it
    secondary_id: u32,
    lock_changed: bool,
    /// aggro_meter_timer
    pub timer: Timer,
}

impl Default for AggroMeter {
    fn default() -> Self {
        AggroMeter {
            pct: [0; AT_MAX],
            lock_id: 0,
            target_id: 0,
            secondary_id: 0,
            lock_changed: false,
            timer: Timer::new(UPDATE_MS),
        }
    }
}

impl AggroMeter {
    pub fn set_lock_id(&mut self, id: u32) {
        self.lock_id = id;
        self.lock_changed = true;
    }

    pub fn lock_id(&self) -> u32 {
        self.lock_id
    }

    pub fn target_id(&self) -> u32 {
        self.target_id
    }

    /// set_pct: true when the value changed
    fn set_pct(&mut self, at: usize, pct: i32) -> bool {
        if self.pct[at] == pct {
            return false;
        }
        self.pct[at] = pct;
        true
    }
}

/// HateList::GetHateRatio: the hate of `other` as a percentage of the hate of `top` (1 to 999), 0
/// when `other` is not on the list, 999 when `top` is not.
pub fn hate_ratio(list: &HateList, top: Option<u16>, other: Option<u16>) -> i32 {
    let Some(other_hate) = other
        .filter(|o| list.contains(*o))
        .map(|o| list.hate_of(o))
        .filter(|h| *h >= 1)
    else {
        return 0;
    };
    let Some(top_hate) = top
        .filter(|t| list.contains(*t))
        .map(|t| list.hate_of(t))
        .filter(|h| *h >= 1)
    else {
        return 999;
    };
    (other_hate.saturating_mul(100) / top_hate).clamp(1, 999) as i32
}

impl Server {
    /// The hate list and the target of a mob (a client has an empty list)
    fn hate_of_mob(&self, id: u16) -> Option<(&HateList, Option<u16>)> {
        if let Some(n) = self.entity.npcs.get(&id) {
            return Some((&n.combat.hate, n.combat.target));
        }
        self.entity
            .clients
            .get(&id)
            .map(|c| (&c.combat.hate, c.combat.target))
    }

    /// The others of the client's raid group or group that are in the zone, five at most
    fn aggro_meter_group(&self, id: u16) -> Vec<u16> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let name = eq_db_repos::latin1_decode(&c.name);
        let names: Vec<&str> = if let Some((raid, gid)) = self
            .raids
            .raids
            .values()
            .find_map(|r| r.member(&name).map(|m| (r, m.group)))
            .filter(|(_, gid)| *gid != crate::raids::RAID_GROUPLESS)
        {
            // IsRaidGrouped: the members of the same raid group
            if gid >= crate::raids::MAX_RAID_GROUPS {
                return vec![];
            }
            raid.members
                .iter()
                .filter(|m| m.group == gid)
                .map(|m| m.name.as_str())
                .collect()
        } else if let Some(g) = self.groups.get_group_by_client_name(&name) {
            g.members.iter().map(|m| m.name.as_str()).collect()
        } else {
            vec![]
        };
        names
            .into_iter()
            .filter_map(|n| self.entity.by_name(n.as_bytes()))
            .filter(|m| *m != id)
            .take(AT_GROUP5 - AT_GROUP1 + 1)
            .collect()
    }

    /// Client::ProcessAggroMeter
    pub(crate) fn process_aggro_meter(&mut self, id: u16) {
        // AggroMeterAvailable: every client here is RoF2
        if !self.rules.b("Character:EnableAggroMeter") {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut target_id = c.aggro_meter.target_id;
        let mut send_target = false;
        // the client's target, or the target of the player (or the player's pet) it targets
        let cur = c.combat.target.filter(|t| *t != id);
        if let Some(t) = cur.filter(|t| self.hate_of_mob(*t).is_some()) {
            let client_pet = self
                .entity
                .npcs
                .get(&t)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| self.entity.clients.contains_key(&p.owner));
            let is_npc = self.entity.npcs.contains_key(&t);
            if is_npc && !client_pet {
                if u32::from(t) != target_id {
                    target_id = u32::from(t);
                    send_target = true;
                }
            } else if let Some(tt) = self.hate_of_mob(t).and_then(|(_, tt)| tt)
                && self.hate_of_mob(tt).is_some()
                && u32::from(tt) != target_id
            {
                target_id = u32::from(tt);
                send_target = true;
            }
        } else if target_id != 0 {
            target_id = 0;
            send_target = true;
        }

        let old_secondary = c.aggro_meter.secondary_id;
        let cur = u16::try_from(target_id)
            .ok()
            .and_then(|t| self.hate_of_mob(t));
        let mut has_aggro = false;
        let mut secondary: Option<u16> = None;
        if let Some((hate, tar)) = cur {
            if tar == Some(id) {
                // we have aggro: the next one on the list
                secondary = hate.target_by(|h, amount| (h != id).then_some(amount));
                has_aggro = true;
            } else {
                // the one it attacks, when that is for aggro reasons
                secondary = tar.filter(|t| hate.contains(*t));
            }
        }
        // (type, percentage) for every entry the meter shows
        let mut wanted: Vec<(usize, i32)> = vec![];
        if let Some((hate, tar)) = cur {
            wanted.push((AT_PLAYER, hate_ratio(hate, tar, Some(id))));
            wanted.push((
                AT_SECONDARY,
                if has_aggro {
                    hate_ratio(hate, Some(id), secondary)
                } else if secondary.is_some() {
                    100
                } else {
                    0
                },
            ));
            for (i, m) in self.aggro_meter_group(id).into_iter().enumerate() {
                wanted.push((AT_GROUP1 + i, hate_ratio(hate, tar, Some(m))));
            }
        } else {
            wanted.extend((AT_PLAYER..=AT_GROUP5).map(|at| (at, 0)));
        }
        // the extended targets: an NPC shows our hate against its tank, a player theirs against
        // our target
        for (i, slot) in c.xt.slots[..usize::from(c.xt.max)].iter().enumerate() {
            if slot.id == 0 || AT_XTARGET1 + i >= AT_MAX {
                continue;
            }
            let ratio = if let Some(n) = self.entity.npcs.get(&slot.id) {
                hate_ratio(&n.combat.hate, n.combat.target, Some(id))
            } else if !self.entity.clients.contains_key(&slot.id) {
                continue;
            } else if let Some((hate, tar)) = cur {
                hate_ratio(hate, tar, Some(slot.id))
            } else {
                0
            };
            wanted.push((AT_XTARGET1 + i, ratio));
        }

        let Some(c) = self.cl(id) else { return };
        c.aggro_meter.target_id = target_id;
        if std::mem::take(&mut c.aggro_meter.lock_changed) {
            send_target = true;
        }
        if send_target {
            let mut p = c.aggro_meter.lock_id.to_le_bytes().to_vec();
            p.extend(target_id.to_le_bytes());
            c.queue(OP_AggroMeterTargetInfo, p);
        }
        let mut p: Vec<u8> = vec![];
        let mut send = false;
        let secondary_id = secondary.map_or(0, u32::from);
        if secondary_id != old_secondary {
            c.aggro_meter.secondary_id = secondary_id;
            p.push(1);
            p.extend(secondary_id.to_le_bytes());
            send = true;
        } else {
            p.push(0);
        }
        let count_at = p.len();
        p.push(0);
        let mut count = 0u8;
        for (at, pct) in wanted {
            if c.aggro_meter.set_pct(at, pct) {
                count += 1;
                p.push(at as u8);
                p.extend((pct as u16).to_le_bytes());
            }
        }
        if send || count > 0 {
            p[count_at] = count;
            c.queue(OP_AggroMeterUpdate, p);
        }
    }

    /// The once a second pass for every client (client_process.cpp `aggro_meter_timer`).
    pub(crate) fn process_aggro_meters(&mut self) {
        let due: Vec<u16> = self
            .entity
            .clients
            .iter_mut()
            .filter_map(|(&id, c)| (c.in_zone() && c.aggro_meter.timer.check()).then_some(id))
            .collect();
        for id in due {
            self.process_aggro_meter(id);
        }
    }

    /// Handle_OP_AggroMeterLockTarget: the spawn id the client locks the meter on (0 unlocks), and
    /// the meter again at once.
    pub(crate) fn handle_aggro_meter_lock_target(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let lock = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        if let Some(c) = self.cl(id) {
            c.aggro_meter.set_lock_id(lock);
        }
        self.process_aggro_meter(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::itest;

    fn client(s: &mut Server, name: &str) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        let id = s.entity.add_client(c);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        id
    }

    fn add_npc(s: &mut Server) -> u16 {
        let t = crate::npc_types::NpcType {
            name: "a_rat".into(),
            level: 1,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(t),
            0,
            [0.0; 4],
            None,
        ))
    }

    /// The (type, percentage) entries of the OP_AggroMeterUpdate packets, and the secondary ids sent
    fn updates(s: &mut Server, id: u16) -> (Vec<(u8, u16)>, Vec<u32>) {
        let mut entries = vec![];
        let mut secondaries = vec![];
        for (op, p) in s.cl(id).unwrap().outbox.drain(..) {
            if op != OP_AggroMeterUpdate {
                continue;
            }
            let mut at = 1;
            if p[0] == 1 {
                secondaries.push(u32::from_le_bytes(p[1..5].try_into().unwrap()));
                at = 5;
            }
            let count = usize::from(p[at]);
            at += 1;
            assert_eq!(p.len(), at + count * 3, "the packet ends with its entries");
            for e in p[at..].chunks(3) {
                entries.push((e[0], u16::from_le_bytes([e[1], e[2]])));
            }
        }
        (entries, secondaries)
    }

    #[test]
    fn the_hate_ratio_is_a_percentage_of_the_top_between_1_and_999() {
        let mut h = HateList::default();
        h.add(1, 200, 0);
        h.add(2, 50, 0);
        h.add(3, 0, 0);
        assert_eq!(hate_ratio(&h, Some(1), Some(2)), 25);
        assert_eq!(hate_ratio(&h, Some(2), Some(1)), 400);
        assert_eq!(hate_ratio(&h, Some(1), Some(1)), 100);
        // not on the list, or without hate: 0; a top that is not on it: 999
        assert_eq!(hate_ratio(&h, Some(1), Some(9)), 0);
        assert_eq!(hate_ratio(&h, Some(1), Some(3)), 0);
        assert_eq!(hate_ratio(&h, Some(9), Some(2)), 999);
        assert_eq!(hate_ratio(&h, None, Some(2)), 999);
        assert_eq!(hate_ratio(&h, Some(1), None), 0);
        // never below 1 for someone on the list, never above 999
        h.add(4, 1, 0);
        h.add(5, 1_000_000, 0);
        assert_eq!(hate_ratio(&h, Some(5), Some(4)), 1);
        assert_eq!(hate_ratio(&h, Some(4), Some(5)), 999);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_meter_follows_the_target_and_sends_only_what_changed() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let tank = client(&mut s, "Tank");
        let npc = add_npc(&mut s);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(tank, 200, 0);
            n.combat.hate.add(me, 50, 0);
            n.combat.target = Some(tank);
        }
        // no target: nothing to say
        s.cl(me).unwrap().outbox.clear();
        s.process_aggro_meter(me);
        assert!(s.cl(me).unwrap().outbox.is_empty());

        s.cl(me).unwrap().combat.target = Some(npc);
        s.process_aggro_meter(me);
        let info: Vec<Vec<u8>> = s
            .cl(me)
            .unwrap()
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_AggroMeterTargetInfo)
            .map(|(_, p)| p.clone())
            .collect();
        assert_eq!(
            info,
            [[0u32.to_le_bytes(), u32::from(npc).to_le_bytes()].concat()]
        );
        // 25% of the tank's hate; the tank is the secondary at 100%
        let (entries, secondaries) = updates(&mut s, me);
        assert_eq!(entries, [(AT_PLAYER as u8, 25), (AT_SECONDARY as u8, 100)]);
        assert_eq!(secondaries, [u32::from(tank)]);

        // nothing changed: nothing sent
        s.process_aggro_meter(me);
        assert!(s.cl(me).unwrap().outbox.is_empty());

        // we take aggro: we are at 100%, the tank is second with half of our hate
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.set_hate(me, 400);
            n.combat.target = Some(me);
        }
        s.process_aggro_meter(me);
        let (entries, secondaries) = updates(&mut s, me);
        assert_eq!(entries, [(AT_PLAYER as u8, 100), (AT_SECONDARY as u8, 50)]);
        assert!(secondaries.is_empty(), "the secondary is still the tank");

        // the target is dropped: the meter is cleared
        s.cl(me).unwrap().combat.target = None;
        s.process_aggro_meter(me);
        assert!(
            s.cl(me)
                .unwrap()
                .outbox
                .iter()
                .any(|(op, p)| *op == OP_AggroMeterTargetInfo && p[4..8] == [0; 4])
        );
        let (entries, secondaries) = updates(&mut s, me);
        assert_eq!(entries, [(AT_PLAYER as u8, 0), (AT_SECONDARY as u8, 0)]);
        assert_eq!(secondaries, [0]);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn group_members_and_a_locked_target_are_shown() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let me = client(&mut s, "Me");
        let mate = client(&mut s, "Mate");
        let npc = add_npc(&mut s);
        let mut g = crate::groups::Group::new(1, "Me".into());
        g.add_member("Me".into(), 1, false);
        g.add_member("Mate".into(), 2, false);
        g.add_member("Elsewhere".into(), 3, false);
        s.groups.groups.insert(1, g);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(me, 100, 0);
            n.combat.hate.add(mate, 80, 0);
            n.combat.target = Some(me);
        }
        s.cl(me).unwrap().combat.target = Some(npc);
        s.cl(me).unwrap().outbox.clear();
        s.process_aggro_meter(me);
        let (entries, _) = updates(&mut s, me);
        assert_eq!(
            entries,
            [
                (AT_PLAYER as u8, 100),
                (AT_SECONDARY as u8, 80),
                (AT_GROUP1 as u8, 80)
            ]
        );

        // a lock is told at once, with the target the meter is on
        s.handle_aggro_meter_lock_target(me, &u32::from(mate).to_le_bytes());
        let out = &s.cl(me).unwrap().outbox;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, OP_AggroMeterTargetInfo);
        assert_eq!(
            out[0].1,
            [u32::from(mate).to_le_bytes(), u32::from(npc).to_le_bytes()].concat()
        );
        assert_eq!(s.cl(me).unwrap().aggro_meter.lock_id(), u32::from(mate));
        // too short: ignored
        s.cl(me).unwrap().outbox.clear();
        s.handle_aggro_meter_lock_target(me, &[1, 0]);
        assert!(s.cl(me).unwrap().outbox.is_empty());

        // the rule turns the meter off
        s.rules.set("Character:EnableAggroMeter", "false");
        s.cl(me).unwrap().combat.target = None;
        s.process_aggro_meter(me);
        assert!(s.cl(me).unwrap().outbox.is_empty());
    }
}
