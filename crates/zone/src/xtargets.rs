//! Extended targets (zone/client.cpp: the XTarget functions, xtargetautohaters.cpp, Handle_OP_XTargetRequest /
//! OP_XTargetAutoAddHaters / OP_XTargetOpen, EntityList::QueueClientsByXTarget).
//!
//! A RoF2 client has up to 20 extended target slots (`max` shown, 5 by default). An `Auto` slot holds a
//! mob that hates the client or someone in its group (the auto haters list), a manual slot holds a player
//! or NPC the player asked for (`CurrentTargetPC`, `CurrentTargetNPC`), the target's target, the pet or
//! its target. The client is told about every change with OP_XTargetResponse, and the slot's mob health goes
//! to the client like to someone targeting it (OP_MobHealth).
//!
//! The auto haters are worked out from the hate lists of the NPCs (the C++ keeps a count per mob in a list
//! shared by the group or raid), and refreshed once a second per client (`ProcessXTargetAutoHaters`).
//!
//! Elsewhere: the group tank / assist / puller and mark slots (`group_roles.rs`), the raid assist and mark
//! slots (`raid_roles.rs`), the slot count from AAs (`sync_max_xtargets`), `#show xtargets`
//! (`gmcmd_rest3.rs`). A raid shares its auto haters like a group (`xtarget_haters`). Not ported: mercenary
//! targets (mercenaries are out of scope).

use eq_rof2::ops::{OP_MobHealth, OP_XTargetOpenResponse, OP_XTargetResponse};

use crate::Server;
use crate::timer::Timer;

/// XTARGET_HARDCAP
pub const HARDCAP: usize = 20;
/// the default MaxXTargets
pub const DEFAULT_MAX: u8 = 5;

pub mod kind {
    pub const EMPTY: u32 = 0;
    pub const AUTO: u32 = 1;
    pub const CURRENT_TARGET_PC: u32 = 2;
    pub const CURRENT_TARGET_NPC: u32 = 3;
    pub const TARGETS_TARGET: u32 = 4;
    pub const GROUP_TANK: u32 = 5;
    pub const GROUP_TANK_TARGET: u32 = 6;
    pub const GROUP_ASSIST: u32 = 7;
    pub const GROUP_ASSIST_TARGET: u32 = 8;
    pub const PULLER: u32 = 9;
    pub const PULLER_TARGET: u32 = 10;
    pub const GROUP_MARK_TARGET1: u32 = 11;
    pub const GROUP_MARK_TARGET2: u32 = 12;
    pub const GROUP_MARK_TARGET3: u32 = 13;
    pub const RAID_ASSIST1: u32 = 14;
    pub const RAID_ASSIST2: u32 = 15;
    pub const RAID_ASSIST3: u32 = 16;
    pub const RAID_ASSIST1_TARGET: u32 = 17;
    pub const RAID_ASSIST2_TARGET: u32 = 18;
    pub const RAID_ASSIST3_TARGET: u32 = 19;
    pub const RAID_MARK_TARGET1: u32 = 20;
    pub const RAID_MARK_TARGET2: u32 = 21;
    pub const RAID_MARK_TARGET3: u32 = 22;
    pub const MY_PET: u32 = 23;
    pub const MY_PET_TARGET: u32 = 24;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub kind: u32,
    pub id: u16,
    pub name: Vec<u8>,
}

impl Default for Slot {
    fn default() -> Self {
        Slot {
            kind: kind::AUTO,
            id: 0,
            name: vec![],
        }
    }
}

/// The extended targets of a client.
pub struct XTargets {
    pub slots: Vec<Slot>,
    pub max: u8,
    /// XTargetAutoAddHaters
    pub auto_add: bool,
    /// the once-a-second pass over the auto haters
    pub timer: Timer,
}

impl Default for XTargets {
    fn default() -> Self {
        XTargets {
            slots: vec![Slot::default(); HARDCAP],
            max: DEFAULT_MAX,
            auto_add: true,
            timer: Timer::new(1000),
        }
    }
}

impl XTargets {
    pub fn has(&self, id: u16) -> bool {
        id != 0
            && self.slots[..usize::from(self.max)]
                .iter()
                .any(|s| s.id == id)
    }

    /// Mob removed from the zone: its slots empty (a manual NPC slot goes back to Auto). Returns whether
    /// anything changed.
    pub fn forget(&mut self, id: u16) -> bool {
        let mut changed = false;
        for s in self.slots.iter_mut().filter(|s| s.id == id && id != 0) {
            s.id = 0;
            if s.kind == kind::CURRENT_TARGET_NPC {
                s.kind = kind::AUTO;
            }
            changed = true;
        }
        changed
    }
}

fn slot_packet(max: u8, slot: usize, s: &Slot, name: &[u8], found: bool) -> Vec<u8> {
    let mut b = u32::from(max).to_le_bytes().to_vec();
    b.extend(1u32.to_le_bytes());
    b.extend((slot as u32).to_le_bytes());
    let state = if found {
        1
    } else if !s.name.is_empty() && matches!(s.kind, 2 | 5 | 7 | 9) {
        2
    } else {
        0
    };
    b.push(state);
    b.extend(u32::from(s.id).to_le_bytes());
    b.extend_from_slice(name);
    b.push(0);
    b
}

