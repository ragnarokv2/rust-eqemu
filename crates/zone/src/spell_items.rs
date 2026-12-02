//! The spell effects that summon items: zone/spell_effects.cpp `SpellEffect::SummonItem` and
//! `SummonItemIntoBag` - upstream 57a09d4. The items of one spell are held while its effects run (a bag
//! and what goes into it) and land on the client's cursor when the spell is done.

use crate::Server;
use crate::inventory::{chat_color, check_lore_conflict};
use crate::item_data::ItemData;
use crate::item_instance::ItemInstance;
use crate::spell_data::SpellData;

pub(crate) const SE_SUMMON_ITEM: i32 = 32;
pub(crate) const SE_SUMMON_ITEM_INTO_BAG: i32 = 109;

use chat_color::WHITE;
/// "You cannot pick up a lore item you already possess." (RoF2 names the item)
const PICK_LORE: u32 = 379;

/// The charges of a summoned item: the effect's formula column for a stack (at most a full stack),
/// the item's own charges for a rod, else one.
fn summoned_charges(item: &ItemData, formula: u32) -> i16 {
    let charges = if item.Stackable != 0 {
        i64::from(formula).min(i64::from(item.StackSize))
    } else if item.MaxCharges != 0 {
        i64::from(item.MaxCharges)
    } else {
        1
    };
    charges.clamp(1, i64::from(i16::MAX)) as i16
}

