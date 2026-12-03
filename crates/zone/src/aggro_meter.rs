//! The RoF2 aggro meter (zone/aggromanager.cpp, `Client::ProcessAggroMeter`, `Handle_OP_AggroMeterLockTarget`):
//! once a second the client is sent `OP_AggroMeterTargetInfo` when the lock or the meter's target changed and
//! `OP_AggroMeterUpdate` with the hate percentage of itself, the secondary (the next on the target's hate list,
//! or the current tank), its group or raid group and its extended targets, for what changed since the last time.
//!
//! Deviation: the secondary is the entry with the most raw hate other than the client; upstream's
//! `GetMobWithMostHateOnList` also weighs the smart aggro bonuses, sanctuary, mez and fear. Bots, and so
//! `IsPetOwnerOfClientBot`, are not in this port.

use eq_rof2::ops::{OP_AggroMeterTargetInfo, OP_AggroMeterUpdate};

use crate::Server;
use crate::timer::Timer;

const AT_PLAYER: usize = 0;
const AT_SECONDARY: usize = 1;
const AT_GROUP1: usize = 2;
const AT_GROUP5: usize = 6;
const AT_XTARGET1: usize = 7;
const AT_MAX: usize = 27;
/// AGGRO_METER_UPDATE_MS
const UPDATE_MS: u32 = 1000;

/// `AggroMeter` (aggromanager.h) and the client's `aggro_meter_timer`.
pub struct AggroMeter {
    pct: [i16; AT_MAX],
    pub lock_id: i32,
    target_id: i32,
    secondary_id: i32,
    lock_changed: bool,
    pub(crate) timer: Timer,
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
    pub fn set_lock_id(&mut self, id: i32) {
        self.lock_id = id;
        self.lock_changed = true;
    }

    /// True when the percentage changed.
    fn set_pct(&mut self, t: usize, pct: i32) -> bool {
        let pct = pct as i16;
        if self.pct[t] == pct {
            return false;
        }
        self.pct[t] = pct;
        true
    }
}

/// `HateList::GetHateRatio(top, other)` on the entries `(id, hate)`.
fn ratio_of(hate_of: impl Fn(u16) -> Option<i64>, top: Option<u16>, other: u16) -> i32 {
    let o = match hate_of(other) {
        Some(h) if h >= 1 => h,
        _ => return 0,
    };
    match top.and_then(&hate_of) {
        Some(t) if t >= 1 => (o.saturating_mul(100) / t).clamp(1, 999) as i32,
        // shouldn't happen if you call it right
        _ => 999,
    }
}

impl Server {
    /// `Mob::GetHateRatio(first, with)` on `mob`'s hate list (a client keeps none: 0).
    fn hate_ratio(&self, mob: u16, first: Option<u16>, with: u16) -> i32 {
        let Some(n) = self.entity.npcs.get(&mob) else {
            return 0;
        };
        let h = &n.combat.hate;
        ratio_of(|e| h.contains(e).then(|| h.hate_of(e)), first, with)
    }

