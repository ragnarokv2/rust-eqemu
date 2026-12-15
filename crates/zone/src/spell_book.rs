//! The spell book and the spell gems (zone/client_process.cpp OPMemorizeSpell, spells.cpp
//! Client::MemSpell/UnmemSpell/ScribeSpell, client.cpp Client::MemorizeSpell): the client scribes a scroll
//! from the cursor, memorizes a book spell into a gem and forgets a gem; the server answers with the
//! same `OP_MemorizeSpell` so the client's book and gems follow, saves the rows and the character.

use eq_db_repos::tables::character_memmed_spells::CharacterMemmedSpells;

use crate::Server;
use crate::inventory_profile::invslot;
use crate::worldserver::chat::RED;

pub const SPELL_GEM_COUNT: usize = 12;
/// memSpellScribing / memSpellMemorize / memSpellForget / memSpellSpellbar
pub const MEM_SCRIBING: u32 = 0;
pub const MEM_MEMORIZE: u32 = 1;
pub const MEM_FORGET: u32 = 2;
/// SPELL_LEVEL_TO_LOW and CANNOT_USE_ITEM
const SPELL_LEVEL_TO_LOW: u32 = 12048;
const CANNOT_USE_ITEM: u32 = 181;

impl Server {
    /// Client::MemorizeSpell: the book/gem change goes to the client.
    pub(crate) fn send_memorize_spell(&mut self, id: u16, slot: u32, spell_id: u32, scribing: u32) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut p = slot.to_le_bytes().to_vec();
        p.extend(spell_id.to_le_bytes());
        p.extend(scribing.to_le_bytes());
        p.extend(0u32.to_le_bytes());
        c.queue(eq_rof2::ops::OP_MemorizeSpell, p);
        // EVENT_SCRIBE_SPELL / EVENT_MEMORIZE_SPELL / EVENT_UNMEMORIZE_SPELL: "slot spell_id"
        let event = match scribing {
            MEM_SCRIBING => Some(crate::quest::Event::ScribeSpell),
            MEM_MEMORIZE => Some(crate::quest::Event::MemorizeSpell),
            MEM_FORGET => Some(crate::quest::Event::UnmemorizeSpell),
            _ => None,
        };
        if let Some(event) = event {
            self.quest_event_player(event, id, &format!("{slot} {spell_id}"));
        }
    }

    /// Client::FindEmptyMemSlot: the first gem without a valid spell
    pub(crate) fn find_empty_mem_slot(&self, id: u16) -> Option<usize> {
        let c = self.entity.clients.get(&id)?;
        (0..SPELL_GEM_COUNT).find(|&g| !self.spells.is_valid(c.pp.mem_spells[g]))
    }

    /// Client::FindMemmedSpellBySpellID: the gem that holds the spell
    pub(crate) fn find_memmed_spell(&self, id: u16, spell_id: u16) -> Option<usize> {
        let c = self.entity.clients.get(&id)?;
        (0..SPELL_GEM_COUNT).find(|&g| c.pp.mem_spells[g] == u32::from(spell_id))
    }

    async fn db_save_memmed(&self, id: u16, slot: usize, spell_id: u16) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        crate::db::ok(
            self.db
                .repo::<CharacterMemmedSpells>()
                .replace_one(
                    &mut conn,
                    &CharacterMemmedSpells {
                        id: cid,
                        slot_id: slot as u16,
                        spell_id,
                    },
                )
                .await,
            "SaveCharacterMemorizedSpell",
        );
    }

    pub(crate) async fn db_delete_memmed(&self, id: u16, slot: usize) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        crate::db::ok(
            self.db
                .repo::<CharacterMemmedSpells>()
                .delete_where(&mut conn, &format!("id = {cid} AND slot_id = {slot}"))
                .await,
            "DeleteCharacterMemorizedSpell",
        );
    }

    /// Client::MemSpell(spell_id, slot, update_client = true)
    pub(crate) async fn client_mem_spell(&mut self, id: u16, spell_id: u16, slot: usize) {
        if slot >= SPELL_GEM_COUNT {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if self.spells.is_valid(c.pp.mem_spells[slot]) {
            self.client_unmem_spell(id, slot).await;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.pp.mem_spells[slot] = u32::from(spell_id);
        self.db_save_memmed(id, slot, spell_id).await;
        self.send_memorize_spell(id, slot as u32, u32::from(spell_id), MEM_MEMORIZE);
    }

    /// Client::UnmemSpell(slot, update_client = true)
    pub(crate) async fn client_unmem_spell(&mut self, id: u16, slot: usize) {
        if slot >= SPELL_GEM_COUNT {
            return;
        }
        let Some(spell) = self.entity.clients.get(&id).map(|c| c.pp.mem_spells[slot]) else {
            return;
        };
        self.db_delete_memmed(id, slot).await;
        self.send_memorize_spell(id, slot as u32, spell, MEM_FORGET);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.pp.mem_spells[slot] = u32::MAX;
        }
    }

    /// Client::ScribeSpell(spell_id, slot, update_client = true, defer_save = false)
    pub(crate) async fn client_scribe_spell(&mut self, id: u16, spell_id: u16, slot: usize) {
        if slot >= crate::zonedb::SPELLBOOK_SIZE {
            return;
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.pp.spell_book[slot] != u32::MAX)
        {
            self.client_unscribe_spell(id, slot);
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.pp.spell_book[slot] = u32::from(spell_id);
        self.save_spells(id).await;
        self.send_memorize_spell(id, slot as u32, u32::from(spell_id), MEM_SCRIBING);
    }

    /// Handle_OP_MemorizeSpell (Client::OPMemorizeSpell)
    pub(crate) async fn handle_memorize_spell(&mut self, id: u16, d: &[u8]) {
        self.cheat_check_mem_timer(id);
        if d.len() != 16 {
            return;
        }
        let word = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
        let (slot, spell_id, scribing) = (word(0) as usize, word(1), word(2));
        let valid = u16::try_from(spell_id)
            .ok()
            .filter(|&s| self.spells.is_valid(u32::from(s)));
        let Some(spell) = valid else {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    RED,
                    &format!("Spell ID {spell_id} does not exist or is invalid."),
                );
            }
            return;
        };
        let Some(entry) = self.spells.get(spell).cloned() else {
            return;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let class = c.class_;
        let need = usize::from(class)
            .checked_sub(1)
            .and_then(|i| entry.formula.classes.get(i))
            .copied();
        if scribing != MEM_FORGET
            && (!(1..=16).contains(&class) || need.is_none_or(|n| c.level < n))
        {
            let lvl = need.unwrap_or(255).to_string();
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string_args(
                    RED,
                    SPELL_LEVEL_TO_LOW,
                    &[lvl.as_bytes(), entry.name.as_bytes()],
                );
            }
            return;
        }
        match scribing {
            MEM_SCRIBING => {
                let (race, class, mask) = (c.race, c.class_, c.class_mask);
                let Some(inst) = c
                    .items
                    .inv
                    .get(invslot::slotCursor)
                    .filter(|i| i.item.ItemClass == 0)
                else {
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.message(
                            RED,
                            "Scribing a spell without an Item Instance on your cursor?",
                        );
                    }
                    return;
                };
                if self.rules.b("Character:RestrictSpellScribing")
                    && !inst.is_equipable_by(race, u16::from(class), mask)
                {
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.message_string(RED, CANNOT_USE_ITEM);
                    }
                    return;
                }
                if inst.item.Scroll.Effect == spell_id as i32 {
                    self.client_scribe_spell(id, spell, slot).await;
                    self.delete_item_in_inventory(id, invslot::slotCursor, 1, true, true)
                        .await;
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(
                        RED,
                        "Scribing spell: Item Instance exists but item does not or spell ids do not match.",
                    );
                }
            }
            MEM_MEMORIZE => {
                if self.entity.clients.get(&id).is_some_and(|c| {
                    let book = c.pp.spell_book;
                    book.contains(&spell_id)
                }) {
                    self.client_mem_spell(id, spell, slot).await;
                } else {
                    self.pe_possible_hack(
                        id,
                        &format!(
                            "OP_MemorizeSpell [{spell_id}] but we don't have this spell scribed"
                        ),
                    );
                }
            }
            MEM_FORGET => self.client_unmem_spell(id, slot).await,
            _ => {}
        }
        self.client_save_character_data(id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials, test_item};
    use eq_db_repos::tables::spells_new::SpellsNew;

    const SPELL: u32 = 10;

    fn fixture() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), SPELL as u16);
        sp.formula.classes[0] = 5;
        sp.formula.effect_id = [254; 12];
        s.spells.insert_for_test(sp);
        s.spells.records = 11;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Scribe".to_vec();
        c.class_ = 1;
        c.level = 10;
        c.pp.spell_book = [u32::MAX; crate::zonedb::SPELLBOOK_SIZE];
        c.pp.mem_spells = [u32::MAX; SPELL_GEM_COUNT];
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn request(slot: u32, spell: u32, scribing: u32) -> Vec<u8> {
        [slot, spell, scribing, 0]
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect()
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (hit, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.outbox)
            .into_iter()
            .partition(|(o, _)| *o == op);
        c.outbox = rest;
        hit.into_iter().map(|(_, d)| d).collect()
    }

    #[tokio::test]
    async fn scribing_the_scroll_on_the_cursor_fills_the_book_and_takes_the_scroll() {
        let (mut s, id) = fixture();
        let scroll = test_item(500, |d| d.Scroll.Effect = SPELL as i32);
        let mut serials = Serials::default();
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .items
            .inv
            .push_cursor(ItemInstance::new(scroll, 1, &mut serials));
        // a scroll of another spell is refused and stays
        s.handle_memorize_spell(id, &request(3, 11, MEM_SCRIBING))
            .await;
        assert_eq!({ s.entity.clients[&id].pp.spell_book }[3], u32::MAX);
        // the right one
        s.handle_memorize_spell(id, &request(3, SPELL, MEM_SCRIBING))
            .await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.spell_book }[3], SPELL);
        assert!(
            c.items.inv.get(invslot::slotCursor).is_none(),
            "the scroll is used up"
        );
        // the client is told the book entry
        let m = sent(&mut s, id, eq_rof2::ops::OP_MemorizeSpell);
        assert_eq!(m, vec![request(3, SPELL, MEM_SCRIBING)]);
    }

    #[tokio::test]
    async fn memorize_needs_a_scribed_spell_and_forget_empties_the_gem() {
        let (mut s, id) = fixture();
        s.handle_memorize_spell(id, &request(0, SPELL, MEM_MEMORIZE))
            .await;
        assert_eq!(
            { s.entity.clients[&id].pp.mem_spells }[0],
            u32::MAX,
            "not in the book"
        );
        s.entity.clients.get_mut(&id).unwrap().pp.spell_book[7] = SPELL;
        s.handle_memorize_spell(id, &request(0, SPELL, MEM_MEMORIZE))
            .await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[0], SPELL);
        assert_eq!(sent(&mut s, id, eq_rof2::ops::OP_MemorizeSpell).len(), 1);
        assert_eq!(s.find_memmed_spell(id, SPELL as u16), Some(0));
        s.handle_memorize_spell(id, &request(0, SPELL, MEM_FORGET))
            .await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[0], u32::MAX);
        assert_eq!(
            sent(&mut s, id, eq_rof2::ops::OP_MemorizeSpell),
            vec![request(0, SPELL, MEM_FORGET)]
        );
    }

    #[tokio::test]
    async fn a_scroll_above_the_level_is_refused() {
        let (mut s, id) = fixture();
        s.entity.clients.get_mut(&id).unwrap().level = 4;
        s.handle_memorize_spell(id, &request(0, SPELL, MEM_MEMORIZE))
            .await;
        assert_eq!({ s.entity.clients[&id].pp.mem_spells }[0], u32::MAX);
        assert_eq!(
            sent(&mut s, id, eq_rof2::ops::OP_SimpleMessage).len()
                + sent(&mut s, id, eq_rof2::ops::OP_FormattedMessage).len(),
            1
        );
    }
}