impl Server {
    /// `Client::XTargettingAvailable`: UF and later (RoF2 is the only client here) and `Character:EnableXTargetting`
    pub(crate) fn xtarget_available(&self) -> bool {
        self.rules.b("Character:EnableXTargetting")
    }
}

impl Server {
    pub(crate) fn mob_clean_name_bytes(&self, id: u16) -> Option<Vec<u8>> {
        // GetCleanName of any mob
        self.entity
            .mob_ref(id)
            .map(|m| crate::chat::clean_mob_name(&m.name))
    }

    /// Client::SendXTargetPacket for one slot (`mob` = the slot's mob when it is in the zone).
    pub(crate) fn send_xtarget_slot(&mut self, client: u16, slot: usize) {
        let Some(c) = self.entity.clients.get(&client) else {
            return;
        };
        if !self.xtarget_available() || slot >= HARDCAP {
            return;
        }
        let s = c.xt.slots[slot].clone();
        let max = c.xt.max;
        let live = (s.id != 0)
            .then(|| self.mob_clean_name_bytes(s.id))
            .flatten();
        let packet = slot_packet(
            max,
            slot,
            &s,
            live.as_deref().unwrap_or(&s.name),
            live.is_some(),
        );
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.queue_connected(OP_XTargetResponse, packet);
        }
    }

    /// Client::SendXTargetUpdates: every slot of `client` that is `dirty`, as one packet.
    fn send_xtarget_bulk(&mut self, client: u16, slots: &[usize]) {
        if slots.is_empty() {
            return;
        }
        let names: Vec<(usize, u16, Vec<u8>)> = {
            let Some(c) = self.entity.clients.get(&client) else {
                return;
            };
            slots
                .iter()
                .map(|&i| (i, c.xt.slots[i].id, c.xt.slots[i].name.clone()))
                .collect()
        };
        let Some(max) = self.entity.clients.get(&client).map(|c| c.xt.max) else {
            return;
        };
        let mut b = u32::from(max).to_le_bytes().to_vec();
        b.extend((names.len() as u32).to_le_bytes());
        for (i, id, name) in names {
            b.extend((i as u32).to_le_bytes());
            b.push(u8::from(id != 0));
            b.extend(u32::from(id).to_le_bytes());
            let live = (id != 0).then(|| self.mob_clean_name_bytes(id)).flatten();
            b.extend_from_slice(live.as_deref().unwrap_or(&name));
            b.push(0);
        }
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.queue_connected(OP_XTargetResponse, b);
        }
    }

    /// The client and those who share its haters: its raid (`Raid::UpdateRaidXTargets`), else its group.
    fn xtarget_members(&self, client: u16) -> Vec<u16> {
        let mut members = vec![client];
        if let Some(name) = self
            .entity
            .clients
            .get(&client)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
        {
            // a raid shares its haters (Raid::UpdateRaidXTargets), else the group does
            if let Some(r) = self.raids.by_member(&name) {
                members = r
                    .members
                    .iter()
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect();
            } else if let Some(g) = self.groups.get_group_by_client_name(&name) {
                members = g
                    .members
                    .iter()
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect();
            }
        }
        members
    }

    /// The mobs that hate `client` or somebody in its group, in the order the C++ would have added them
    /// (by entity id here).
    /// The C++ counts (`XTargetAutoHaters::increment_count`, `XTargetAutoHaters::decrement_count`,
    /// `XTargetAutoHaters::contains_mob`, `XTargetAutoHaters::merge` on joining a group or raid,
    /// `XTargetAutoHaters::demerge` on leaving) are worked out here from the live hate lists.
    /// (`EntityList::RefreshAutoXTargets`: rebuilt from the live hate lists each pass)
    pub(crate) fn xtarget_haters(&self, client: u16) -> Vec<u16> {
        let members = self.xtarget_members(client);
        // the order the C++ list has: by the first time one of us got on the mob's hate list
        let mut v: Vec<(u64, u16)> = self
            .entity
            .npcs
            .values()
            .filter(|n| !n.p_depop && n.current_hp > 0 && n.pet.is_none())
            .filter_map(|n| {
                members
                    .iter()
                    .filter_map(|m| n.combat.hate.seq_of(*m))
                    .min()
                    .map(|s| (s, n.id))
            })
            .collect();
        v.sort_unstable();
        v.into_iter().map(|(_, id)| id).collect()
    }

    /// Client::ProcessXTargetAutoHaters: drop auto slots whose mob no longer hates, close the gaps, fill the
    /// empty slots with new haters; the client hears about the slots that changed.
    pub(crate) fn process_xtarget_auto_haters(&mut self, client: u16) {
        // a mob that hates the client itself is one `Client::AddAutoXTarget` put in a slot, which writes no name
        // there; only the haters of the others in the group or raid bring theirs
        let haters: Vec<(u16, Option<Vec<u8>>)> = self
            .xtarget_haters(client)
            .into_iter()
            .map(|h| {
                let direct = self
                    .entity
                    .npcs
                    .get(&h)
                    .is_some_and(|n| n.combat.hate.seq_of(client).is_some());
                (h, self.mob_clean_name_bytes(h).filter(|_| !direct))
            })
            .collect();
        let enabled = self.xtarget_available();
        let Some(c) = self.entity.clients.get_mut(&client) else {
            return;
        };
        if !enabled {
            return;
        }
        let max = usize::from(c.xt.max);
        let auto_add = c.xt.auto_add;
        let mut dirty = vec![];
        let mut empty: std::collections::VecDeque<usize> = Default::default();
        for i in 0..max {
            if c.xt.slots[i].kind != kind::AUTO {
                continue;
            }
            // the name stays, and goes out with id 0
            if c.xt.slots[i].id != 0 && !haters.iter().any(|h| h.0 == c.xt.slots[i].id) {
                c.xt.slots[i].id = 0;
                dirty.push(i);
            }
            if c.xt.slots[i].id == 0 {
                empty.push_back(i);
                continue;
            }
            if let Some(e) = empty.pop_front() {
                // move up (the slots swap)
                let (a, b) = (c.xt.slots[i].clone(), c.xt.slots[e].clone());
                c.xt.slots[e] = a;
                c.xt.slots[i] = b;
                dirty.extend([i, e]);
                empty.push_back(i);
            }
        }
        if auto_add {
            for (h, name) in haters {
                if empty.is_empty() {
                    break;
                }
                let held = c.xt.has(h);
                if !held && let Some(slot) = empty.pop_front() {
                    c.xt.slots[slot].id = h;
                    if let Some(name) = name {
                        c.xt.slots[slot].name = name;
                    }
                    dirty.push(slot);
                }
            }
        }
        dirty.sort_unstable();
        dirty.dedup();
        self.send_xtarget_bulk(client, &dirty);
    }

    /// The C++ tells a client of a new hater as the hate entry is made (`Client::IncrementAggroCount`,
    /// `Client::AddAutoXTarget`); the zone works it out once a tick, so this comes before anything that takes
    /// an entry off again in the same tick (a charm, a memory blur, the death of either).
    pub(crate) fn announce_haters(&mut self) {
        self.sync_aggro();
        self.process_xtargets();
    }

    /// The once a second pass for every client, and on this tick for those a hate list changed for
    /// (`m_dirtyautohaters`).
    pub(crate) fn process_xtargets(&mut self) {
        for id in crate::hate_list::take_touched() {
            if !self.entity.clients.contains_key(&id) {
                continue;
            }
            for m in self.xtarget_members(id) {
                if let Some(c) = self.entity.clients.get_mut(&m) {
                    c.xt.timer.trigger();
                }
            }
        }
        let due: Vec<u16> = self
            .entity
            .clients
            .iter_mut()
            .filter_map(|(&id, c)| (c.in_zone() && c.xt.timer.check()).then_some(id))
            .collect();
        for id in due {
            self.process_xtarget_auto_haters(id);
        }
    }

    /// `Client::ClearXTargets` (Lua `Client:ClearXTargets`): every held slot lets go of its mob and is
    /// emptied (id and name), then sent (one bulk packet where the C++ sends one per slot).
    pub(crate) fn client_clear_xtargets(&mut self, cid: u16) {
        if !self.xtarget_available() {
            return;
        }
        let held: Vec<(usize, u16)> = match self.entity.clients.get(&cid) {
            Some(c) => c.xt.slots[..usize::from(c.xt.max)]
                .iter()
                .enumerate()
                .filter(|(_, s)| s.id != 0)
                .map(|(i, s)| (i, s.id))
                .collect(),
            None => return,
        };
        let slots: Vec<usize> = held.iter().map(|h| h.0).collect();
        if let Some(c) = self.entity.clients.get_mut(&cid) {
            // RemoveXTarget(m, false) of each mob, then the slot itself
            for &(_, mob) in &held {
                c.xt.forget(mob);
            }
            for &i in &slots {
                c.xt.slots[i].id = 0;
                c.xt.slots[i].name.clear();
            }
        }
        self.send_xtarget_bulk(cid, &slots);
    }

    /// Client::RemoveGroupXTargets (Mob::SetGrouped(false)): the group tank, group assist and
    /// puller slots are emptied and sent.
    pub(crate) fn remove_group_xtargets(&mut self, cid: u16) {
        if !self.xtarget_available() {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&cid) else {
            return;
        };
        let slots: Vec<usize> = (0..usize::from(c.xt.max).min(HARDCAP))
            .filter(|&i| {
                matches!(
                    c.xt.slots[i].kind,
                    kind::GROUP_TANK | kind::GROUP_ASSIST | kind::PULLER
                )
            })
            .collect();
        for &i in &slots {
            c.xt.slots[i].id = 0;
            c.xt.slots[i].name.clear();
        }
        for i in slots {
            self.send_xtarget_slot(cid, i);
        }
    }

    /// `Client::RemoveAutoXTargets` (client.cpp:7725) as `LeaveGroupXTargets` and `LeaveRaidXTargets` call it
    /// (client.cpp:7869, 7885): every Auto slot below MaxXTargets is emptied and sent, one packet each,
    /// whether it held anything or not.
    pub(crate) fn remove_auto_xtargets(&mut self, cid: u16) {
        if !self.xtarget_available() {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&cid) else {
            return;
        };
        let slots: Vec<usize> = (0..usize::from(c.xt.max).min(HARDCAP))
            .filter(|&i| c.xt.slots[i].kind == kind::AUTO)
            .collect();
        for &i in &slots {
            c.xt.slots[i].id = 0;
            c.xt.slots[i].name.clear();
        }
        for i in slots {
            self.send_xtarget_slot(cid, i);
        }
    }

    /// `Client::RemoveXTarget(mob)` (client.cpp:7572): a Current Target NPC slot that holds `mob` goes back to
    /// an empty Auto slot; the Auto slots wait for the next tick's pass, which sends its changes as one packet.
    pub(crate) fn client_remove_xtarget(&mut self, cid: u16, mob: u16) {
        let Some(c) = self.entity.clients.get_mut(&cid) else {
            return;
        };
        let mut held = vec![];
        for (i, s) in c.xt.slots.iter_mut().enumerate() {
            if s.kind == kind::CURRENT_TARGET_NPC && s.id == mob && mob != 0 {
                s.kind = kind::AUTO;
                s.id = 0;
                held.push(i);
            }
        }
        c.xt.timer.trigger();
        self.send_xtarget_bulk(cid, &held);
    }

    /// `Mob` left the zone (or the client): every XTarget slot that held it lets go (RemoveXTarget).
    pub(crate) fn xtarget_mob_removed(&mut self, mob: u16) {
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for cid in ids {
            let slots: Vec<usize> = {
                let Some(c) = self.entity.clients.get_mut(&cid) else {
                    continue;
                };
                let held: Vec<usize> =
                    c.xt.slots
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.id == mob && mob != 0)
                        .map(|(i, _)| i)
                        .collect();
                c.xt.forget(mob);
                held
            };
            self.send_xtarget_bulk(cid, &slots);
        }
    }

    /// EntityList::RefreshClientXTargets: a client that was in other clients' slots by name has a new id.
    pub(crate) fn xtarget_refresh_client(&mut self, who: u16) {
        let Some(name) = self.entity.clients.get(&who).map(|c| c.name.clone()) else {
            return;
        };
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        for cid in ids {
            let mut hit = vec![];
            if let Some(c) = self.entity.clients.get_mut(&cid) {
                for (i, s) in c.xt.slots.iter_mut().enumerate() {
                    if s.kind == kind::CURRENT_TARGET_PC && s.name.eq_ignore_ascii_case(&name) {
                        s.id = who;
                        hit.push(i);
                    }
                }
            }
            for i in hit {
                self.send_xtarget_slot(cid, i);
            }
        }
    }

    /// Handle_OP_XTargetRequest
    pub(crate) fn handle_xtarget_request(&mut self, id: u16, d: &[u8]) {
        // (no Character:EnableXTargetting test here: the C++ handler has none)
        if d.len() < 12 {
            return;
        }
        let w = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        if w(0) != 1 {
            return;
        }
        let (slot, ty) = (w(4) as usize, w(8));
        if slot >= HARDCAP {
            return;
        }
        let name: Vec<u8> = d[12..]
            .iter()
            .take_while(|&&b| b != 0)
            .copied()
            .take(64)
            .collect();
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.xt.slots[slot] = Slot {
            kind: ty,
            id: 0,
            name: vec![],
        };
        let mut send = true;
        match ty {
            kind::CURRENT_TARGET_PC => {
                let found = self.entity.by_name(&name);
                let shown = found
                    .and_then(|f| self.entity.clients.get(&f).map(|t| t.name.clone()))
                    .unwrap_or(name);
                let c = self.entity.clients.get_mut(&id).unwrap();
                c.xt.slots[slot].name = shown;
                c.xt.slots[slot].id = found.unwrap_or(0);
            }
            kind::CURRENT_TARGET_NPC => {
                let n = eq_db_repos::latin1_decode(&name).to_lowercase();
                let found = self
                    .entity
                    .npcs
                    .values()
                    .find(|m| {
                        eq_db_repos::latin1_decode(&m.name).to_lowercase() == n
                            || eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&m.name))
                                .to_lowercase()
                                == n
                    })
                    .map(|m| m.id);
                if let Some(f) = found {
                    self.entity.clients.get_mut(&id).unwrap().xt.slots[slot].id = f;
                } else {
                    // the C++ case has no break: an unknown name falls into TargetsTarget
                    send = false;
                    let tt = self.mob_target(id).and_then(|t| self.mob_target(t));
                    self.update_xtarget_type(id, kind::TARGETS_TARGET, tt, None);
                }
            }
            kind::TARGETS_TARGET => {
                send = false;
                let tt = self.mob_target(id).and_then(|t| self.mob_target(t));
                self.update_xtarget_type(id, kind::TARGETS_TARGET, tt, None);
            }
            kind::MY_PET => {
                let p = self.pet_of(id);
                self.entity.clients.get_mut(&id).unwrap().xt.slots[slot].id = p.unwrap_or(0);
                send = p.is_some();
            }
            kind::MY_PET_TARGET => {
                let t = self.pet_of(id).and_then(|p| self.mob_target(p));
                self.entity.clients.get_mut(&id).unwrap().xt.slots[slot].id = t.unwrap_or(0);
                send = t.is_some();
            }
            kind::GROUP_TANK | kind::GROUP_ASSIST | kind::PULLER => {
                // the role holder's name, and its id when it is in this zone
                let role = match ty {
                    kind::GROUP_TANK => crate::group_roles::Role::Tank,
                    kind::GROUP_ASSIST => crate::group_roles::Role::Assist,
                    _ => crate::group_roles::Role::Puller,
                };
                let holder = self
                    .group_id_of_client(id)
                    .and_then(|gid| self.group_roles(gid).map(|r| r.name(role).to_string()));
                send = holder.is_some();
                if let Some(h) = holder {
                    let found = self.entity.by_name(h.as_bytes());
                    let shown = found
                        .and_then(|f| self.entity.clients.get(&f).map(|t| t.name.clone()))
                        .unwrap_or_else(|| h.into_bytes());
                    let c = self.entity.clients.get_mut(&id).unwrap();
                    c.xt.slots[slot].name = shown;
                    c.xt.slots[slot].id = found.unwrap_or(0);
                }
            }
            kind::GROUP_TANK_TARGET | kind::PULLER_TARGET | kind::GROUP_ASSIST_TARGET => {
                // the group tells the client (the slot is filled by update_xtarget_type)
                send = false;
                if let Some(gid) = self.group_id_of_client(id) {
                    match ty {
                        kind::GROUP_ASSIST_TARGET => self.notify_assist_target(gid, id),
                        kind::GROUP_TANK_TARGET => {
                            self.notify_role_target(gid, id, crate::group_roles::Role::Tank)
                        }
                        _ => self.notify_role_target(gid, id, crate::group_roles::Role::Puller),
                    }
                }
            }
            kind::GROUP_MARK_TARGET1 | kind::GROUP_MARK_TARGET2 | kind::GROUP_MARK_TARGET3 => {
                send = false;
                if let Some(gid) = self.group_id_of_client(id) {
                    self.group_send_marked_to_member(gid, id, false);
                }
            }
            kind::RAID_ASSIST1..=kind::RAID_MARK_TARGET3 => {
                send = false;
                self.raid_xtarget_request(id, ty);
            }
            // empty and auto: the slot is just set (the C++ sends nothing)
            _ => send = false,
        }
        if send {
            self.send_xtarget_slot(id, slot);
        }
        // (an auto slot is filled by the xtarget timer, not here: the C++ case just breaks)
    }

    /// Handle_OP_XTargetAutoAddHaters
    pub(crate) fn handle_xtarget_auto_add(&mut self, id: u16, d: &[u8]) {
        if d.len() != 1 {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.xt.auto_add = d[0] != 0;
            c.xt.timer.trigger();
        }
    }

    /// Handle_OP_XTargetOpen
    pub(crate) fn handle_xtarget_open(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_XTargetOpenResponse, vec![]);
        }
    }

    /// Mob health to everyone who targets `mob` or holds it in an extended target slot (OP_MobHealth).
    pub(crate) fn queue_mob_health(&mut self, mob: u16, packet: &[u8]) {
        // QueueClientsByTarget with HoTT: whoever targets the mob, or targets what targets it
        let hott: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| {
                c.combat.target.and_then(|t| self.mob_target(t)) == Some(mob)
                    && c.combat.target != Some(mob)
            })
            .map(|(id, _)| *id)
            .collect();
        for (id, c) in self.entity.clients.iter_mut() {
            // never to the mob itself (`c != sender` in QueueClientsByTarget and QueueClientsByXTarget):
            // a client has its own HP from OP_HPUpdate, and a RoF2 client that also gets its percentage
            // draws its gauge from the one and its numbers from the other
            if *id == mob {
                continue;
            }
            if c.combat.target == Some(mob) || c.xt.has(mob) || hott.contains(id) {
                c.queue_connected(OP_MobHealth, packet.to_vec());
            }
        }
        self.queue_npc_health_aa(mob, packet);
        // `Mob::CreateHPPacket`: an NPC whose hit point percentage crossed the mark a script set (EVENT_HP) says so
        // whenever its health packet is made, a heal's too (the damage path calls it as well: the marks clear)
        if self.entity.npcs.contains_key(&mob) {
            self.npc_hp_events(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn fixture() -> (Server, u16, Vec<u16>) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Hater".to_vec();
        let id = s.entity.add_client(c);
        let mut npcs = vec![];
        for i in 0..7 {
            let t = NpcType {
                name: format!("Orc_{i}"),
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            };
            npcs.push(s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None)));
        }
        (s, id, npcs)
    }

    fn packets(s: &mut Server, id: u16) -> Vec<Vec<u8>> {
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_XTargetResponse)
            .map(|(_, d)| d)
            .collect()
    }

    /// A join or leave sets `m_dirtyautohaters` and `Client::Process` sends the window once on the next tick
    /// (client_process.cpp:684, `Client::ProcessXTargetAutoHaters`): two mobs that forget the client at once
    /// leave in one packet. A new hater shows on that tick too (the C++ sends it at once, `Client::AddAutoXTarget`,
    /// in the same bytes). Before, `Client::RemoveXTarget` sent one packet per mob and a new hater waited for the
    /// once a second pass.
    #[test]
    fn hate_changes_reach_the_window_on_the_next_tick_in_one_packet() {
        crate::timer::set_for_test(10_000);
        let (mut s, me, orcs) = fixture();
        for &o in &orcs[..2] {
            s.entity.npcs.get_mut(&o).unwrap().combat.hate.add(me, 5, 0);
        }
        s.process_xtargets();
        assert_eq!(packets(&mut s, me).len(), 1, "new haters show at once");
        for &o in &orcs[..2] {
            s.entity.npcs.get_mut(&o).unwrap().combat.hate.remove(me);
            s.client_remove_xtarget(me, o);
        }
        s.process_xtargets();
        let p = packets(&mut s, me);
        assert_eq!(p.len(), 1, "one packet");
        assert_eq!(u32::from_le_bytes(p[0][4..8].try_into().unwrap()), 2);
    }

    /// A charm puts the caster on the mob's list and wipes it in one cast: the C++ calls
    /// `Client::IncrementAggroCount` and `Client::AddAutoXTarget` as the entry is added
    /// (hate_list.cpp:250, attack.cpp:3185) and `HateList::WipeHateList` (hate_list.cpp:43) takes both back.
    /// Before, the passes of the next tick saw no change and the client was told nothing.
    #[test]
    fn a_hater_wiped_in_the_same_tick_is_still_announced() {
        use eq_rof2::{EmuOp, ops::OP_RestState};
        crate::timer::set_for_test(10_000);
        let (mut s, me, orcs) = fixture();
        s.process_xtargets();
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        s.entity
            .npcs
            .get_mut(&orcs[0])
            .unwrap()
            .combat
            .hate
            .add(me, 5, 0);
        s.npc_wipe_hate_list(orcs[0]);
        s.sync_aggro();
        s.process_xtargets();
        let p: Vec<(EmuOp, u8)> = s.entity.clients[&me]
            .outbox
            .iter()
            .filter(|(op, _)| [OP_RestState, OP_XTargetResponse].contains(op))
            // the rest state, or the state byte of the first slot sent
            .map(|(op, d)| (*op, d[if *op == OP_RestState { 0 } else { 12 }]))
            .collect();
        assert_eq!(p.len(), 4, "{p:?}");
        assert_eq!(p[0], (OP_RestState, 1));
        assert_eq!(p[1].0, OP_XTargetResponse);
        assert_eq!(p[2], (OP_RestState, 0));
        assert_eq!(p[3].0, OP_XTargetResponse);
    }

    /// A blow that kills before the hate pass: the C++ had already called `Client::AddAutoXTarget` as the entry was
    /// made (hate_list.cpp:250), for the NPC that dies and for the client that dies. Before, neither was told.
    #[tokio::test]
    async fn a_hater_is_announced_before_a_death_takes_it_off() {
        let hit = eq_formulas::combat::DamageHitInfo::default();
        for npc_dies in [true, false] {
            crate::timer::set_for_test(10_000);
            let (mut s, me, orcs) = fixture();
            s.process_xtargets();
            packets(&mut s, me);
            s.entity
                .npcs
                .get_mut(&orcs[0])
                .unwrap()
                .combat
                .hate
                .add(me, 5, 0);
            if npc_dies {
                s.npc_death(orcs[0], me, &hit, None, None).await;
            } else {
                s.client_melee_death(me, orcs[0], &hit, None, None).await;
            }
            assert!(!packets(&mut s, me).is_empty(), "npc dies: {npc_dies}");
        }
    }

    #[test]
    fn haters_fill_auto_slots_in_order_and_leave_when_they_stop_hating() {
        let (mut s, me, orcs) = fixture();
        // seven orcs hate me, five slots
        for &o in &orcs {
            s.entity.npcs.get_mut(&o).unwrap().combat.hate.add(me, 5, 0);
        }
        s.process_xtarget_auto_haters(me);
        let ids: Vec<u16> = s.entity.clients[&me].xt.slots[..5]
            .iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, orcs[..5]);
        assert_eq!(s.entity.clients[&me].xt.slots[5].id, 0);
        let p = packets(&mut s, me);
        assert_eq!(p.len(), 1, "one bulk packet");
        assert_eq!(
            u32::from_le_bytes(p[0][4..8].try_into().unwrap()),
            5,
            "five slots changed"
        );
        // the second orc loses interest: the others move up and a new hater takes the last slot
        s.entity
            .npcs
            .get_mut(&orcs[1])
            .unwrap()
            .combat
            .hate
            .remove(me);
        s.process_xtarget_auto_haters(me);
        let ids: Vec<u16> = s.entity.clients[&me].xt.slots[..5]
            .iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, vec![orcs[0], orcs[2], orcs[3], orcs[4], orcs[5]]);
        // turning auto add off stops new haters (the slots in use stay until they leave)
        s.handle_xtarget_auto_add(me, &[0]);
        s.entity
            .npcs
            .get_mut(&orcs[0])
            .unwrap()
            .combat
            .hate
            .remove(me);
        s.process_xtarget_auto_haters(me);
        assert!(
            s.entity.clients[&me].xt.slots[..5]
                .iter()
                .filter(|x| x.id != 0)
                .count()
                == 4
        );
    }

    /// A slot that empties sends the name it holds with id 0 (`Client::ProcessXTargetAutoHaters` and
    /// `Client::RemoveXTarget` set the id only). `Client::AddAutoXTarget` writes no name, so a mob that hates
    /// the client leaves none behind; a group member's hater does. Before, both left the name.
    #[test]
    fn an_emptied_auto_slot_keeps_only_a_name_it_was_given() {
        let (mut s, me, orcs) = fixture();
        let mut other = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        other.client_state = ClientState::Connected;
        other.conn_state = ConnState::ClientConnectFinished;
        other.name = b"Friend".to_vec();
        let other = s.entity.add_client(other);
        let mut group = crate::groups::Group::new(9, "Hater".into());
        group.add_member("Hater".into(), 1, false);
        group.add_member("Friend".into(), 2, false);
        s.groups.groups.insert(9, group);
        for (hated, kept) in [(me, false), (other, true)] {
            let orc = &mut s.entity.npcs.get_mut(&orcs[0]).unwrap().combat.hate;
            orc.add(hated, 5, 0);
            s.process_xtarget_auto_haters(me);
            let filled = packets(&mut s, me).remove(0);
            assert!(filled.len() > 18, "a name went out");
            s.entity
                .npcs
                .get_mut(&orcs[0])
                .unwrap()
                .combat
                .hate
                .remove(hated);
            s.process_xtarget_auto_haters(me);
            let emptied = packets(&mut s, me).remove(0);
            // max, count, slot, state, id, name
            assert_eq!(emptied[12..17], [0, 0, 0, 0, 0]);
            let name = if kept { &filled[17..] } else { &[0][..] };
            assert_eq!(&emptied[17..], name, "kept: {kept}");
        }
    }

    /// Client:ClearXTargets: every held slot empties and goes out in one bulk packet
    #[test]
    fn clear_xtargets_empties_every_held_slot() {
        let (mut s, me, orcs) = fixture();
        for &o in &orcs[..3] {
            s.entity.npcs.get_mut(&o).unwrap().combat.hate.add(me, 5, 0);
        }
        s.process_xtarget_auto_haters(me);
        packets(&mut s, me);
        s.client_clear_xtargets(me);
        assert!(s.entity.clients[&me].xt.slots.iter().all(|x| x.id == 0));
        let p = packets(&mut s, me);
        assert_eq!(p.len(), 1);
        assert_eq!(u32::from_le_bytes(p[0][4..8].try_into().unwrap()), 3);
        s.client_clear_xtargets(me);
        assert!(packets(&mut s, me).is_empty(), "nothing held: nothing sent");
    }

    #[test]
    fn manual_slots_follow_requests_and_a_removed_mob_leaves_every_slot() {
        let (mut s, me, orcs) = fixture();
        // slot 2: the NPC by its (unique) spawn name
        let mut req2 = 1u32.to_le_bytes().to_vec();
        req2.extend(2u32.to_le_bytes());
        req2.extend(kind::CURRENT_TARGET_NPC.to_le_bytes());
        req2.extend(s.entity.npcs[&orcs[3]].name.clone());
        req2.push(0);
        s.handle_xtarget_request(me, &req2);
        assert_eq!(s.entity.clients[&me].xt.slots[2].id, orcs[3]);
        assert!(s.entity.clients[&me].xt.has(orcs[3]));
        // its health goes to the slot's owner without targeting it
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        s.queue_mob_health(orcs[3], &[1, 2, 3]);
        assert!(
            s.entity.clients[&me]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_MobHealth)
        );
        // removing the mob empties the slot and tells the client
        packets(&mut s, me);
        s.remove_entity(orcs[3], Some(1));
        assert_eq!(s.entity.clients[&me].xt.slots[2].id, 0);
        assert_eq!(
            s.entity.clients[&me].xt.slots[2].kind,
            kind::AUTO,
            "an NPC slot becomes an auto slot"
        );
        assert_eq!(packets(&mut s, me).len(), 1);
    }

    #[test]
    fn a_player_slot_follows_the_name_when_the_player_rezones() {
        let (mut s, me, _) = fixture();
        let mut req = 1u32.to_le_bytes().to_vec();
        req.extend(0u32.to_le_bytes());
        req.extend(kind::CURRENT_TARGET_PC.to_le_bytes());
        req.extend(b"Friend\0");
        s.handle_xtarget_request(me, &req);
        assert_eq!(s.entity.clients[&me].xt.slots[0].id, 0, "not here yet");
        let mut f = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        f.name = b"Friend".to_vec();
        let fid = s.entity.add_client(f);
        s.xtarget_refresh_client(fid);
        assert_eq!(s.entity.clients[&me].xt.slots[0].id, fid);
    }

    #[test]
    fn auto_slots_fill_in_the_order_the_mobs_got_hate_not_by_id() {
        let (mut s, me, orcs) = fixture();
        // the third orc hates first, then the first
        s.entity
            .npcs
            .get_mut(&orcs[2])
            .unwrap()
            .combat
            .hate
            .add(me, 5, 0);
        s.entity
            .npcs
            .get_mut(&orcs[0])
            .unwrap()
            .combat
            .hate
            .add(me, 5, 0);
        s.process_xtarget_auto_haters(me);
        let ids: Vec<u16> = s.entity.clients[&me].xt.slots[..2]
            .iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, vec![orcs[2], orcs[0]]);
    }

    #[test]
    fn requests_for_empty_and_auto_send_nothing_and_an_unknown_npc_falls_into_targets_target() {
        let (mut s, me, orcs) = fixture();
        let req = |slot: u32, ty: u32, name: &str| {
            let mut b = 1u32.to_le_bytes().to_vec();
            b.extend(slot.to_le_bytes());
            b.extend(ty.to_le_bytes());
            b.extend(name.as_bytes());
            b.push(0);
            b
        };
        packets(&mut s, me);
        s.handle_xtarget_request(me, &req(3, kind::EMPTY, ""));
        s.handle_xtarget_request(me, &req(4, kind::AUTO, ""));
        assert!(packets(&mut s, me).is_empty());
        // I target orc 0, which targets orc 1: an unknown NPC name fills the TargetsTarget slots
        s.handle_xtarget_request(me, &req(2, kind::TARGETS_TARGET, ""));
        s.entity.clients.get_mut(&me).unwrap().combat.target = Some(orcs[0]);
        s.entity.npcs.get_mut(&orcs[0]).unwrap().combat.target = Some(orcs[1]);
        s.handle_xtarget_request(me, &req(1, kind::CURRENT_TARGET_NPC, "Nobody"));
        assert_eq!(s.entity.clients[&me].xt.slots[2].id, orcs[1]);
        assert_eq!(s.entity.clients[&me].xt.slots[1].id, 0);
    }

    /// A connecting client's `OP_XTargetRequest` and `OP_XTargetAutoAddHaters` are handled (ConnectingOpcodes), with no
    /// `Character:EnableXTargetting` test in the handler, and an auto slot just breaks: it is filled by the timer, not by the request.
    #[tokio::test(flavor = "current_thread")]
    async fn a_connecting_client_sets_its_slots_and_the_auto_add_flag() {
        use eq_rof2::ops::{OP_XTargetAutoAddHaters, OP_XTargetRequest};
        let (mut s, _me, orcs) = fixture();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connecting;
        c.name = b"Joiner".to_vec();
        let id = s.entity.add_client(c);
        s.entity
            .npcs
            .get_mut(&orcs[0])
            .unwrap()
            .combat
            .hate
            .add(id, 5, 0);
        let request = |slot: u32, ty: u32, name: &[u8]| {
            let mut d: Vec<u8> = [1u32, slot, ty]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            d.extend_from_slice(name);
            d.push(0);
            d
        };
        // a named NPC slot
        s.handle_packet(
            id,
            OP_XTargetRequest,
            &request(1, kind::CURRENT_TARGET_NPC, &s.entity.npcs[&orcs[3]].name),
        )
        .await;
        assert_eq!(s.entity.clients[&id].xt.slots[1].id, orcs[3]);
        // an auto slot is set and left empty, the hater is not put in it by the request
        s.handle_packet(id, OP_XTargetRequest, &request(2, kind::AUTO, b""))
            .await;
        assert_eq!(s.entity.clients[&id].xt.slots[2].kind, kind::AUTO);
        assert_eq!(s.entity.clients[&id].xt.slots[2].id, 0);
        // with the feature off the handler still sets the slot
        s.rules.set("Character:EnableXTargetting", "false");
        s.handle_packet(
            id,
            OP_XTargetRequest,
            &request(3, kind::CURRENT_TARGET_NPC, &s.entity.npcs[&orcs[4]].name),
        )
        .await;
        assert_eq!(s.entity.clients[&id].xt.slots[3].id, orcs[4]);
        s.handle_packet(id, OP_XTargetAutoAddHaters, &[0]).await;
        assert!(!s.entity.clients[&id].xt.auto_add);
        s.handle_packet(id, OP_XTargetAutoAddHaters, &[1]).await;
        assert!(s.entity.clients[&id].xt.auto_add);
    }
}