    /// The once a second pass for every client.
    pub(crate) fn process_aggro_meters(&mut self) {
        if !self.rules.b("Character:EnableAggroMeter") {
            return;
        }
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

    /// `Client::ProcessAggroMeter`
    pub(crate) fn process_aggro_meter(&mut self, id: u16) {
        if !self.rules.b("Character:EnableAggroMeter") {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let mut meter_target = c.aggro_meter.target_id;
        let mut send_targetinfo = false;
        match c.combat.target.filter(|t| *t != id) {
            Some(t) if self.entity.npcs.contains_key(&t) => {
                if i32::from(t) != meter_target {
                    meter_target = i32::from(t);
                    send_targetinfo = true;
                }
            }
            Some(t) if self.entity.clients.contains_key(&t) => {
                // a player: what it targets
                if let Some(tt) = self
                    .mob_target(t)
                    .filter(|tt| i32::from(*tt) != meter_target)
                {
                    meter_target = i32::from(tt);
                    send_targetinfo = true;
                }
            }
            Some(_) => {}
            None if meter_target != 0 => {
                meter_target = 0;
                send_targetinfo = true;
            }
            None => {}
        }
        let name = String::from_utf8_lossy(&c.name).to_string();
        let max_xt = usize::from(c.xt.max);
        let xt_ids: Vec<u16> = c.xt.slots.iter().take(max_xt).map(|s| s.id).collect();
        let group_members: Vec<u16> = if let Some(r) = self.raids.by_member(&name) {
            let gid = r.group_of(&name);
            if gid < crate::raids::MAX_RAID_GROUPS {
                r.members
                    .iter()
                    .filter(|m| m.group == gid && m.name != name)
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .take(AT_GROUP5 - AT_GROUP1 + 1)
                    .collect()
            } else {
                vec![]
            }
        } else if let Some(g) = self.group_id_of_client(id) {
            self.group_zone_clients(g)
                .into_iter()
                .filter(|m| *m != id)
                .collect()
        } else {
            vec![]
        };

        let cur_tar = u16::try_from(meter_target).ok().filter(|t| {
            *t != 0 && (self.entity.npcs.contains_key(t) || self.entity.clients.contains_key(t))
        });
        let cur_target = cur_tar.and_then(|t| self.mob_target(t));
        // the secondary: the next on the hate list when we have aggro, else the tank
        let mut secondary: Option<u16> = None;
        let mut has_aggro = false;
        if let Some(n) = cur_tar.and_then(|t| self.entity.npcs.get(&t)) {
            if n.combat.target == Some(id) {
                has_aggro = true;
                secondary = n.combat.hate.target_by(|e, h| (e != id).then_some(h));
            } else {
                secondary = n.combat.target.filter(|tt| n.combat.hate.contains(*tt));
            }
        }

        let mut head: Vec<u8> = vec![];
        let mut send = false;
        let mut new_secondary = self.entity.clients[&id].aggro_meter.secondary_id;
        match secondary {
            Some(s) if i32::from(s) != new_secondary => {
                new_secondary = i32::from(s);
                head.push(1);
                head.extend((new_secondary as u32).to_le_bytes());
                send = true;
            }
            None if new_secondary != 0 => {
                new_secondary = 0;
                head.push(1);
                head.extend(0u32.to_le_bytes());
                send = true;
            }
            _ => head.push(0),
        }
        let mut pcts: Vec<(usize, i32)> = vec![];
        if let Some(t) = cur_tar {
            pcts.push((AT_PLAYER, self.hate_ratio(t, cur_target, id)));
            pcts.push((
                AT_SECONDARY,
                if has_aggro {
                    secondary.map_or(0, |s| self.hate_ratio(t, Some(id), s))
                } else if secondary.is_some() {
                    100
                } else {
                    0
                },
            ));
            for (i, m) in group_members.iter().enumerate() {
                pcts.push((AT_GROUP1 + i, self.hate_ratio(t, cur_target, *m)));
            }
        } else {
            for t in AT_PLAYER..=AT_GROUP5 {
                pcts.push((t, 0));
            }
        }
        for (i, xt) in xt_ids.iter().enumerate() {
            if *xt == 0 {
                continue;
            }
            let ratio = if let Some(n) = self.entity.npcs.get(xt) {
                self.hate_ratio(*xt, n.combat.target, id)
            } else if self.entity.clients.contains_key(xt) {
                cur_tar.map_or(0, |t| self.hate_ratio(t, cur_target, *xt))
            } else {
                continue;
            };
            pcts.push((AT_XTARGET1 + i, ratio));
        }

        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let m = &mut c.aggro_meter;
        m.target_id = meter_target;
        m.secondary_id = new_secondary;
        if m.lock_changed {
            m.lock_changed = false;
            send_targetinfo = true;
        }
        let mut info = m.lock_id.to_le_bytes().to_vec();
        info.extend(m.target_id.to_le_bytes());
        let mut entries: Vec<(u8, i16)> = vec![];
        for (t, pct) in pcts {
            if m.set_pct(t, pct) {
                entries.push((t as u8, m.pct[t]));
            }
        }
        if send_targetinfo {
            c.queue(OP_AggroMeterTargetInfo, info);
        }
        if send || !entries.is_empty() {
            let mut p = head;
            p.push(entries.len() as u8);
            for (t, pct) in entries {
                p.push(t);
                p.extend((pct as u16).to_le_bytes());
            }
            c.queue(OP_AggroMeterUpdate, p);
        }
    }

    /// `Handle_OP_AggroMeterLockTarget`
    pub(crate) fn handle_aggro_meter_lock_target(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            crate::log!(
                Error,
                "Handle_OP_AggroMeterLockTarget had a packet that was too small"
            );
            return;
        }
        let lock = i32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        if let Some(c) = self.cl(id) {
            c.aggro_meter.set_lock_id(lock);
        }
        self.process_aggro_meter(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_is_a_percentage_of_the_top_clamped() {
        let list = |e: u16| match e {
            1 => Some(1000),
            2 => Some(250),
            3 => Some(0),
            4 => Some(1_000_000),
            _ => None,
        };
        assert_eq!(ratio_of(list, Some(1), 1), 100);
        assert_eq!(ratio_of(list, Some(1), 2), 25);
        // not on the list, or no hate: 0
        assert_eq!(ratio_of(list, Some(1), 9), 0);
        assert_eq!(ratio_of(list, Some(1), 3), 0);
        // the top is missing: 999
        assert_eq!(ratio_of(list, None, 2), 999);
        assert_eq!(ratio_of(list, Some(9), 2), 999);
        // at least 1 and at most 999
        assert_eq!(ratio_of(list, Some(4), 2), 1);
        assert_eq!(ratio_of(list, Some(2), 4), 999);
    }

    #[test]
    fn set_pct_reports_only_changes() {
        let mut m = AggroMeter::default();
        assert!(!m.set_pct(AT_PLAYER, 0));
        assert!(m.set_pct(AT_PLAYER, 50));
        assert!(!m.set_pct(AT_PLAYER, 50));
        m.set_lock_id(7);
        assert!(m.lock_changed);
    }

    #[tokio::test]
    async fn meter_follows_the_target_and_its_hate() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mk = || {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c
        };
        let me = s.entity.add_client(mk());
        let other = s.entity.add_client(mk());
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(
            std::sync::Arc::new(t),
            0,
            [1.0, 2.0, 3.0, 0.0],
            None,
        ));
        s.entity.clients.get_mut(&me).unwrap().combat.target = Some(npc);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(other, 1000, 0);
            n.combat.hate.add(me, 250, 0);
            n.combat.target = Some(other);
        }
        let ops = |s: &mut Server| -> Vec<(eq_rof2::EmuOp, Vec<u8>)> {
            std::mem::take(&mut s.entity.clients.get_mut(&me).unwrap().outbox)
        };
        ops(&mut s);
        s.process_aggro_meter(me);
        let sent = ops(&mut s);
        // the target info: lock 0, target the NPC
        assert_eq!(sent[0].0, OP_AggroMeterTargetInfo);
        assert_eq!(&sent[0].1[4..8], &u32::from(npc).to_le_bytes());
        // the update: the tank is the secondary, we are at 25 % of its hate
        assert_eq!(sent[1].0, OP_AggroMeterUpdate);
        let u = &sent[1].1;
        assert_eq!(u[0], 1);
        assert_eq!(&u[1..5], &u32::from(other).to_le_bytes());
        assert_eq!(u[5], 2);
        assert_eq!(u[6], AT_PLAYER as u8);
        assert_eq!(u16::from_le_bytes([u[7], u[8]]), 25);
        assert_eq!(u[9], AT_SECONDARY as u8);
        assert_eq!(u16::from_le_bytes([u[10], u[11]]), 100);
        // nothing changed: nothing is sent
        s.process_aggro_meter(me);
        assert!(ops(&mut s).is_empty());
        // locking a target sends the target info again
        s.handle_aggro_meter_lock_target(me, &[7, 0, 0, 0]);
        let sent = ops(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(&sent[0].1[..4], &7u32.to_le_bytes());
        s.handle_aggro_meter_lock_target(me, &[7]);
        assert!(ops(&mut s).is_empty());
        // the target goes: everything is cleared
        s.entity.clients.get_mut(&me).unwrap().combat.target = None;
        s.process_aggro_meter(me);
        let sent = ops(&mut s);
        assert_eq!(sent[0].0, OP_AggroMeterTargetInfo);
        assert_eq!(sent[1].0, OP_AggroMeterUpdate);
        assert_eq!(sent[1].1[5], 2);
    }
}
