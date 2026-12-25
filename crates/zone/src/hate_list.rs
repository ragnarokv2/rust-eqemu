//! The solo combat paths through zone/hate_list.cpp.

// Set while a script of this zone listens for EVENT_HATE_LIST: the lists then note who joined and who left.
// Per thread, as a zone is one: another zone of `rust-server` without such a script leaves it alone.
thread_local!(pub static RECORD_CHANGES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

// Who joined or left a list of this zone since the last tick: their XTarget windows are worked out again then.
thread_local!(static TOUCHED: std::cell::RefCell<std::collections::BTreeSet<u16>> = Default::default());

/// The ids `TOUCHED` holds, which empties
pub fn take_touched() -> std::collections::BTreeSet<u16> {
    TOUCHED.take()
}

/// At most this many unread changes are kept per list
const MAX_CHANGES: usize = 64;

#[derive(Debug, Default)]
pub struct HateList(Vec<Entry>, Vec<(u16, bool)>);

#[derive(Debug)]
struct Entry {
    id: u16,
    hate: i64,
    damage: i64,
    /// `last_modified` (zone clock, ms)
    modified: u32,
    /// `oor_count`: consecutive out-of-range stale checks
    oor: u8,
    /// when the entry was created, in zone-wide order (the auto XTargets list haters in the
    /// order they first got hate, as the C++ hater manager does)
    seq: u64,
}

static HATE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl HateList {
    fn note(&mut self, id: u16, joined: bool) {
        TOUCHED.with_borrow_mut(|t| t.insert(id));
        if RECORD_CHANGES.get() && self.1.len() < MAX_CHANGES {
            self.1.push((id, joined));
        }
    }

    /// Who joined (true) or left (false) the list since the last call, in order (EVENT_HATE_LIST)
    pub fn take_changes(&mut self) -> Vec<(u16, bool)> {
        std::mem::take(&mut self.1)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The creation order number of an entry (see `Entry::seq`).
    pub fn seq_of(&self, id: u16) -> Option<u64> {
        self.0.iter().find(|e| e.id == id).map(|e| e.seq)
    }

    /// (entity id, damage, hate) in list order
    pub fn entries(&self) -> impl Iterator<Item = (u16, i64, i64)> + '_ {
        self.0.iter().map(|e| (e.id, e.damage, e.hate))
    }

    /// When an entry was last touched (zone clock, ms)
    #[cfg(test)]
    pub(crate) fn modified_of(&self, id: u16) -> Option<u32> {
        self.0.iter().find(|e| e.id == id).map(|e| e.modified)
    }

    pub fn contains(&self, id: u16) -> bool {
        self.0.iter().any(|e| e.id == id)
    }

    pub fn ids(&self) -> impl Iterator<Item = u16> + '_ {
        self.0.iter().map(|e| e.id)
    }

    pub fn add(&mut self, id: u16, hate: i64, damage: i64) {
        let damage = damage.max(0);
        let now = crate::timer::current_time();
        if let Some(e) = self.0.iter_mut().find(|e| e.id == id) {
            e.hate = e.hate.saturating_add(hate);
            e.damage = e.damage.saturating_add(damage);
            e.modified = now;
        } else {
            self.0.push(Entry {
                id,
                hate,
                damage,
                modified: now,
                oor: 0,
                seq: HATE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            });
            self.note(id, true);
        }
    }

    /// `HateList::SetHateAmountOnEnt`: the hate of an entry becomes `hate` (an entry is made when there is none).
    pub fn set_hate(&mut self, id: u16, hate: i64) {
        if let Some(e) = self.0.iter_mut().find(|e| e.id == id) {
            e.hate = hate;
            e.modified = crate::timer::current_time();
        } else {
            self.add(id, hate, 0);
        }
    }

    /// `HateList::SetHateAmountOnEnt(other, hate, damage)`: only an entry that is on the list changes,
    /// and a value of 0 leaves that field alone.
    pub fn set_amounts(&mut self, id: u16, hate: i64, damage: i64) {
        if let Some(e) = self.0.iter_mut().find(|e| e.id == id) {
            if damage > 0 {
                e.damage = damage;
            }
            if hate > 0 {
                e.hate = hate;
            }
            e.modified = crate::timer::current_time();
        }
    }

    /// GetEntHateAmount: the hate on the entry (0 when it is not on the list)
    pub fn hate_of(&self, id: u16) -> i64 {
        self.0.iter().find(|e| e.id == id).map_or(0, |e| e.hate)
    }

    /// `HateList::RemoveStaleEntries(time_ms, dist)`: an entry untouched for more than `time_ms`
    /// goes, and so does one found out of range (`dist2` is squared, measured in x/y from
    /// `owner`) on two checks in a row. `at` gives an entity's x/y; the removed ids come back.
    pub fn remove_stale(
        &mut self,
        time_ms: u32,
        dist2: f32,
        owner: [f32; 2],
        at: impl Fn(u16) -> Option<[f32; 2]>,
    ) -> Vec<u16> {
        let now = crate::timer::current_time();
        let mut removed = Vec::new();
        self.0.retain_mut(|e| {
            let Some(p) = at(e.id) else { return true };
            let mut remove = now.wrapping_sub(e.modified) > time_ms;
            let (dx, dy) = (owner[0] - p[0], owner[1] - p[1]);
            if !remove && dx * dx + dy * dy > dist2 {
                e.oor += 1;
                remove = e.oor == 2;
            } else if e.oor != 0 {
                e.oor = 0;
            }
            if remove {
                removed.push(e.id);
            }
            !remove
        });
        for &id in &removed {
            self.note(id, false);
        }
        removed
    }

    /// `WipeHateList`
    pub fn clear(&mut self) {
        let ids: Vec<u16> = self.0.iter().map(|e| e.id).collect();
        self.0.clear();
        for id in ids {
            self.note(id, false);
        }
    }

    pub fn remove(&mut self, id: u16) {
        let had = self.contains(id);
        self.0.retain(|e| e.id != id);
        if had {
            self.note(id, false);
        }
    }

    pub fn target(&self) -> Option<u16> {
        self.target_by(|_, hate| Some(hate))
    }

    pub fn target_by(&self, score: impl Fn(u16, i64) -> Option<i64>) -> Option<u16> {
        // GetHateTop walks in insertion order and only replaces a strictly lower score.
        self.0
            .iter()
            .rev()
            .filter_map(|e| score(e.id, e.hate).map(|score| (e.id, score)))
            .max_by_key(|&(_, score)| score)
            .map(|(id, _)| id)
    }

    pub fn damage_top(&self) -> Option<u16> {
        // GetDamageTopOnHateList uses >=, so the last equal entry wins.
        self.0.iter().max_by_key(|e| e.damage).map(|e| e.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `rust-server`'s zones are threads: one with a script for EVENT_HATE_LIST keeps noting changes while
    /// another without one runs.
    #[test]
    fn each_zone_records_changes_for_its_own_scripts() {
        RECORD_CHANGES.set(true);
        std::thread::spawn(|| {
            let mut h = HateList::default();
            h.add(7, 1, 0);
            assert!(h.take_changes().is_empty(), "this zone has no listener");
            RECORD_CHANGES.set(false);
        })
        .join()
        .unwrap();
        let mut h = HateList::default();
        h.add(7, 1, 0);
        assert_eq!(h.take_changes(), [(7, true)]);
    }

    #[test]
    fn separates_swing_hate_from_damage_credit() {
        let mut h = HateList::default();
        h.add(20, 10, -4);
        h.add(10, 10, 1);
        assert_eq!(h.target(), Some(20));
        assert_eq!(h.damage_top(), Some(10));
        h.add(20, 0, 1);
        assert_eq!(h.damage_top(), Some(10));
        h.remove(20);
        assert_eq!(h.target(), Some(10));
    }

    #[test]
    fn stale_entries_age_out_and_range_needs_two_misses() {
        crate::timer::set_for_test(1000);
        let mut h = HateList::default();
        h.add(1, 10, 0);
        h.add(2, 10, 0);
        let near = |_| Some([0.0, 0.0]);
        // nothing stale yet
        assert!(
            h.remove_stale(600_000, 100.0 * 100.0, [0.0, 0.0], near)
                .is_empty()
        );
        // id 1 is out of range: the first check only counts it, the second removes it
        let at = |id| Some(if id == 1 { [500.0, 0.0] } else { [1.0, 1.0] });
        assert!(
            h.remove_stale(600_000, 100.0 * 100.0, [0.0, 0.0], at)
                .is_empty()
        );
        assert_eq!(
            h.remove_stale(600_000, 100.0 * 100.0, [0.0, 0.0], at),
            vec![1]
        );
        // back in range resets the count; ten minutes of silence removes it
        crate::timer::set_for_test(1000 + 600_001);
        assert_eq!(
            h.remove_stale(600_000, 100.0 * 100.0, [0.0, 0.0], near),
            vec![2]
        );
        assert!(h.is_empty());
    }
}
