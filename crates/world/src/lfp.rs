//! GroupLFPList (world/lfplist.cpp): groups looking for players.

use crate::ops;
use crate::pod::{bytes, cstr, read_padded, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::timer::Timer;
use crate::world::World;

const MAX_GROUP_MEMBERS: usize = 6;

#[derive(Clone, Copy)]
pub struct GroupLfp {
    pub leader_id: u32,
    pub match_filter: u8,
    pub from_level: u32,
    pub to_level: u32,
    pub classes: u32,
    pub comments: [i8; 64],
    pub members: [GroupLFPMemberEntry; MAX_GROUP_MEMBERS],
}

pub struct LfpList {
    pub groups: Vec<GroupLfp>,
    pub stale: Timer,
}

impl Default for LfpList {
    fn default() -> Self {
        LfpList {
            groups: vec![],
            stale: Timer::new(60000),
        }
    }
}

impl GroupLfp {
    fn new(leader: u32) -> Self {
        // GuildID is left uninitialised by the constructor; 0 here
        GroupLfp {
            leader_id: leader,
            match_filter: 0,
            from_level: 1,
            to_level: 100,
            classes: 0x01FFFE,
            comments: [0; 64],
            members: [zeroed(); MAX_GROUP_MEMBERS],
        }
    }
}

impl World {
    fn lfp_set_details(&self, g: &mut GroupLfp, u: &ServerLFPUpdate_Struct) {
        if u.Action != 255 {
            g.match_filter = u.MatchFilter;
            g.from_level = u.FromLevel;
            g.to_level = u.ToLevel;
            g.classes = u.Classes;
            crate::pod::set_cstr(&mut g.comments, &cstr(&u.Comments));
        }
        for (i, m) in g.members.iter_mut().enumerate() {
            let um = u.Members[i];
            crate::pod::set_cstr(&mut m.Name, &cstr(&um.Name));
            if um.Class != 0 && um.Level != 0 && um.Zone != 0 {
                m.Class = um.Class;
                m.Level = um.Level;
                m.Zone = um.Zone;
                m.GuildID = um.GuildID;
            } else if let Some(c) = self
                .find_character(&cstr(&m.Name))
                .and_then(|c| self.cle(c))
            {
                m.Class = c.class_ as u16;
                m.Level = c.level as u16;
                m.Zone = c.zone as u16;
                m.GuildID = c.guild_id as u16;
            } else {
                m.Class = 0;
                m.Level = 0;
                m.Zone = 0;
                m.GuildID = 0xFFFF;
            }
        }
    }

    pub fn lfp_update(&mut self, p: &[u8]) {
        if p.len() < 5 {
            return;
        }
        let u: ServerLFPUpdate_Struct = read_padded(p);
        if u.Action == 0 {
            if let Some(i) = self
                .lfp
                .groups
                .iter()
                .position(|g| g.leader_id == u.LeaderID)
            {
                self.lfp.groups.remove(i);
            }
            return;
        }
        let idx = self
            .lfp
            .groups
            .iter()
            .position(|g| g.leader_id == u.LeaderID);
        let mut g = idx.map_or_else(|| GroupLfp::new(u.LeaderID), |i| self.lfp.groups[i]);
        self.lfp_set_details(&mut g, &u);
        match idx {
            Some(i) => self.lfp.groups[i] = g,
            None => self.lfp.groups.push(g),
        }
    }

    /// GroupLFPList::Process (every 60 s): refresh members from the client list, drop empty groups
    pub fn lfp_process(&mut self) {
        if !self.lfp.stale.check() {
            return;
        }
        let mut groups = std::mem::take(&mut self.lfp.groups);
        groups.retain_mut(|g| {
            let mut count = 0;
            #[allow(clippy::needless_range_loop)] // i == 0 is the leader
            for i in 0..MAX_GROUP_MEMBERS {
                let name = cstr(&g.members[i].Name);
                if name.is_empty() {
                    continue;
                }
                match self.find_character(&name).and_then(|c| self.cle(c)) {
                    None => {
                        if i == 0 {
                            break;
                        }
                        g.members[i].Name[0] = 0;
                    }
                    Some(c) => {
                        if c.level > 0 {
                            g.members[i].Level = c.level as u16;
                        }
                        if c.class_ > 0 {
                            g.members[i].Class = c.class_ as u16;
                        }
                        if c.zone > 0 {
                            g.members[i].Zone = c.zone as u16;
                        }
                        count += 1;
                    }
                }
            }
            count != 0
        });
        self.lfp.groups = groups;
    }

    /// ServerOP_LFPMatches -> SendLFPMatches
    pub fn lfp_matches(&mut self, p: &[u8]) {
        if p.len() < size::<ServerLFPMatchesRequest_Struct>() {
            return;
        }
        let r: ServerLFPMatchesRequest_Struct = read_padded(p);
        let ok = |g: &GroupLfp| {
            let lvl = g.members[0].Level;
            if lvl < r.FromLevel as u16 || lvl > r.ToLevel as u16 {
                return false;
            }
            if g.match_filter != 0 {
                let bit = 1u32.checked_shl(r.QuerierClass as u32).unwrap_or(0);
                if bit & g.classes == 0 {
                    return false;
                }
                let q = r.QuerierLevel as u32;
                if !(q >= g.from_level && q <= g.to_level) {
                    return false;
                }
            }
            true
        };
        let mut b = r.FromID.to_le_bytes().to_vec();
        for g in self.lfp.groups.iter().filter(|g| ok(g)) {
            let mut e: ServerLFPMatchesResponse_Struct = zeroed();
            e.FromLevel = g.from_level;
            e.ToLevel = g.to_level;
            e.Classes = g.classes;
            // memcpy(Members, ..., 64 * MAX_GROUP_MEMBERS): only 384 of the 432 bytes (kept)
            let src: Vec<u8> = g.members.iter().flat_map(|m| bytes(m).to_vec()).collect();
            let mut out = to_vec(&e);
            out[12..12 + 64 * MAX_GROUP_MEMBERS].copy_from_slice(&src[..64 * MAX_GROUP_MEMBERS]);
            let mut e: ServerLFPMatchesResponse_Struct = read_padded(&out);
            crate::pod::set_cstr(&mut e.Comments, &cstr(&g.comments));
            b.extend(to_vec(&e));
        }
        let from = cstr(&r.FromName);
        if let Some(c) = self.find_character(&from) {
            if let Some(s) = self.cle(c).and_then(|c| c.server) {
                self.zone_send(s, ops::LFPMatches, &b);
            }
        } else if let Some(z) = self.find_zone_by_name(&from) {
            self.zone_send(z, ops::LFPMatches, &b);
        }
    }
}
