//! The pet of a bot: `Bot::LoadPet`, `Bot::SavePet` and `Bot::DeletePet` (zone/bot.cpp:1516-1655) on
//! `pet_db` (the `bot_pets*` rows) and `Server::make_powered_pet` (`Bot::MakePet` is `Mob::MakePet`).

use super::pet_db::{self, EQUIPMENT_COUNT, PET_BUFF_COUNT, SavedBotPet};
use crate::Server;
use crate::pets::{SavedPet, pet_type};
use crate::spell_cures::calculate_counters;

/// `Class::Wizard`
const CLASS_WIZARD: u8 = 12;
/// `SpellEffect::Familiar`
const SE_FAMILIAR: i32 = 108;
/// `Chat::White`
const CHAT_WHITE: u32 = 0;

/// What `BotDatabase::LoadPetBuffs` and `LoadPetItems` hand `NPC::SetPetState`: the buffs in row order from slot
/// 0 with the counters of the spell (poison, disease, curse, corruption: the first that has any), no bard
/// modifier (the arrays are zeroed), and the equipment by slot.
pub(crate) fn saved_pet_for_state(
    p: &SavedBotPet,
    spell_of: impl Fn(u32) -> Option<u32>,
) -> SavedPet {
    SavedPet {
        buffs: p
            .buffs
            .iter()
            .take(PET_BUFF_COUNT)
            .enumerate()
            .map(|(i, &(spell, level, duration))| {
                (
                    i as u16,
                    spell as u16,
                    level as u8,
                    duration as i32,
                    spell_of(spell).unwrap_or(0) as i32,
                    0,
                )
            })
            .collect(),
        items: p
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| **i != 0)
            .map(|(slot, &i)| (slot as u8, i))
            .collect(),
        ..Default::default()
    }
}

/// `NPC::GetPetState` as `Bot::SavePet` hands it to `BotDatabase::SavePetStats / SavePetBuffs / SavePetItems`:
/// the equipment by slot and the buffs with a spell (`SavePetBuffs` skips the others).
pub(crate) fn bot_pet_to_save(state: &SavedPet, mana: i64, hp: i64) -> SavedBotPet {
    let mut items = [0u32; EQUIPMENT_COUNT];
    for &(slot, item) in &state.items {
        if let Some(i) = items.get_mut(usize::from(slot)) {
            *i = item;
        }
    }
    SavedBotPet {
        name: state.name.clone(),
        mana,
        hp,
        spell_id: u32::from(state.spell_id),
        buffs: state
            .buffs
            .iter()
            .map(|&(_, spell, level, tics, _, _)| (u32::from(spell), u32::from(level), tics as u32))
            .collect(),
        items,
    }
}

impl Server {
    /// `IsValidSpell(spell_id)` (common/spdat.cpp:951)
    fn spell_is_valid(&self, spell_id: u32) -> bool {
        spell_id >= 2
            && spell_id < self.spells.records
            && u16::try_from(spell_id)
                .ok()
                .and_then(|id| self.spells.get(id))
                .is_some_and(|s| !s.name.is_empty())
    }

