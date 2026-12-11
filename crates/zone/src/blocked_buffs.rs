//! Blocked buffs (zone/client_packet.cpp `Handle_OP_BlockedBuffs`, `Handle_OP_ClearBlockedBuffs`,
//! `Handle_OP_RemoveBlockedBuffs`): the lists of beneficial spells a client does not want landed
//! on it (and, separately, on its pet). `Spells:EnableBlockedBuffs` turns the lists on; a blocked
//! spell is dropped in `land_spell_with`.

use std::collections::BTreeSet;

use eq_rof2::ops::*;
use eq_rof2::pod;
use eq_rof2::structs::emu::BlockedBuffs_Struct;

use crate::Server;

/// BLOCKED_BUFF_COUNT of the emu struct
const BLOCKED_BUFF_COUNT: usize = 20;

fn packet(pet: u8, initialise: u8, flags: u16, spells: &BTreeSet<u32>) -> BlockedBuffs_Struct {
    let mut p: BlockedBuffs_Struct = pod::zeroed();
    let mut ids = [-1; BLOCKED_BUFF_COUNT];
    for (slot, spell) in ids.iter_mut().zip(spells) {
        *slot = *spell as i32;
    }
    p.SpellID = ids;
    p.Count = spells.len() as u32;
    p.Pet = pet;
    p.Initialise = initialise;
    p.Flags = flags;
    p
}

impl Server {
    /// Whether a blocked list holds the spell for this target: a client or a bot (`IsBlockedBuff`), or the pet
    /// of one (the owner's `IsBlockedPetBuff`). A client's lists need `Spells:EnableBlockedBuffs`, a bot's
    /// `Bots:AllowBotBlockedBuffs` (SpellOnTarget, spells.cpp:4043).
    pub(crate) fn is_blocked_buff(&mut self, target: u16, spell_id: u16) -> bool {
        let spell = u32::from(spell_id);
        let clients_on = self.rules.b("Spells:EnableBlockedBuffs");
        let bots_on = self.rules.b("Bots:AllowBotBlockedBuffs");
        if let Some(c) = self.entity.clients.get(&target) {
            return clients_on && c.blocked_buffs.contains(&spell);
        }
        let is_bot = |s: &Self, id: u16| s.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        if is_bot(self, target) {
            return bots_on && self.bot_is_blocked_buff(target, i32::from(spell_id), false);
        }
        let Some(owner) = self
            .entity
            .npcs
            .get(&target)
            .and_then(|n| n.pet.as_ref())
            .map(|p| p.owner)
        else {
            return false;
        };
        if let Some(o) = self.entity.clients.get(&owner) {
            return clients_on && o.pet_blocked_buffs.contains(&spell);
        }
        is_bot(self, owner) && bots_on && self.bot_is_blocked_buff(owner, i32::from(spell_id), true)
    }

