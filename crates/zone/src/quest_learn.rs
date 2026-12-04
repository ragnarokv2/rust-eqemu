//! `Client:GetLearnableDisciplines([min[, max]])` / `GetScribeableSpells([min[, max]])` for scripts: the spell ids a
//! character could still learn (`Client::GetLearnableDisciplines` / `GetScribeableSpells`).
//!
//! The scribeable list reads the spell groups from the loaded spells (the top rank of each group among all spells;
//! the C++ asks the database for the same). The `Spells:EnableSpellGlobals` / `EnableSpellBuckets` gates come after
//! this list, where the quest engine thread answers (`ThreadHost::mob_get`, `quest_instances.rs`), with the same
//! filter (`spell_gates.rs`) the GM commands use.

use crate::Server;
use std::collections::HashMap;

impl Server {
    /// (disciplines?, min, max) -> the ids
    fn learn_list(&self, id: u16, disciplines: bool, min: u8, max: u8) -> Vec<u16> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let class = usize::from(c.class_).saturating_sub(1).min(15);
        let cha_hack = self.rules.b("Spells:UseCHAScribeHack");
        let known: Vec<u32> = if disciplines {
            { c.pp.disciplines.values }.to_vec()
        } else {
            { c.pp.spell_book }.to_vec()
        };
        // LoadSpellGroupCache: the top rank spells of the groups the class uses within the levels
        let mut top: HashMap<i32, (i32, Vec<u16>)> = HashMap::new();
        if !disciplines {
            for sid in 0..self.spells.records.min(u32::from(u16::MAX)) as u16 {
                if let Some(sp) = self.spells.get(sid)
                    && sp.spell_group != 0
                {
                    let e = top.entry(sp.spell_group).or_insert((sp.rank, vec![]));
                    if sp.rank > e.0 {
                        *e = (sp.rank, vec![]);
                    }
                    if sp.rank == e.0 {
                        e.1.push(sid);
                    }
                }
            }
        }
        let mut out = vec![];
        for sid in 0..self.spells.records.min(u32::from(u16::MAX)) as u16 {
            let Some(sp) = self.spells.get(sid) else {
                continue;
            };
            let f = &sp.formula;
            let lvl = f.classes[class];
            if self.rules.f().is_discipline(sid, f) != disciplines
                || f.classes[0] == 0
                || (max != 0 && lvl > max)
                || (min > 1 && lvl < min)
                || f.skill == crate::gmcmd_cmds::SKILL_TIGER_CLAW
                || (cha_hack && f.effect_id[11] == eq_formulas::spells::se::CHA)
                || known.contains(&u32::from(sid))
            {
                continue;
            }
            if !disciplines && sp.spell_group != 0 {
                // only the top rank of a group, and only when the class has it within the levels
                let in_range = top
                    .get(&sp.spell_group)
                    .is_some_and(|(_, ids)| ids.contains(&sid))
                    && (min..=max).contains(&lvl);
                if !in_range {
                    continue;
                }
            }
            out.push(sid);
        }
        out
    }

    /// The list before the globals and buckets gates, and the character the gates ask about
    /// (`ThreadHost::mob_get` applies them on the engine thread, which has a database of its own).
    pub(crate) fn quest_learn_ids(&self, id: u16, packed: u32) -> Option<(Vec<u16>, u32)> {
        let c = self.entity.clients.get(&id)?;
        let (disciplines, min, max) = (packed >> 16 == 1, (packed >> 8) as u8, packed as u8);
        Some((self.learn_list(id, disciplines, min, max), c.character_id))
    }

    /// `QuestHost::mob_get`: `LearnListCount` / `LearnListAt` with `args = [kind * 65536 + packed levels, index]`
    pub(crate) fn quest_learn_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let a = args[0] as u32;
        let (disciplines, min, max) = (a >> 16 == 1, (a >> 8) as u8, a as u8);
        let l = self.learn_list(id, disciplines, min, max);
        Some(match key {
            "LearnListCount" => l.len() as f64,
            _ => f64::from(*l.get(args[1] as usize)?),
        })
    }
}

#[cfg(test)]
mod tests {
    use eq_db_repos::tables::spells_new::SpellsNew;

    #[test]
    fn learnable_disciplines_and_scribeable_spells_follow_the_class_levels_and_groups() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut add = |id: u16, level: u8, mana: i32, end: i32, group: i32, rank: i32| {
            let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), id);
            sp.formula.classes = [255; 16];
            sp.formula.classes[0] = 1; // the warrior marker: a spell any class list may have
            sp.formula.classes[2] = level; // paladin
            sp.formula.mana = mana;
            sp.formula.endurance_cost = end;
            sp.spell_group = group;
            sp.rank = rank;
            s.spells.insert_for_test(sp);
        };
        add(10, 5, 0, 20, 0, 0); // a discipline of level 5
        add(11, 50, 0, 20, 0, 0); // a discipline of level 50
        add(20, 10, 30, 0, 0, 0); // a spell
        add(21, 10, 30, 0, 7, 1); // group 7, rank 1
        add(22, 20, 30, 0, 7, 3); // group 7, top rank
        s.spells.records = 40;
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 3;
        let id = s.entity.add_client(c);
        assert_eq!(s.learn_list(id, true, 0, 0), vec![10, 11]);
        assert_eq!(s.learn_list(id, true, 0, 10), vec![10]);
        assert_eq!(s.learn_list(id, true, 6, 0), vec![11]);
        // spells: the group keeps only its top rank, which must lie within the levels
        assert_eq!(s.learn_list(id, false, 0, 60), vec![20, 22]);
        assert_eq!(s.learn_list(id, false, 0, 15), vec![20]);
        // a discipline the character knows is left out
        let mut d = { s.entity.clients[&id].pp.disciplines };
        d.values[0] = 10;
        s.entity.clients.get_mut(&id).unwrap().pp.disciplines = d;
        assert_eq!(s.learn_list(id, true, 0, 0), vec![11]);
        // the mob_get pair
        let packed = f64::from(65536u32);
        assert_eq!(
            s.quest_learn_get(id, "LearnListCount", [packed, 0.0]),
            Some(1.0)
        );
        assert_eq!(
            s.quest_learn_get(id, "LearnListAt", [packed, 0.0]),
            Some(11.0)
        );
        assert_eq!(s.quest_learn_get(id, "LearnListAt", [packed, 5.0]), None);
    }
}
