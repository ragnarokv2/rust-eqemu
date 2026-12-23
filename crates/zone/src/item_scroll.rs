//! Learning from an item click (client_packet.cpp `Handle_OP_ItemVerifyRequest`, effects.cpp): a tome or skill book
//! teaches a discipline (`Client::TrainDiscipline`, unless `Skills:RequireTomeHandin`: then the guild master takes
//! it), and with `Spells:AllowSpellMemorizeFromItem` a spell scroll is scribed into the spell book
//! (`Client::MemorizeSpellFromItem`), asking first when the scroll would replace a lower rank of the same spell.

use crate::Server;
use crate::inventory::chat_color;
use crate::item_data::ItemDataExt;

const ITEM_TYPE_SPELL: u8 = 20;
/// LESSER_SPELL_VERSION: "%1 is a lesser version of %2 and cannot be scribed"
const LESSER_SPELL_VERSION: u32 = 11004;
/// the popup the replace question uses (its answer is the quest script's)
const REPLACE_POPUP_ID: u32 = 1_000_001;

/// The bit of a class in an item's `Classes` (`1 << (class - 1)`): none for class 0 and for a class id over 32
/// (`#set class_permanent` takes any number; the shift would wrap around to a player class's bit).
pub(crate) fn class_bit(class: u8) -> u32 {
    u32::from(class)
        .checked_sub(1)
        .and_then(|n| 1u32.checked_shl(n))
        .unwrap_or(0)
}

/// `spells[spell_id].classes[class - 1]`: the level the class gets the spell at, 255 (never) for a class id that
/// is not one of the 16 player classes.
fn class_level(spell: &crate::spell_data::SpellData, class: u8) -> u8 {
    usize::from(class)
        .checked_sub(1)
        .and_then(|i| spell.formula.classes.get(i).copied())
        .unwrap_or(255)
}

fn begins(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| name.starts_with(p))
}