impl Server {
    /// Effect `i` of `spell`, a SummonItem or SummonItemIntoBag, on `target`. `held` is the spell's
    /// item so far.
    pub(crate) async fn summon_item_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        held: &mut Option<ItemInstance>,
    ) {
        let f = &spell.formula;
        let item_id = f.base_value[i].max(0) as u32;
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message(
                    chat_color::RED,
                    &format!("Unable to summon item {}. Item not found.", f.base_value[i]),
                );
            }
            return;
        };
        let into_bag = f.effect_id[i] == SE_SUMMON_ITEM_INTO_BAG;
        let mut slot = 0;
        if into_bag {
            let problem = match held.as_ref() {
                Some(bag) if bag.is_class_bag() => {
                    slot = bag.first_open_slot();
                    (slot == 0xff).then_some("SE_SummonItemIntoBag but no room in summoned bag!")
                }
                _ => Some("SE_SummonItemIntoBag but no bag has been summoned!"),
            };
            if let Some(problem) = problem {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message(chat_color::RED, problem);
                }
                return;
            }
        }
        let Some(c) = self.entity.clients.get_mut(&target) else {
            return;
        };
        if check_lore_conflict(&c.items.inv, &item) {
            // Client::DuplicateLoreMessage
            c.message_string_args(WHITE, PICK_LORE, &[&crate::pod::cstr(&item.Name)]);
            return;
        }
        let charges = summoned_charges(&item, f.formula[i]);
        let inst = ItemInstance::create_base(item, charges, &mut self.items.serials);
        if into_bag {
            if let Some(bag) = held.as_mut() {
                bag.contents.insert(slot, inst);
            }
            return;
        }
        // a second item of the spell: the first goes to the cursor now
        if let Some(first) = held.replace(inst) {
            self.push_item_on_cursor(target, first, true).await;
        }
    }

    /// The end of the spell's effects: what it summoned lands on the cursor.
    pub(crate) async fn give_summoned_item(&mut self, target: u16, held: Option<ItemInstance>) {
        if let Some(inst) = held {
            self.push_item_on_cursor(target, inst, true).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::OP_FormattedMessage;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::inventory_profile::invslot;
    use crate::item_data::DbItems;

    const BREAD: u32 = 9001;
    const ROD: u32 = 9002;
    const BAG: u32 = 9003;
    const LORE: u32 = 9004;

    fn item(id: u32, name: &str, f: impl FnOnce(&mut ItemData)) -> ItemData {
        let mut d: ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Size = 1;
        crate::pod::strn0cpy(&mut d.Name, name.as_bytes());
        f(&mut d);
        d
    }

    fn world() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut src = DbItems::default();
        for d in [
            item(BREAD, "Summoned: Bread", |d| {
                d.Stackable = 1;
                d.StackSize = 20;
            }),
            item(ROD, "Rod of Mystical Transvergence", |d| d.MaxCharges = 3),
            item(BAG, "Phantom Satchel", |d| {
                d.ItemClass = 1;
                d.BagSlots = 2;
                d.BagSize = 3;
            }),
            item(LORE, "Summoned: Heirloom", |d| {
                d.LoreGroup = -1;
                d.LoreFlag = 1;
            }),
        ] {
            src.insert(d);
        }
        s.items.source = Box::new(src);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 13;
        c.level = 30;
        c.name = b"Mage".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        let id = s.entity.add_client(c);
        (s, id)
    }

    /// A spell whose effects summon `items`: (effect, item id, the formula column).
    fn spell(items: &[(i32, u32, u32)]) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), 50);
        s.formula.effect_id = [254; 12];
        for (i, &(effect, id, formula)) in items.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.base_value[i] = id as i32;
            s.formula.formula[i] = formula;
        }
        s.formula.target_type = 6;
        s.formula.detrimental = false;
        s
    }

    async fn cast(s: &mut Server, id: u16, spell: &SpellData) {
        let mob = s.spell_mob(id).unwrap();
        s.land_spell(id, id, &mob, spell).await;
    }

    fn take_cursor(s: &mut Server, id: u16) -> Option<ItemInstance> {
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .pop_item(invslot::slotCursor)
    }

    #[tokio::test]
    async fn a_summoned_stack_a_rod_and_a_single_item() {
        let (mut s, id) = world();
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, BREAD, 5)])).await;
        let bread = take_cursor(&mut s, id).unwrap();
        assert_eq!(({ bread.item.ID }, bread.charges), (BREAD, 5));

        // never more than a stack, never less than one
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, BREAD, 100)])).await;
        assert_eq!(take_cursor(&mut s, id).unwrap().charges, 20);
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, BREAD, 0)])).await;
        assert_eq!(take_cursor(&mut s, id).unwrap().charges, 1);

        // a rod comes with its own charges
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, ROD, 1)])).await;
        assert_eq!(take_cursor(&mut s, id).unwrap().charges, 3);
        assert!(take_cursor(&mut s, id).is_none());
    }

    #[tokio::test]
    async fn a_bag_arrives_with_what_the_spell_put_in_it() {
        let (mut s, id) = world();
        let pack = spell(&[
            (SE_SUMMON_ITEM, BAG, 1),
            (SE_SUMMON_ITEM_INTO_BAG, BREAD, 20),
            (SE_SUMMON_ITEM_INTO_BAG, ROD, 1),
            // the bag has two slots: the third does not fit
            (SE_SUMMON_ITEM_INTO_BAG, BREAD, 20),
        ]);
        cast(&mut s, id, &pack).await;
        let bag = take_cursor(&mut s, id).unwrap();
        assert_eq!({ bag.item.ID }, BAG);
        let inside: Vec<_> = bag
            .contents
            .iter()
            .map(|(&slot, i)| (slot, { i.item.ID }, i.charges))
            .collect();
        assert_eq!(inside, [(0, BREAD, 20), (1, ROD, 3)]);
        assert!(
            take_cursor(&mut s, id).is_none(),
            "one bag, nothing beside it"
        );
    }

    #[tokio::test]
    async fn two_items_of_one_spell_both_arrive() {
        let (mut s, id) = world();
        cast(
            &mut s,
            id,
            &spell(&[(SE_SUMMON_ITEM, BREAD, 2), (SE_SUMMON_ITEM, ROD, 1)]),
        )
        .await;
        assert_eq!({ take_cursor(&mut s, id).unwrap().item.ID }, BREAD);
        assert_eq!({ take_cursor(&mut s, id).unwrap().item.ID }, ROD);
    }

    #[tokio::test]
    async fn no_second_lore_item_and_no_item_without_a_bag() {
        let (mut s, id) = world();
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, LORE, 1)])).await;
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, LORE, 1)])).await;
        let c = &s.entity.clients[&id];
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == OP_FormattedMessage && b[4..8] == PICK_LORE.to_le_bytes())
        );
        assert!(take_cursor(&mut s, id).is_some());
        assert!(take_cursor(&mut s, id).is_none(), "one heirloom only");

        // into a bag that was never summoned, and an item that does not exist
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM_INTO_BAG, BREAD, 1)])).await;
        cast(&mut s, id, &spell(&[(SE_SUMMON_ITEM, 77, 1)])).await;
        assert!(take_cursor(&mut s, id).is_none());
    }
}
