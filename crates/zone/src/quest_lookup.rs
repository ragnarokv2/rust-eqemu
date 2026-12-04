//! Server-side pieces of the small `eq.*` lookups (eq-quest-lua `eq_lookup_api.rs`).

use crate::Server;
use crate::item_data::ItemDataExt;

impl Server {
    /// `IsDisciplineTome(item)`: a "Tome of ..." / "Skill: ..." spell scroll, not for the int casters, whose
    /// spell is a discipline only the non-int classes can learn
    pub(crate) fn is_disc_tome(&self, item_id: u32) -> bool {
        let Some(item) = self.get_item(item_id) else {
            return false;
        };
        // ItemTypeSpell
        if !item.is_class_common() || item.ItemType != 20 {
            return false;
        }
        let name = item.name();
        if !name.starts_with("Tome of ") && !name.starts_with("Skill: ") {
            return false;
        }
        // Necromancer 11, Wizard 12, Magician 13, Enchanter 14
        let class_bit: u32 = (11..=14).fold(0, |b, c| b | 1 << (c - 1));
        if item.Classes & class_bit != 0 {
            return false;
        }
        let Some(spell) = u16::try_from(item.Scroll.Effect)
            .ok()
            .filter(|&s| self.spells.is_valid(u32::from(s)))
            .and_then(|s| self.spells.get(s))
        else {
            return false;
        };
        crate::quest_spell_preds::is_discipline_spell(spell)
            // C++: false only when all four int caster classes can learn the spell
            && (11..=14).any(|c| spell.formula.classes[c - 1] == 255)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::item_data::{Fut, ItemData, ItemSource};
    use eq_db_repos::tables::spells_new::SpellsNew;

    struct One(Arc<ItemData>);
    impl ItemSource for One {
        fn get_item(&self, id: u32) -> Option<Arc<ItemData>> {
            (id == self.0.ID).then(|| self.0.clone())
        }
        fn load<'a>(
            &'a mut self,
            _: &'a crate::db::Db,
            _: &'a crate::rules::Rules,
            _: Vec<u32>,
        ) -> Fut<'a> {
            Box::pin(async { Ok(()) })
        }
    }

    #[test]
    fn a_disc_tome_is_a_named_scroll_of_a_discipline_for_the_other_classes() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 500);
        sp.formula.mana = 0;
        sp.formula.endurance_cost = 10;
        sp.formula.classes = [255; 16];
        sp.formula.classes[0] = 10;
        s.spells.insert_for_test(sp);
        let tome = |name: &str, classes: u32| {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = 7;
            d.ItemType = 20;
            d.Classes = classes;
            d.Scroll.Effect = 500;
            for (i, b) in name.bytes().enumerate() {
                d.Name[i] = b as i8;
            }
            Arc::new(d)
        };
        let mut check = |name: &str, classes: u32| {
            s.items.source = Box::new(One(tome(name, classes)));
            s.is_disc_tome(7)
        };
        assert!(check("Tome of Test", 1));
        assert!(check("Skill: Test", 1));
        assert!(!check("Scroll of Test", 1), "not a tome by name");
        assert!(
            !check("Tome of Test", 1 << 10),
            "a class bit of the int casters"
        );
        assert!(!s.is_disc_tome(8), "no such item");
    }
}
