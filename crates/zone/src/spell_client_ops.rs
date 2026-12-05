//! The spell and buff opcodes a client sends: client_packet.cpp `Handle_OP_Buff` (click off a buff),
//! `OP_BuffRemoveRequest` (click off a buff of the player or the pet), `OP_SwapSpell`, `OP_DeleteSpell`,
//! `OP_LoadSpellSet` and `OP_TestBuff` - upstream 1d9cb5c.
//!
//! The spell book rows are written with `save_spells` (the whole book) instead of one row per change.

use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_rof2::ops::*;

use crate::buffs::Buff;

use crate::spell_book::SPELL_GEM_COUNT;
use crate::zonedb::SPELLBOOK_SIZE;
use crate::{Server, log};

/// `SPELLBOOK_UNKNOWN`
const SPELLBOOK_UNKNOWN: u32 = 0xFFFF_FFFF;
/// SE_BindSight
const BIND_SIGHT: i32 = 73;

impl Server {
    /// `Mob::ApplySpellBuff`: `spell` as a buff on `target` with `duration` tics left, with no cast
    /// (a fork's permanent or timed buffs); a buff of the spell already there only gets the new
    /// duration. False when the target or spell is unknown or the buff does not stack.
    pub fn apply_spell_buff(&mut self, target: u16, spell: u16, duration: i32) -> bool {
        let Some(entry) = self.spells.get(spell).cloned() else {
            return false;
        };
        let Some(mob) = self.spell_mob(target) else {
            return false;
        };
        if let Some(b) = self.buffs_mut(target).and_then(|b| {
            b.slots
                .iter_mut()
                .flatten()
                .find(|b| b.row.spell_id == spell)
        }) {
            b.row.ticsremaining = duration;
            self.send_buffs_to_own_client(target);
            return true;
        }
        let buff = Buff {
            row: CharacterBuffs {
                spell_id: spell,
                caster_level: mob.level,
                ticsremaining: duration,
                persistent: u8::from(entry.persist_death),
                ..Default::default()
            },
            caster: 0,
        };
        self.add_spell_buff(target, &entry, buff).is_some()
    }

