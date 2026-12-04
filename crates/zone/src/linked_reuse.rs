//! Linked spell reuse timers (`Client::SetLinkedSpellReuseTimer`, `IsLinkedSpellReuseTimerReady`): spells
//! that share a `timer_id` (the `EndurTimerIndex` column, 1..=19) of a gem cast lock each other out for
//! the recast time, tracked in the character's persistent timers and shown by `OP_LinkedReuse`.

use crate::Server;
use crate::ptimer::LINKED_SPELL_REUSE_START;

/// `CastingSlot::MaxGems`
pub(crate) const MAX_GEMS: u32 = 12;
/// `MAX_DISCIPLINE_TIMERS`
const MAX_DISCIPLINE_TIMERS: u32 = 20;

impl Server {
    /// `Client::IsLinkedSpellReuseTimerReady`: a timer id past 19 is always ready.
    pub(crate) fn linked_spell_reuse_ready(&mut self, id: u16, timer_id: u32) -> bool {
        if timer_id > 19 {
            return true;
        }
        let now = crate::unix_now() as u32;
        self.entity.clients.get_mut(&id).is_none_or(|c| {
            c.ptimers
                .expired(LINKED_SPELL_REUSE_START + timer_id, false, now)
        })
    }

    /// `Client::SetLinkedSpellReuseTimer`: `duration` in seconds; tells the client with `OP_LinkedReuse`
    /// {timer_id, end_time, start_time}.
    pub(crate) fn set_linked_spell_reuse_timer(&mut self, id: u16, timer_id: u32, duration: u32) {
        if timer_id > 19 {
            return;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.ptimers
            .start(LINKED_SPELL_REUSE_START + timer_id, duration, now);
        let start = crate::timer::current_time() / 1000;
        let mut p = timer_id.to_le_bytes().to_vec();
        p.extend(start.wrapping_add(duration).to_le_bytes());
        p.extend(start.to_le_bytes());
        c.queue(eq_rof2::ops::OP_LinkedReuse, p);
    }

    /// The linked part of the castbar resets and of `SE_FcTimerRefresh`: a running timer is cleared
    /// (and, with `notify`, the castbar resets tell the client it is ready).
    pub(crate) fn clear_linked_spell_reuse(&mut self, id: u16, spell: u16, notify: bool) {
        let Some(timer_id) = self
            .spells
            .get(spell)
            .map(|s| s.extra.ints.endur_timer_index as u32)
        else {
            return;
        };
        if !self.linked_spell_reuse_ready(id, timer_id)
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.ptimers.clear(LINKED_SPELL_REUSE_START + timer_id);
        }
        if notify && timer_id > 0 && timer_id < MAX_DISCIPLINE_TIMERS {
            self.set_linked_spell_reuse_timer(id, timer_id, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn world() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn sent(s: &mut Server, id: u16) -> Vec<Vec<u8>> {
        let o = &mut s.entity.clients.get_mut(&id).unwrap().outbox;
        let v = o
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_LinkedReuse)
            .map(|(_, p)| p.to_vec())
            .collect();
        o.clear();
        v
    }

    /// A linked timer blocks its id until it runs out; an id past 19 is never tracked; the castbar
    /// reset clears it and tells the client.
    #[test]
    fn linked_spell_reuse_timers_lock_and_clear() {
        let (mut s, id) = world();
        crate::timer::set_for_test(5000);
        assert!(s.linked_spell_reuse_ready(id, 3));
        s.set_linked_spell_reuse_timer(id, 3, 60);
        assert!(!s.linked_spell_reuse_ready(id, 3));
        assert!(s.linked_spell_reuse_ready(id, 4));
        let p = sent(&mut s, id);
        assert_eq!(p.len(), 1);
        assert_eq!(u32::from_le_bytes(p[0][0..4].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(p[0][4..8].try_into().unwrap()), 5 + 60);
        assert_eq!(u32::from_le_bytes(p[0][8..12].try_into().unwrap()), 5);
        // past 19: nothing is kept
        s.set_linked_spell_reuse_timer(id, 20, 60);
        assert!(s.linked_spell_reuse_ready(id, 20));
        assert!(sent(&mut s, id).is_empty());
        // the reset of a spell with that timer id
        let row = SpellsNew {
            EndurTimerIndex: 3,
            ..Default::default()
        };
        s.spells.insert_for_test(SpellData::from_row(row, 700));
        s.clear_linked_spell_reuse(id, 700, false);
        assert!(s.linked_spell_reuse_ready(id, 3));
        assert!(sent(&mut s, id).is_empty(), "FcTimerRefresh tells nothing");
        s.set_linked_spell_reuse_timer(id, 3, 60);
        sent(&mut s, id);
        s.clear_linked_spell_reuse(id, 700, true);
        assert!(s.linked_spell_reuse_ready(id, 3));
        assert_eq!(sent(&mut s, id).len(), 1, "a 0 s timer is sent");
    }
}