    /// `Bot::LoadPet`: a wizard with a familiar buff gets the familiar back; otherwise the saved pet comes back
    /// with its buffs, equipment, hit points and mana. False for no owner, an invalid saved spell (the rows are
    /// deleted and the owner told) or a pet that could not be made.
    pub(crate) async fn bot_load_pet(&mut self, bot: u16) -> bool {
        if self.pet_of(bot).is_some() {
            return true;
        }
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        let (bot_id, Some(owner)) = (b.bot_id, b.owner) else {
            return false;
        };
        if n.class_ == CLASS_WIZARD {
            let familiar = n
                .mob
                .buffs
                .slots
                .iter()
                .flatten()
                .filter_map(|bf| self.spells.get(bf.row.spell_id))
                .find(|s| s.formula.effect_id.contains(&SE_FAMILIAR))
                .map(|s| (s.id, s.teleport_zone.clone()));
            if let Some((id, zone)) = familiar {
                self.make_powered_pet(bot, id, &zone, -1, None, 0.0).await;
                return true;
            }
        }
        // LoadPetIndex: no row is "no pet" (true), as is a failed read here
        let Some(saved) = pet_db::load_pet(&self.db, bot_id).await else {
            return true;
        };
        if !self.spell_is_valid(saved.spell_id) {
            let name = self.bot_name_of(bot);
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(CHAT_WHITE, &format!("Invalid spell id for {name}'s pet"));
            }
            self.bot_delete_pet(bot).await;
            return false;
        }
        let spell_id = saved.spell_id as u16;
        let Some(teleport_zone) = self.spells.get(spell_id).map(|s| s.teleport_zone.clone()) else {
            return false;
        };
        let name = eq_db_repos::latin1_encode(&saved.name);
        let made = self
            .make_powered_pet(bot, spell_id, &teleport_zone, -1, Some(&name), 0.0)
            .await;
        // Fixed vs C++: `GetPet()->IsNPC()` is a null dereference when MakePet made no pet; the saved rows stay
        let Some(pet) = made else {
            return false;
        };
        let state = saved_pet_for_state(&saved, |s| {
            u16::try_from(s)
                .ok()
                .and_then(|id| self.spells.get(id))
                .map(|s| calculate_counters(s))
        });
        self.set_pet_state(pet, &state);
        // CalcBonuses, SetHP, SetMana
        self.recalculate_buffs(pet);
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            n.current_hp = saved.hp.clamp(0, n.max_hp);
            n.mana = saved.mana.clamp(0, n.max_mana.max(0));
        }
        true
    }

    /// `Bot::SavePet`: nothing to save is success (no pet, or a familiar); a pet with no valid spell or a bot with
    /// no owner is a failure; else the rows are written (`pet_db::save_pet`).
    pub(crate) async fn bot_save_pet(&mut self, bot: u16) -> bool {
        let Some(pet) = self.pet_of(bot) else {
            return true;
        };
        let Some(p) = self.entity.npcs.get(&pet).and_then(|n| n.pet.as_ref()) else {
            return true;
        };
        if p.pet_type == pet_type::FAMILIAR {
            return true;
        }
        if p.spell_id == 0 || !self.spell_is_valid(u32::from(p.spell_id)) {
            return false;
        }
        let Some(b) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .filter(|b| b.owner.is_some())
        else {
            return false;
        };
        let bot_id = b.bot_id;
        let Some(state) = self.pet_state_of(bot) else {
            return false;
        };
        let (mana, hp) = self
            .entity
            .npcs
            .get(&pet)
            .map_or((0, 0), |n| (n.mana, n.current_hp));
        let saved = bot_pet_to_save(&state, mana, hp);
        pet_db::save_pet(&self.db, bot_id, &saved, &self.spells).await
    }

    /// `Bot::DeletePet`: the rows go (`DeletePetItems`, `DeletePetBuffs`, `DeletePetStats`), then the live pet
    /// is let go: its owner link is cleared and the bot has no pet (it is not depopped, as upstream).
    pub(crate) async fn bot_delete_pet(&mut self, bot: u16) -> bool {
        let Some(b) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .filter(|b| b.owner.is_some())
        else {
            return false;
        };
        if !pet_db::delete_pet(&self.db, b.bot_id).await {
            return false;
        }
        self.bot_orphan_pet(bot);
        true
    }

    /// `pet_inst->SetOwnerID(0); SetPet(nullptr)`
    pub(crate) fn bot_orphan_pet(&mut self, bot: u16) {
        if let Some(pet) = self.pet_of(bot)
            && let Some(n) = self.entity.npcs.get_mut(&pet)
        {
            n.pet = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// bot.cpp:1516-1650: the saved pet's buffs go back in row order from slot 0 with the spell's counters and
    /// no bard modifier, the equipment by slot; the pet's state goes out as the rows `SavePetBuffs` and
    /// `SavePetItems` write.
    #[test]
    fn a_saved_pet_converts_both_ways() {
        let mut p = SavedBotPet {
            name: "Warbot`s_pet".into(),
            mana: 5,
            hp: 9,
            spell_id: 2,
            buffs: vec![(10, 30, 100), (11, 0, u32::MAX)],
            ..Default::default()
        };
        p.items[0] = 55;
        p.items[4] = 66;
        let s = saved_pet_for_state(&p, |id| Some(id * 2));
        assert_eq!(
            s.buffs,
            vec![(0, 10, 30, 100, 20, 0), (1, 11, 0, -1, 22, 0)]
        );
        assert_eq!(s.items, vec![(0, 55), (4, 66)]);
        let back = bot_pet_to_save(
            &SavedPet {
                name: "Gobbler".into(),
                spell_id: 2,
                buffs: s.buffs,
                items: s.items,
                ..Default::default()
            },
            7,
            8,
        );
        assert_eq!((back.mana, back.hp, back.spell_id), (7, 8, 2));
        assert_eq!(back.buffs, vec![(10, 30, 100), (11, 0, u32::MAX)]);
        assert_eq!((back.items[0], back.items[4], back.items[1]), (55, 66, 0));
    }
    /// bot.cpp:1516-1650 through a scratch copy of the tables: a bot's summoned pet is a bot's (not a client's, not
    /// an NPC's), is saved by `Bot::Save` with its buffs, hit points and mana, goes with the bot's depop, and
    /// `LoadPet` makes it again; an invalid saved spell is reported and its rows deleted; a client's pet rows are
    /// not touched.
    #[tokio::test]
    async fn a_bots_pet_is_saved_and_made_again() {
        use crate::bot::spells::casting::tests::world;
        use crate::buffs::Buff;
        use crate::spell_effects::tests::spell;
        let tables: &[(&str, &str)] = &[
            ("pets", ""),
            ("pets_equipmentset", ""),
            ("pets_equipmentset_entries", ""),
            ("pets_beastlord_data", ""),
            ("npc_types", ""),
            ("npc_types_tint", ""),
        ];
        crate::itest::with_scratch(tables, |db| async move {
            let prefix = db.t("");
            for t in eq_db_repos::bot_scratch::tables() {
                db.raw(&format!("DROP TABLE IF EXISTS `{prefix}{t}`")).await;
            }
            for q in eq_db_repos::bot_scratch::statements(&prefix) {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            let (mut s, bot, _npc, owner) = world().await;
            s.db = db.clone();
            for q in [
                format!("INSERT INTO {prefix}npc_types (id,name,level,race,class,hp,mindmg,maxdmg,attack_delay,Accuracy,npc_faction_id,bodytype,size,mana) VALUES (2,'Pet_Base',5,42,1,5000,10,15,8,10000,0,1,6,100)"),
                format!("INSERT INTO {prefix}pets (type,petpower,npcID,temp,petcontrol,petnaming,monsterflag,equipmentset) VALUES ('zz_botpet',0,2,0,2,0,0,-1)"),
            ] {
                assert!(db.raw_ok(&q).await.is_some(), "{q}");
            }
            s.spells.records = 1000;
            let mut pet_spell = spell(911, 33, 1, 0, false);
            pet_spell.name = "Bot pet".into();
            pet_spell.teleport_zone = "zz_botpet".into();
            s.spells.insert_for_test(pet_spell.clone());
            let mut buff = spell(912, 0, 10, 0, false);
            buff.name = "Pet buff".into();
            s.spells.insert_for_test(buff);

            // SE_SummonPet on the bot: Mob::MakePet for a bot owner
            s.summon_pet_effect(bot, &pet_spell).await;
            let pet = s.pet_of(bot).expect("the bot has a pet");
            let st = s.entity.npcs[&pet].pet.as_ref().unwrap().clone();
            assert!(st.owner_bot && st.owner_npc && st.owner == bot && st.spell_id == 911);
            assert!(s.pet_of(owner).is_none());
            let pet_name = s.entity.npcs[&pet].name.clone();
            assert!(String::from_utf8_lossy(&pet_name).contains("`s_pet"));
            {
                let n = s.entity.npcs.get_mut(&pet).unwrap();
                n.current_hp = 33;
                n.mana = 4;
                n.max_mana = 100;
                n.buffs.slots.resize_with(1, || None);
                n.buffs.slots[0] = Some(Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: 912,
                        caster_level: 20,
                        ticsremaining: 50,
                        ..Default::default()
                    },
                    caster: 0,
                });
            }
            // Bot::Save: SavePet
            assert!(s.bot_save_pet(bot).await);
            let back = pet_db::load_pet(&db, 7).await.unwrap();
            assert_eq!((back.spell_id, back.hp, back.mana), (911, 33, 4));
            assert_eq!(back.buffs, vec![(912, 20, 50)]);
            assert_eq!(back.name, eq_db_repos::latin1_decode(&pet_name));

            // Bot::Depop: the pet goes with the bot
            s.bot_depop(bot);
            assert!(s.entity.npcs[&pet].p_depop);
            s.entity.npcs.get_mut(&pet).unwrap().pet = None;
            s.entity.npcs.get_mut(&bot).unwrap().p_depop = false;
            assert!(s.pet_of(bot).is_none());
            // Bot::LoadPet: made again with the buff, hit points and mana; it has the bot's name again
            s.entity.npcs.get_mut(&bot).unwrap().bot.as_deref_mut().unwrap().owner = Some(owner);
            assert!(s.bot_load_pet(bot).await);
            let pet = s.pet_of(bot).expect("the saved pet came back");
            let n = &s.entity.npcs[&pet];
            // SetMana is capped at the max mana, which a pet with no spell list does not have
            assert_eq!((n.current_hp, n.mana), (33, 0));
            // the saved name loses its number and is made unique again (the depopped pet still has 000)
            assert_eq!(n.name, b"Warbot`s_pet001".to_vec());
            assert_eq!(
                n.buffs.slots.first().and_then(|b| b.as_ref()).map(|b| b.row.spell_id),
                Some(912)
            );
            // a bot that has a pet loads nothing
            assert!(s.bot_load_pet(bot).await);

            // an invalid saved spell: the owner is told, the rows are deleted
            let mut bad = back.clone();
            bad.spell_id = 5;
            assert!(pet_db::save_pet(&db, 7, &bad, &s.spells).await);
            s.entity.npcs.get_mut(&pet).unwrap().pet = None;
            s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
            assert!(!s.bot_load_pet(bot).await);
            assert!(pet_db::load_pet(&db, 7).await.is_none());
            let said = s.entity.clients[&owner]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(14).any(|w| w == b"Invalid spell "));
            assert!(said);
        })
        .await;
    }
}