    /// (Mob::BuffFadeBySpellID)
    /// `BuffFadeBySpellID`: every buff of the spell goes
    pub fn buff_fade_by_spell_id(&mut self, id: u16, spell: u32) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let slots: Vec<usize> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.as_ref()
                    .is_some_and(|b| u32::from(b.row.spell_id) == spell)
            })
            .map(|(i, _)| i)
            .collect();
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// `Handle_OP_Buff`: SpellBuffPacket_Struct {entityid, buff {.., spellid at 8, ..}, slotid, bufffade}.
    /// A detrimental spell (or 0xFFFF) is only echoed; a beneficial one is cancelled.
    pub(crate) fn handle_buff(&mut self, id: u16, d: &[u8]) {
        if d.len() != 48 {
            log!(
                Error,
                "Size mismatch in OP_Buff. expected [48] got [{}]",
                d.len()
            );
            return;
        }
        let spid = u32::from_le_bytes([d[8], d[9], d[10], d[11]]);
        let detrimental = spid == 0xFFFF
            || self
                .spells
                .get(u16::try_from(spid).unwrap_or(0))
                .is_some_and(|s| s.formula.good_effect == 0);
        if detrimental {
            if let Some(c) = self.cl(id) {
                c.queue(OP_Buff, d.to_vec());
            }
        } else {
            self.buff_fade_by_spell_id(id, spid);
        }
    }

    /// `Handle_OP_BuffRemoveRequest`: BuffRemoveRequest_Struct {SlotID, EntityID}. The player's own buffs and
    /// the pet's (a GM may name anybody); only beneficial buffs (and bind sight) come off, a GM takes any.
    pub(crate) fn handle_buff_remove_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let slot = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize;
        let entity = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let Some(gm) = self.entity.clients.get(&id).map(|c| c.get_gm()) else {
            return;
        };
        let Ok(entity) = u16::try_from(entity) else {
            return;
        };
        let is_pet = self
            .entity
            .npcs
            .get(&entity)
            .and_then(|n| n.pet.as_ref())
            .is_some_and(|p| p.owner == id);
        if entity != id && !is_pet && !(gm && self.entity.mob_ref(entity).is_some()) {
            return;
        }
        let Some(m) = self.entity.mob_ref(entity) else {
            return;
        };
        if slot > m.buffs.slots.len() {
            return;
        }
        // Mob::GetSpellIDFromSlot
        let Some(spell) = m
            .buffs
            .slots
            .get(slot)
            .and_then(|b| b.as_ref())
            .map(|b| b.row.spell_id)
        else {
            return;
        };
        let removable = self
            .spells
            .get(spell)
            .is_some_and(|s| s.is_beneficial() || s.formula.effect_id.contains(&BIND_SIGHT));
        if gm || removable {
            self.fade_spell_buff(entity, slot);
        }
    }

    /// `Handle_OP_SwapSpell`: SwapSpell_Struct {from_slot, to_slot}; two book slots trade places.
    pub(crate) async fn handle_swap_spell(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let from = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize;
        let to = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) as usize;
        if from >= SPELLBOOK_SIZE || to >= SPELLBOOK_SIZE {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let moved = c.pp.spell_book[from];
        // the C++ keeps its int: an empty (-1) source swaps nothing
        if moved == SPELLBOOK_UNKNOWN {
            return;
        }
        c.pp.spell_book[from] = c.pp.spell_book[to];
        c.pp.spell_book[to] = moved;
        c.queue(OP_SwapSpell, d.to_vec());
        self.save_spells(id).await;
    }

    /// `Handle_OP_DeleteSpell`: DeleteSpell_Struct {i16 spell_slot, .., u8 success at 4}; the answer
    /// carries whether there was a spell to delete.
    pub(crate) async fn handle_delete_spell(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let slot = i16::from_le_bytes([d[0], d[1]]);
        let Ok(slot) = usize::try_from(slot) else {
            return;
        };
        if slot >= SPELLBOOK_SIZE {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut reply = d.to_vec();
        let mut unscribed = None;
        if c.pp.spell_book[slot] != SPELLBOOK_UNKNOWN {
            unscribed = Some(c.pp.spell_book[slot]);
            c.pp.spell_book[slot] = SPELLBOOK_UNKNOWN;
            reply[4] = 1;
        } else {
            reply[4] = 0;
        }
        c.queue(OP_DeleteSpell, reply.clone());
        if let Some(spell) = unscribed {
            // EVENT_UNSCRIBE_SPELL: "slot spell_id" (what the slot held)
            self.quest_event_player(
                crate::quest::Event::UnscribeSpell,
                id,
                &format!("{slot} {spell}"),
            );
        }
        if reply[4] == 1 {
            self.save_spells(id).await;
        }
    }

    /// `Handle_OP_LoadSpellSet`: LoadSpellSet_Struct {spell[12], unknown}: the gems named (not
    /// 0xFFFFFFFF) are cleared.
    pub(crate) async fn handle_load_spell_set(&mut self, id: u16, d: &[u8]) {
        if d.len() != 52 {
            return;
        }
        for i in 0..SPELL_GEM_COUNT {
            let v = u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
            if v != 0xFFFF_FFFF {
                self.client_unmem_spell(id, i).await;
            }
        }
    }

    /// `Handle_OP_TestBuff`: the quest event, when the rule allows it
    pub(crate) fn handle_test_buff(&mut self, id: u16) {
        if self.rules.b("Character:EnableTestBuff") {
            self.quest_event_player(crate::quest::Event::TestBuff, id, "");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::buffs::Buff;
    use crate::client::Client;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::spell_data::SpellData;

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        c.class_ = 2;
        c.level = 30;
        let id = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        (s, id, npc)
    }

    /// A buff spell that is good (`good`) or bad in slot `slot` of `mob`.
    fn buff(s: &mut Server, mob: u16, slot: usize, spell: u16, good: bool) {
        let mut d = SpellData::from_row(SpellsNew::default(), spell);
        d.formula.good_effect = i8::from(good);
        d.formula.target_type = 5;
        s.spells.insert_for_test(d);
        let b = s.buffs_mut(mob).unwrap();
        if b.slots.len() <= slot {
            b.slots.resize_with(slot + 1, || None);
        }
        b.slots[slot] = Some(Buff {
            row: CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    }

    fn buff_gone(s: &mut Server, mob: u16, slot: usize) -> bool {
        s.buffs_mut(mob).unwrap().slots[slot].is_none()
    }

    fn le(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn click_off(spell: u32) -> Vec<u8> {
        let mut d = vec![0u8; 48];
        d[8..12].copy_from_slice(&spell.to_le_bytes());
        d
    }

    /// `apply_spell_buff` adds the buff, and a second call only refreshes its duration
    #[test]
    fn apply_spell_buff_adds_then_refreshes() {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.class_ = 2;
        c.level = 30;
        let id = s.entity.add_client(c);
        let mut d = SpellData::from_row(SpellsNew::default(), 700);
        d.formula.good_effect = 1;
        d.formula.target_type = 5;
        s.spells.insert_for_test(d);
        assert!(!s.apply_spell_buff(id, 701, 10));
        assert!(s.apply_spell_buff(id, 700, 10));
        assert!(s.apply_spell_buff(id, 700, 99));
        let b = s.buffs_mut(id).unwrap();
        let held: Vec<_> = b.slots.iter().flatten().collect();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].row.ticsremaining, 99);
        s.buff_fade_by_spell_id(id, 700);
        assert!(s.buffs_mut(id).unwrap().slots.iter().all(Option::is_none));
    }

    /// A good buff clicked off goes; a bad one is only echoed, and so is 0xFFFF.
    #[test]
    fn clicking_off_a_buff_removes_the_good_ones() {
        let (mut s, id, _npc) = world();
        buff(&mut s, id, 0, 100, true);
        buff(&mut s, id, 1, 101, false);
        s.handle_buff(id, &click_off(101));
        s.handle_buff(id, &click_off(0xFFFF));
        assert!(!buff_gone(&mut s, id, 1));
        let echoed = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Buff)
            .count();
        assert_eq!(echoed, 2);
        s.handle_buff(id, &click_off(100));
        assert!(buff_gone(&mut s, id, 0));
        // a wrong size is dropped
        s.handle_buff(id, &[0u8; 8]);
    }

    /// BuffRemoveRequest: own and the pet's buffs, beneficial only; a stranger's never (a GM's any);
    /// a slot past the list is ignored.
    #[test]
    fn buff_remove_requests_follow_the_owner_and_the_spell() {
        let (mut s, id, npc) = world();
        buff(&mut s, id, 0, 100, true);
        buff(&mut s, id, 1, 101, false);
        buff(&mut s, npc, 0, 102, true);
        // a stranger's buff
        s.handle_buff_remove_request(id, &le(&[0, u32::from(npc)]));
        assert!(!buff_gone(&mut s, npc, 0));
        // the player's: the good one off, the bad one stays, a slot out of range changes nothing
        s.handle_buff_remove_request(id, &le(&[1, u32::from(id)]));
        assert!(!buff_gone(&mut s, id, 1));
        s.handle_buff_remove_request(id, &le(&[500, u32::from(id)]));
        s.handle_buff_remove_request(id, &le(&[0, u32::from(id)]));
        assert!(buff_gone(&mut s, id, 0));
        // the pet
        s.entity.npcs.get_mut(&npc).unwrap().pet =
            Some(crate::pets::PetState::new(id, b"Alice".to_vec(), 0, 0, 0));
        s.handle_buff_remove_request(id, &le(&[0, u32::from(npc)]));
        assert!(buff_gone(&mut s, npc, 0));
        // a GM removes anything, anywhere
        s.cl(id).unwrap().pp.gm = 1;
        s.handle_buff_remove_request(id, &le(&[1, u32::from(id)]));
        assert!(buff_gone(&mut s, id, 1));
    }

    /// Swapping two book slots trades them and answers; an empty source, a slot past the book and a
    /// wrong size do nothing. Deleting clears a slot and reports whether there was a spell.
    #[tokio::test]
    async fn the_spell_book_swaps_and_deletes() {
        let (mut s, id, _npc) = world();
        {
            let c = s.cl(id).unwrap();
            c.pp.spell_book = [u32::MAX; SPELLBOOK_SIZE];
            c.pp.spell_book[3] = 200;
            c.pp.spell_book[9] = 300;
        }
        s.handle_swap_spell(id, &le(&[3, 9])).await;
        let c = s.cl(id).unwrap();
        assert_eq!((c.pp.spell_book[3], c.pp.spell_book[9]), (300, 200));
        assert_eq!(
            c.outbox.iter().filter(|(o, _)| *o == OP_SwapSpell).count(),
            1
        );
        // an empty source, a slot out of the book
        s.handle_swap_spell(id, &le(&[4, 3])).await;
        s.handle_swap_spell(id, &le(&[3, 5000])).await;
        s.handle_swap_spell(id, &le(&[u32::MAX, 3])).await;
        let c = s.cl(id).unwrap();
        assert_eq!((c.pp.spell_book[3], c.pp.spell_book[4]), (300, u32::MAX));
        assert_eq!(
            c.outbox.iter().filter(|(o, _)| *o == OP_SwapSpell).count(),
            1
        );
        // delete
        let mut del = vec![0u8; 8];
        del[0..2].copy_from_slice(&9i16.to_le_bytes());
        s.handle_delete_spell(id, &del).await;
        assert_eq!({ s.cl(id).unwrap().pp.spell_book[9] }, u32::MAX);
        s.handle_delete_spell(id, &del).await;
        let replies: Vec<u8> = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_DeleteSpell)
            .map(|(_, b)| b[4])
            .collect();
        assert_eq!(replies, vec![1, 0]);
        // a negative slot and one past the book
        let mut bad = vec![0u8; 8];
        bad[0..2].copy_from_slice(&(-1i16).to_le_bytes());
        s.handle_delete_spell(id, &bad).await;
        bad[0..2].copy_from_slice(&9999i16.to_le_bytes());
        s.handle_delete_spell(id, &bad).await;
        assert_eq!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_DeleteSpell)
                .count(),
            2
        );
    }

    /// LoadSpellSet clears the gems it names and no other; TestBuff needs its rule.
    #[tokio::test]
    async fn spell_sets_clear_the_named_gems() {
        let (mut s, id, _npc) = world();
        {
            let c = s.cl(id).unwrap();
            c.pp.mem_spells = [u32::MAX; SPELL_GEM_COUNT];
            c.pp.mem_spells[0] = 11;
            c.pp.mem_spells[1] = 12;
            c.pp.mem_spells[2] = 13;
        }
        let mut set = [u32::MAX; 13];
        set[0] = 0;
        set[2] = 2;
        s.handle_load_spell_set(id, &le(&set)).await;
        let c = s.cl(id).unwrap();
        assert_eq!(
            (c.pp.mem_spells[0], c.pp.mem_spells[1], c.pp.mem_spells[2]),
            (u32::MAX, 12, u32::MAX)
        );
        // a short packet changes nothing
        s.handle_load_spell_set(id, &le(&[0, 0])).await;
        assert_eq!({ s.cl(id).unwrap().pp.mem_spells[1] }, 12);
        s.handle_test_buff(id);
    }
}
