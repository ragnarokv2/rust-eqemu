//! The buffs of a target in the target window (Client::Handle_OP_TargetMouse, Mob::SendBuffsToClient,
//! Mob::AddBuff's `QueueClientsByTarget`, EntityList::QueueClientsByTarget).
//!
//! A client sees the buffs of its target when the target is itself, a player or a pet of a player who is
//! not in PVP, or (for an NPC) when the client's group or raid has the Inspect Buffs leadership ability,
//! or the client is a GM, or `Spells:AlwaysSendTargetsBuffs` is on.
//!
//! Not ported: bots and mercenaries (no pets of theirs), and the SoD+ client mask (RoF2 only).

use eq_rof2::ops::OP_TargetBuffs;

use crate::Server;
use crate::leadership::GROUP_AA_INSPECT_BUFFS;

/// `SEE_BUFFS_FLAG` entity variable of a GM
pub(crate) const SEE_BUFFS_MESSAGE: &str =
    "Your GM flag allows you to always see your targets' buffs.";

impl Server {
    /// `Client::pvp` of a player (`Mob::GetPVP`)
    fn mob_pvp(&self, id: u16) -> bool {
        self.entity.clients.get(&id).is_some_and(|c| c.pp.pvp != 0)
    }

    /// Whether the buffs of `mob` go to everyone who targets it: a player or a pet of a player, neither in PVP
    /// (the test of `Mob::AddBuff`).
    fn buffs_are_public(&self, mob: u16) -> bool {
        if self.entity.clients.contains_key(&mob) {
            return !self.mob_pvp(mob);
        }
        self.pet_owner_of(mob)
            .is_some_and(|o| self.entity.clients.contains_key(&o) && !self.mob_pvp(o))
    }

    /// Handle_OP_TargetMouse after SetTarget: the target's buffs to the client when it may see them.
    pub(crate) fn send_target_buffs(&mut self, id: u16, nt: u16) {
        let is_npc = self.entity.npcs.contains_key(&nt);
        // rank 1 of the group or raid ability shows the buffs of an NPC
        let inspect = is_npc && self.group_leadership_rank(id, GROUP_AA_INSPECT_BUFFS) > 0;
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0);
        let show = gm
            || self.rules.b("Spells:AlwaysSendTargetsBuffs")
            || nt == id
            || inspect
            || self.buffs_are_public(nt);
        if show && (self.entity.clients.contains_key(&nt) || is_npc) {
            self.send_mob_buffs_to(nt, id);
        }
    }

    /// Mob::AddBuff / BuffFadeBySlot: the buff list of `mob` to every client that targets it and may see it
    /// (`QueueClientsByTarget`), and to the mob itself when it targets itself.
    pub(crate) fn queue_buffs_to_targeters(&mut self, mob: u16) {
        let Some(packet) = self.make_buffs_packet(mob, true) else {
            return;
        };
        let public = self.buffs_are_public(mob);
        let is_npc = self.entity.npcs.contains_key(&mob);
        let always = self.rules.b("Spells:AlwaysSendTargetsBuffs");
        let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        let mut sends: Vec<u16> = Vec::new();
        let mut gm_notice: Vec<u16> = Vec::new();
        for cid in ids {
            let Some(c) = self.entity.clients.get(&cid) else {
                continue;
            };
            if c.combat.target != Some(mob) || cid == mob {
                continue;
            }
            // the first block of AddBuff: everyone who targets a public mob
            if public {
                sends.push(cid);
            }
            // the NPC block: only those who may inspect (GM, the rule, the leadership ability)
            if is_npc {
                let gm = c.pp.gm != 0;
                if gm || always {
                    if gm && !c.see_buffs_flag {
                        gm_notice.push(cid);
                    }
                    sends.push(cid);
                } else if self.group_leadership_rank(cid, GROUP_AA_INSPECT_BUFFS) > 0 {
                    sends.push(cid);
                }
            }
        }
        for cid in gm_notice {
            if let Some(c) = self.cl(cid) {
                c.see_buffs_flag = true;
                c.message(crate::worldserver::chat::WHITE, SEE_BUFFS_MESSAGE);
            }
        }
        for cid in sends {
            if let Some(c) = self.cl(cid) {
                c.queue(OP_TargetBuffs, packet.clone());
            }
        }
        // IsClient() && GetTarget() == this
        if public
            && self.entity.clients.contains_key(&mob)
            && self.entity.clients[&mob].combat.target == Some(mob)
            && let Some(c) = self.cl(mob)
        {
            c.queue(OP_TargetBuffs, packet);
        }
    }
}