impl Server {
    fn tell_red(&mut self, id: u16, text: &str) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message(chat_color::RED, text);
        }
    }

    /// The scroll or tome back to the cursor (`SummonItem(item_id)`).
    async fn give_back(&mut self, id: u16, item_id: u32) {
        self.summon_item(id, item_id, -1, [0; 6], false, 33, (0, 0, 0))
            .await;
    }

    /// `Client::TrainDiscipline(itemid)`: false when the tome does not teach this character.
    pub(crate) async fn train_discipline(&mut self, id: u16, item_id: u32) -> bool {
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.tell_red(id, "Unable to find the tome you turned in!");
            return false;
        };
        if !item.is_class_common() || item.ItemType != ITEM_TYPE_SPELL {
            self.tell_red(id, "Invalid item type, you cannot learn from this item.");
            self.give_back(id, item_id).await;
            return false;
        }
        if !begins(&item.name(), &["Tome of ", "Skill: "]) {
            self.tell_red(id, "This item is not a tome.");
            self.give_back(id, item_id).await;
            return false;
        }
        let Some(class) = self.entity.clients.get(&id).map(|c| c.class_) else {
            return false;
        };
        // wizard, enchanter, magician and necromancer learn spells, not disciplines
        if matches!(class, 11..=14) || class == 0 {
            self.tell_red(id, "Your class cannot learn from this tome.");
            self.give_back(id, item_id).await;
            return false;
        }
        if item.Classes & class_bit(class) == 0 {
            self.tell_red(id, "Your class cannot learn from this tome.");
            self.give_back(id, item_id).await;
            return false;
        }
        let spell_id = u32::try_from(item.Scroll.Effect).unwrap_or(0);
        let Some(spell) = u16::try_from(spell_id)
            .ok()
            .filter(|&s| self.spells.is_valid(u32::from(s)))
            .and_then(|s| self.spells.get(s).cloned())
        else {
            self.tell_red(id, "This tome Contains invalid knowledge.");
            return false;
        };
        let level_to_use = class_level(&spell, class);
        if level_to_use == 255 {
            self.tell_red(id, "Your class cannot learn from this tome.");
            self.give_back(id, item_id).await;
            return false;
        }
        let level = self.entity.clients.get(&id).map_or(0, |c| c.level);
        if level_to_use > level {
            self.tell_red(
                id,
                &format!("You must be at least level {level_to_use} to learn this discipline."),
            );
            self.give_back(id, item_id).await;
            return false;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let mut values = c.pp.disciplines.values;
        for slot in values.iter_mut() {
            if *slot == spell_id {
                self.tell_red(id, "You already know this discipline.");
                self.give_back(id, item_id).await;
                return false;
            }
            if *slot == 0 {
                *slot = spell_id;
                let Some(c) = self.entity.clients.get_mut(&id) else {
                    return false;
                };
                c.pp.disciplines.values = values;
                self.save_disciplines(id).await;
                self.send_discipline_update(id);
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(chat_color::WHITE, "You have learned a new discipline!");
                }
                return true;
            }
        }
        self.tell_red(
            id,
            "You have learned too many disciplines and can learn no more.",
        );
        false
    }

    /// `Client::MemorizeSpellFromItem(item_id)`: scribes the scroll's spell into the first free spell book slot.
    pub(crate) async fn memorize_spell_from_item(&mut self, id: u16, item_id: u32) -> bool {
        self.load_items(vec![item_id]).await;
        let Some(item) = self.get_item(item_id) else {
            self.tell_red(id, "Unable to find the scroll!");
            return false;
        };
        if !item.is_class_common() || item.ItemType != ITEM_TYPE_SPELL {
            self.tell_red(id, "Invalid item type, you cannot learn from this item.");
            self.give_back(id, item_id).await;
            return false;
        }
        if !begins(&item.name(), &["Spell: ", "Song: "]) {
            self.tell_red(id, "This item is not a scroll.");
            self.give_back(id, item_id).await;
            return false;
        }
        let Some((class, level)) = self.entity.clients.get(&id).map(|c| (c.class_, c.level)) else {
            return false;
        };
        if item.Classes & class_bit(class) == 0 {
            self.tell_red(id, "Your class cannot learn from this scroll.");
            self.give_back(id, item_id).await;
            return false;
        }
        let spell_id = u32::try_from(item.Scroll.Effect).unwrap_or(0);
        let Some(spell) = u16::try_from(spell_id)
            .ok()
            .filter(|&s| self.spells.is_valid(u32::from(s)))
            .and_then(|s| self.spells.get(s).cloned())
        else {
            self.tell_red(id, "This scroll Contains invalid knowledge.");
            return false;
        };
        let level_to_use = class_level(&spell, class);
        if level_to_use == 255 {
            self.tell_red(id, "Your class cannot learn from this scroll.");
            self.give_back(id, item_id).await;
            return false;
        }
        if level_to_use > level {
            self.tell_red(
                id,
                &format!("You must be at least level {level_to_use} to learn this spell."),
            );
            self.give_back(id, item_id).await;
            return false;
        }
        let known = self.entity.clients.get(&id).is_some_and(|c| {
            let book = c.pp.spell_book;
            book.contains(&spell_id)
        });
        if known {
            self.tell_red(id, "You already know this spell.");
            self.give_back(id, item_id).await;
            return false;
        }
        // Client::GetNextAvailableSpellBookSlot
        // GetNextAvailableSpellBookSlot: the first slot without a valid spell
        let slot = self.entity.clients.get(&id).and_then(|c| {
            let b = c.pp.spell_book;
            (0..crate::zonedb::SPELLBOOK_SIZE).find(|&i| !self.spells.is_valid(b[i]))
        });
        match slot {
            Some(slot) => {
                self.client_scribe_spell(id, spell.id, slot).await;
                true
            }
            None => {
                self.tell_red(
                    id,
                    &format!(
                        "Unable to scribe {} ({}) to spellbook, no more spell book slots available.",
                        spell.name, spell_id
                    ),
                );
                self.give_back(id, item_id).await;
                false
            }
        }
    }

    /// The spell scroll / tome part of `Handle_OP_ItemVerifyRequest` for the item in `slot`.
    pub(crate) async fn click_spell_item(&mut self, id: u16, slot: i16, item_id: u32) {
        let Some(item) = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(slot).cloned())
        else {
            return;
        };
        let name = item.item.name();
        if !self.rules.b("Skills:RequireTomeHandin") && begins(&name, &["Tome of ", "Skill: "]) {
            self.delete_item_in_inventory(id, slot, 1, true, true).await;
            self.train_discipline(id, item_id).await;
            return;
        }
        let scroll = u16::try_from(item.item.Scroll.Effect).unwrap_or(0);
        if !self.rules.b("Spells:AllowSpellMemorizeFromItem") {
            return;
        }
        let spell = self.spells.get(scroll).cloned();
        if let Some(spell) = spell
            && spell.spell_group > 0
            && let Some(highest) = self.highest_scribed_in_group(id, spell.spell_group as u32)
            && let Some(old) = self.spells.get(highest).cloned()
        {
            if spell.rank > old.rank {
                let message = format!("{} will replace {} in your spellbook", spell.name, old.name);
                // SetEntityVariable("slot_id") and ("spell_id" = the item): the popup's answer reads them
                self.quest_prox
                    .npc_vars
                    .insert((id, "slot_id".into()), i32::from(slot).to_string());
                self.quest_prox
                    .npc_vars
                    .insert((id, "spell_id".into()), item_id.to_string());
                self.send_popup_to_client(id, "", &message, REPLACE_POPUP_ID, 1, 10);
                return;
            } else if spell.rank < old.rank {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message_string_args(
                        chat_color::RED,
                        LESSER_SPELL_VERSION,
                        &[spell.name.as_bytes(), old.name.as_bytes()],
                    );
                }
                return;
            }
        }
        self.delete_item_in_inventory(id, slot, 1, true, true).await;
        self.memorize_spell_from_item(id, item_id).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::item_instance::{ItemInstance, Serials};
    use crate::spell_effects::tests::zone_fixture;

    fn scroll(s: &mut Server, client: u16, slot: i16, id: u32, name: &str, effect: i32) {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.ItemType = ITEM_TYPE_SPELL;
        d.Classes = 0xFFFF;
        d.Scroll.Effect = effect;
        crate::pod::strcpy(&mut d.Name, name.as_bytes());
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(
            slot,
            ItemInstance::new(Arc::new(d), 1, &mut Serials::default()),
        );
    }

    /// A class id that is no player class (`#set class_permanent` takes any number) learns nothing and breaks
    /// nothing: 33 wrapped around to the warrior's bit and then read past the spell's 16 class levels.
    #[tokio::test]
    async fn a_class_that_is_no_player_class_learns_nothing() {
        let (mut s, client, _npc) = zone_fixture();
        let mut sp = crate::spell_effects::tests::spell(700, 254, 1, 0, false);
        sp.formula.classes = [1; 16];
        s.spells.insert_for_test(sp);
        let mut src = crate::item_data::DbItems::default();
        for (id, name) in [(9700, "Spell: Test"), (9701, "Tome of Test")] {
            let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            d.ItemType = ITEM_TYPE_SPELL;
            d.Classes = 0xFFFF;
            d.Scroll.Effect = 700;
            crate::pod::strcpy(&mut d.Name, name.as_bytes());
            src.insert(d);
        }
        s.items.source = Box::new(src);
        for class in [0u8, 17, 32, 33, 41, 255] {
            s.entity.clients.get_mut(&client).unwrap().class_ = class;
            assert!(
                !s.memorize_spell_from_item(client, 9700).await,
                "class {class}"
            );
            assert!(!s.train_discipline(client, 9701).await, "class {class}");
        }
        assert_eq!(class_bit(1), 1);
        assert_eq!(class_bit(16), 0x8000);
        // the control: a warrior learns the discipline
        s.entity.clients.get_mut(&client).unwrap().class_ = 1;
        assert!(s.train_discipline(client, 9701).await);
    }

    /// `Spells:AllowSpellMemorizeFromItem` and the guard rules of the tome and scroll clicks: a scroll is only
    /// learned from the click under the rule; with `Skills:RequireTomeHandin` a tome is not learned by it.
    #[tokio::test]
    async fn a_scroll_click_scribes_only_under_the_rule() {
        let (mut s, client, _npc) = zone_fixture();
        let mut sp = crate::spell_effects::tests::spell(700, 254, 1, 0, false);
        sp.formula.classes = [1; 16];
        s.spells.insert_for_test(sp);
        s.entity.clients.get_mut(&client).unwrap().class_ = 1;
        s.entity.clients.get_mut(&client).unwrap().pp.spell_book =
            [u32::MAX; crate::zonedb::SPELLBOOK_SIZE];
        scroll(&mut s, client, 23, 9700, "Spell: Test", 700);
        s.click_spell_item(client, 23, 9700).await;
        assert!(
            !{
                let b = s.entity.clients[&client].pp.spell_book;
                b.contains(&700)
            },
            "off by default"
        );
        s.rules.set("Spells:AllowSpellMemorizeFromItem", "true");
        // the item data is not in the (dead) database: only the guards before it can run here
        s.click_spell_item(client, 23, 9700).await;
        assert!(
            s.entity.clients[&client].items.inv.get(23).is_none(),
            "the scroll is used up"
        );
    }
}
