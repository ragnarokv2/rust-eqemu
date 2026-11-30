//! The solo combat paths through zone/hate_list.cpp.

#[derive(Debug, Default)]
pub struct HateList(Vec<Entry>);

#[derive(Debug)]
struct Entry {
    id: u16,
    hate: i64,
    damage: i64,
}

impl HateList {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, id: u16) -> bool {
        self.0.iter().any(|e| e.id == id)
    }

    pub fn ids(&self) -> impl Iterator<Item = u16> + '_ {
        self.0.iter().map(|e| e.id)
    }

    pub fn add(&mut self, id: u16, hate: i64, damage: i64) {
        let damage = damage.max(0);
        if let Some(e) = self.0.iter_mut().find(|e| e.id == id) {
            e.hate = e.hate.saturating_add(hate);
            e.damage = e.damage.saturating_add(damage);
        } else {
            self.0.push(Entry { id, hate, damage });
        }
    }

    /// GetEntHateAmount: the hate on the entry (0 when it is not on the list)
    pub fn hate_of(&self, id: u16) -> i64 {
        self.0.iter().find(|e| e.id == id).map_or(0, |e| e.hate)
    }

    pub fn remove(&mut self, id: u16) {
        self.0.retain(|e| e.id != id);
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
}
