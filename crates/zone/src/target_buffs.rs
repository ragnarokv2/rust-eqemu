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

#[cfg(test)]
mod tests {
    use eq_rof2::ops::{OP_BuffCreate, OP_TargetBuffs};

    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// `Mob::MakeBuffsPacket()` (`for_target` defaults to true) builds what `AddBuff` and `SendBuffsToClient` send to
    /// the clients that target a mob: an OP_TargetBuffs of type 5 for a client and 7 for an NPC, the song slots of a
    /// client left out (`GetMaxBuffSlots`); `MakeBuffsPacket(false)` is the OP_BuffCreate of the client's own window.
    /// Before, the zone sent the own-window OP_BuffCreate (type 0, every slot) to the targeting clients.
    #[test]
    fn the_target_window_gets_op_target_buffs_with_the_target_type() {
        let (mut s, c, npc) = zone_fixture();
        let sp = spell(990, 1, 100, 100, false);
        s.spells.insert_for_test(sp.clone());
        let row = |slot_spell| eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: slot_spell,
            ticsremaining: 10,
            caster_level: 10,
            ..Default::default()
        };
        // a long buff (slot 0) and a song in a song slot (42 is the first of them)
        s.add_spell_buff(
            c,
            &sp,
            Buff {
                row: row(990),
                caster: c,
            },
        )
        .unwrap();
        let slots = &mut s.entity.clients.get_mut(&c).unwrap().buffs.slots;
        slots.resize(43, None);
        slots[42] = Some(Buff {
            row: row(990),
            caster: c,
        });
        let header =
            |b: &[u8]| eq_rof2::pod::read::<eq_rof2::structs::emu::BuffIcon_Struct>(b).unwrap();
        let own = header(&s.make_buffs_packet(c, false).unwrap());
        let target = header(&s.make_buffs_packet(c, true).unwrap());
        assert_eq!((own.r#type, own.count), (0, 2));
        assert_eq!((target.r#type, target.count), (5, 1), "no song slot");
        let sp_npc = s.add_spell_buff(
            npc,
            &sp,
            Buff {
                row: row(990),
                caster: c,
            },
        );
        assert!(sp_npc.is_some());
        assert_eq!(header(&s.make_buffs_packet(npc, true).unwrap()).r#type, 7);
        // the client that targets itself is told once, as a target window update
        let me = s.entity.clients.get_mut(&c).unwrap();
        me.combat.target = Some(c);
        me.outbox.clear();
        s.queue_buffs_to_targeters(c);
        let ops: Vec<_> = s.entity.clients[&c]
            .outbox
            .iter()
            .map(|(o, _)| *o)
            .collect();
        assert_eq!(ops, vec![OP_TargetBuffs]);
        assert!(!ops.contains(&OP_BuffCreate));
    }
}