    /// A spell a list may hold: a valid, beneficial one that is not `no_block`
    fn blockable(&self, spell: i32) -> bool {
        u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s))
            .is_some_and(|e| e.is_beneficial() && !e.no_block)
    }

    /// Handle_OP_BlockedBuffs: the client sets (`Initialise`) or adds to a list; the answer is the
    /// list as the server holds it
    pub(crate) fn handle_blocked_buffs(&mut self, id: u16, d: &[u8]) {
        if !self.rules.b("Spells:EnableBlockedBuffs") {
            return;
        }
        let Ok(bbs) = pod::read::<BlockedBuffs_Struct>(d) else {
            return;
        };
        if d.len() != size_of::<BlockedBuffs_Struct>() {
            return;
        }
        let ids = bbs.SpellID;
        let (pet, init, count) = (bbs.Pet, bbs.Initialise, bbs.Count);
        let accepted: Vec<u32> = ids
            .iter()
            .filter(|&&s| self.blockable(s))
            .map(|&s| s as u32)
            .collect();
        let Some(c) = self.cl(id) else { return };
        let list = if pet != 0 {
            &mut c.pet_blocked_buffs
        } else {
            &mut c.blocked_buffs
        };
        if init == 1 {
            list.clear();
            list.extend(accepted);
            let p = packet(pet, 1, 0x54, list);
            c.queue(OP_BlockedBuffs, pod::bytes(&p).to_vec());
        } else if init == 0 && count > 0 {
            for s in accepted {
                if list.len() < BLOCKED_BUFF_COUNT {
                    list.insert(s);
                }
            }
            let p = packet(pet, 0, 0x54, list);
            c.queue(OP_BlockedBuffs, pod::bytes(&p).to_vec());
        }
    }

    /// Handle_OP_ClearBlockedBuffs: one byte (is it the pet list), echoed back
    pub(crate) fn handle_clear_blocked_buffs(&mut self, id: u16, d: &[u8]) {
        if !self.rules.b("Spells:EnableBlockedBuffs") || d.len() != 1 {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if d[0] != 0 {
            c.pet_blocked_buffs.clear();
        } else {
            c.blocked_buffs.clear();
        }
        c.queue(OP_ClearBlockedBuffs, d.to_vec());
    }

    /// Handle_OP_RemoveBlockedBuffs: the listed spells leave the list; the answer names those that did
    pub(crate) fn handle_remove_blocked_buffs(&mut self, id: u16, d: &[u8]) {
        if !self.rules.b("Spells:EnableBlockedBuffs") {
            return;
        }
        let Ok(bbs) = pod::read::<BlockedBuffs_Struct>(d) else {
            return;
        };
        if d.len() != size_of::<BlockedBuffs_Struct>() {
            return;
        }
        let ids = bbs.SpellID;
        let (pet, count) = (bbs.Pet, bbs.Count as usize);
        if count == 0 {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let list = if pet != 0 {
            &mut c.pet_blocked_buffs
        } else {
            &mut c.blocked_buffs
        };
        let removed: BTreeSet<u32> = ids
            .iter()
            .take(count.min(BLOCKED_BUFF_COUNT))
            .filter_map(|&s| u32::try_from(s).ok())
            .filter(|s| list.remove(s))
            .collect();
        let mut p = packet(pet, 0, 0x5a, &removed);
        // the answer pads with 0, not -1
        let mut ids = p.SpellID;
        for slot in ids.iter_mut().skip(removed.len()) {
            *slot = 0;
        }
        p.SpellID = ids;
        c.queue(OP_RemoveBlockedBuffs, pod::bytes(&p).to_vec());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Client;

    fn request(spells: &[i32], count: u32, pet: u8, init: u8) -> Vec<u8> {
        let mut p: BlockedBuffs_Struct = pod::zeroed();
        let mut ids = [-1; BLOCKED_BUFF_COUNT];
        ids[..spells.len()].copy_from_slice(spells);
        p.SpellID = ids;
        (p.Count, p.Pet, p.Initialise) = (count, pet, init);
        pod::bytes(&p).to_vec()
    }

    fn setup() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        // 100 and 101 are beneficial, 102 is detrimental, 103 cannot be blocked
        for (spell, good, no_block) in [
            (100, 1, false),
            (101, 1, false),
            (102, 0, false),
            (103, 1, true),
        ] {
            let mut e = crate::spell_data::SpellData::from_row(
                eq_db_repos::tables::spells_new::SpellsNew::default(),
                spell,
            );
            e.formula.good_effect = good;
            e.formula.valid = true;
            e.no_block = no_block;
            s.spells.insert_for_test(e);
        }
        (s, id)
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<BlockedBuffs_Struct> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .map(|(_, d)| pod::read(d).unwrap())
            .collect()
    }

    #[test]
    fn beneficial_follows_the_cpp_exceptions() {
        let spell = |good: i8, target: i32, effect: i32| {
            let mut e = crate::spell_data::SpellData::from_row(
                eq_db_repos::tables::spells_new::SpellsNew::default(),
                1,
            );
            e.formula.good_effect = good;
            e.formula.target_type = target;
            e.formula.effect_id = [254; 12];
            e.formula.effect_id[0] = effect;
            e
        };
        assert!(spell(1, 6, 1).is_beneficial());
        // a Cancel Magic on a target is not, on self it is
        assert!(!spell(1, 5, 27).is_beneficial());
        assert!(spell(1, 6, 27).is_beneficial());
        // a detrimental spell is not, a group spell is whatever its good effect says
        assert!(!spell(0, 5, 1).is_beneficial());
        assert!(spell(0, 41, 1).is_beneficial());
        // Calm (affect index 12) of a magic spell on a target
        let mut calm = spell(1, 5, 1);
        calm.affect_index = 12;
        calm.formula.resist_type = 1;
        assert!(!calm.is_beneficial());
    }

    #[test]
    fn the_list_is_set_added_to_and_cleared_and_the_answer_is_the_list() {
        let (mut s, id) = setup();
        // set: only valid, beneficial, blockable spells are kept
        s.handle_blocked_buffs(id, &request(&[101, 100, 102, 103, 999], 5, 0, 1));
        let c = &s.entity.clients[&id];
        assert_eq!(
            c.blocked_buffs.iter().copied().collect::<Vec<_>>(),
            vec![100, 101]
        );
        let a = sent(&mut s, id, OP_BlockedBuffs);
        assert_eq!(
            (a[0].Count, a[0].Pet, a[0].Initialise, a[0].Flags),
            (2, 0, 1, 0x54)
        );
        assert_eq!({ a[0].SpellID }[..3], [100, 101, -1]);
        // add (not initialise, count > 0) to the pet list
        s.handle_blocked_buffs(id, &request(&[101], 1, 1, 0));
        assert_eq!(s.entity.clients[&id].pet_blocked_buffs.len(), 1);
        assert_eq!(s.entity.clients[&id].blocked_buffs.len(), 2);
        // remove: the answer names the ones that were in the list
        s.handle_remove_blocked_buffs(id, &request(&[100, 555], 2, 0, 0));
        let r = sent(&mut s, id, OP_RemoveBlockedBuffs);
        assert_eq!((r[0].Count, r[0].Flags), (1, 0x5a));
        assert_eq!({ r[0].SpellID }[..2], [100, 0]);
        assert_eq!(s.entity.clients[&id].blocked_buffs.len(), 1);
        // clear
        s.handle_clear_blocked_buffs(id, &[0]);
        assert!(s.entity.clients[&id].blocked_buffs.is_empty());
        assert!(!s.entity.clients[&id].pet_blocked_buffs.is_empty());
        // a blocked spell is refused for the client, and the rule switches the lists off
        s.handle_blocked_buffs(id, &request(&[100], 1, 0, 1));
        assert!(s.is_blocked_buff(id, 100));
        assert!(!s.is_blocked_buff(id, 101));
        s.rules.set("Spells:EnableBlockedBuffs", "false");
        assert!(!s.is_blocked_buff(id, 100));
    }
}
