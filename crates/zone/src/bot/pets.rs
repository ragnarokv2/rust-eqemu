//! The pet of a bot: `Bot::LoadPet`, `Bot::SavePet` and `Bot::DeletePet` (zone/bot.cpp:1516-1655) on
//! `pet_db` (the `bot_pets*` rows) and `Server::make_powered_pet` (`Bot::MakePet` is `Mob::MakePet`).

use super::pet_db::{self, EQUIPMENT_COUNT, PET_BUFF_COUNT, SavedBotPet};
use super::spells::selectors::BotSpellPick;
use super::spells::types as t;
use crate::Server;
use crate::pets::{SavedPet, pet_type};
use crate::spell_cures::calculate_counters;

/// `Class::Wizard`
const CLASS_WIZARD: u8 = 12;
/// `SpellEffect::Familiar`
const SE_FAMILIAR: i32 = 108;
/// `Chat::White`
const CHAT_WHITE: u32 = 0;
/// `SpellEffect::SummonPet`
const SE_SUMMON_PET: i32 = 33;
/// `Class::Magician`
const CLASS_MAGICIAN: u8 = 13;
/// `bot.h:43`: the `^petsettype` ids
const SUM_WATER: u8 = 1;
const SUM_FIRE: u8 = 2;
const SUM_AIR: u8 = 3;
const SUM_EARTH: u8 = 4;
const MONSTER_SUM: u8 = 5;
const SUM_MAGE_MULTI_ELEMENT: u8 = 6;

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
        self.set_pet_state(pet, &state).await;
        // CalcBonuses, SetHP, SetMana
        self.recalculate_buffs(pet);
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            n.current_hp = saved.hp.clamp(0, n.max_hp.max(0));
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

    /// `Bot::HasControllablePet(ranks_required)` (bot.cpp:13475): a pet, and for an enchanter's animation pet the
    /// Animation Empathy AA at that rank (`BotAnimEmpathy`: Guard 1, Attack 2, BackOff 3). Bot AAs come with
    /// `Bot::LoadAAs`; until then an enchanter's animation pet is not controllable.
    pub(crate) fn bot_has_controllable_pet(&self, bot: u16, ranks_required: u8) -> bool {
        const ENCHANTER: u8 = 14;
        /// `aaAnimationEmpathy`
        const AA_ANIMATION_EMPATHY: u32 = 580;
        let Some(pet) = self.pet_of(bot) else {
            return false;
        };
        self.entity
            .npcs
            .get(&bot)
            .is_some_and(|n| n.class_ != ENCHANTER)
            || self
                .entity
                .npcs
                .get(&pet)
                .and_then(|p| p.pet.as_ref())
                .is_some_and(|p| p.pet_type != pet_type::ANIMATION)
            || self.aa_ranks_of(bot, AA_ANIMATION_EMPATHY) >= i64::from(ranks_required)
    }

    /// What the AI of a bot orders its pet (the `GetPet()` lines of bot.cpp: `AI_Process`, `SetOwnerTarget`,
    /// `BotPullerProcess`, `PullingFlagChecks`, `ReturningFlagChecks`, `IsValidTarget`, `TryAutoDefend`): a bot with
    /// no pet, or whose pet would not obey (`HasControllablePet`), does nothing.
    pub(crate) fn bot_pet_order(&mut self, bot: u16, order: crate::bot::process::PetAi) {
        use crate::bot::process::PetAi;
        use crate::pets::PetOrder;
        let Some(pet) = self.pet_of(bot) else {
            return;
        };
        // BotAnimEmpathy: Guard 1, Attack 2, BackOff 3
        let controls = |s: &Self, ranks: u8| s.bot_has_controllable_pet(bot, ranks);
        let bot_position = self.entity.npcs.get(&bot).map(|n| n.position);
        let wipe = |s: &mut Self| {
            if let Some(n) = s.entity.npcs.get_mut(&pet) {
                n.combat.hate = Default::default();
                n.combat.target = None;
            }
        };
        match order {
            PetAi::Follow | PetAi::FollowClearGuard => {
                if let Some(n) = self.entity.npcs.get_mut(&pet) {
                    if let Some(p) = n.pet.as_mut() {
                        p.order = PetOrder::Follow;
                    }
                    if order == PetAi::FollowClearGuard {
                        // SaveGuardSpot(true)
                        n.guard_point = [0.0; 4];
                    }
                }
            }
            PetAi::BackOff => {
                if controls(self, 3) {
                    wipe(self);
                }
            }
            PetAi::StandDown => wipe(self),
            PetAi::Attack(t) | PetAi::Assist(t) => {
                if controls(self, 2) {
                    if matches!(order, PetAi::Attack(_)) {
                        wipe(self);
                    }
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        n.combat.hate.add(t, 1, 0);
                        n.combat.target = Some(t);
                    }
                }
            }
            PetAi::Target(t) => {
                if controls(self, 2)
                    && let Some(n) = self.entity.npcs.get_mut(&pet)
                {
                    n.combat.target = Some(t);
                }
            }
            PetAi::Drop(t) => {
                if let Some(n) = self.entity.npcs.get_mut(&pet) {
                    n.combat.hate.remove(t);
                    n.combat.target = None;
                }
            }
            PetAi::PullHated(t) => {
                if controls(self, 3) {
                    wipe(self);
                } else if let Some(n) = self.entity.npcs.get_mut(&pet) {
                    n.combat.hate.add(t, 1, 0);
                    n.combat.target = Some(t);
                }
            }
            PetAi::PullGuard => {
                wipe(self);
                if controls(self, 1)
                    && let Some(mut at) = bot_position
                    && let Some(n) = self.entity.npcs.get_mut(&pet)
                {
                    // SaveGuardSpot(pos): the heading of 0 is made 0.0001 ("IsGuarding" is a heading that is not 0)
                    if at[3] == 0.0 {
                        at[3] = 0.0001;
                    }
                    n.guard_point = at;
                    if let Some(p) = n.pet.as_mut() {
                        p.order = PetOrder::Guard;
                    }
                }
            }
        }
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

impl Server {
    /// `Bot::GetBotSpellsBySpellType(caster, spell_type)` (botspellsai.cpp:1004): the valid, ready spells of the type,
    /// from the end of the list.
    pub(crate) fn bot_spells_by_spell_type(
        &mut self,
        bot: u16,
        spell_type: u16,
    ) -> Vec<BotSpellPick> {
        let Some((list, has_owner, has_los)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .filter(|b| b.spell_ai.has_spells())
            .map(|b| {
                (
                    b.spell_ai.spells_of_type(spell_type).to_vec(),
                    b.owner.is_some(),
                    b.spell_ai.has_los,
                )
            })
        else {
            return vec![];
        };
        let mut result = vec![];
        if !has_owner {
            return result;
        }
        for e in list.iter().rev() {
            let id = e.spell.spellid;
            let Some(spell) = self.spells.get(id).cloned() else {
                continue;
            };
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            let type_ok = e.spell.r#type == u32::from(spell_type)
                || e.spell.r#type == u32::from(t::parent_type(spell_type));
            let valid_type = self.with_spell_ctx(|c| {
                super::spells::spdat::is_valid_spell_type_by_spell_id(spell_type, &spell, c)
            });
            if self.bot_check_spell_recast_timer(bot, id) && type_ok && valid_type {
                result.push(BotSpellPick {
                    spell_id: id,
                    spell_index: e.index,
                    mana_cost: e.spell.manacost,
                });
            }
        }
        result
    }

    /// `Bot::GetBotMagicianPetType(caster)` (botspellsai.cpp:1572): the `teleport_zone` prefix of the pet spells the
    /// magician may cast: the one it was told to (`^petsettype`), else a random element it has the level for, or
    /// the epic pet when the rules allow it. Empty for none.
    pub(crate) fn bot_magician_pet_type(&mut self, bot: u16) -> String {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return String::new();
        };
        let Some(b) = n.bot.as_deref() else {
            return String::new();
        };
        let (pet_type, level) = (b.base_settings.pet_chooser_id, n.level);
        let mut epic_name = self.rules.s("Bots:EpicPetSpellName").to_string();
        if epic_name.is_empty() {
            epic_name = "SumMageMultiElement".into();
        }
        let mut epic_allowed = false;
        if self.rules.b("Bots:AllowMagicianEpicPet")
            && i32::from(level) >= self.rules.i("Bots:AllowMagicianEpicPetLevel")
        {
            let item = self.rules.i("Bots:RequiredMagicianEpicPetItemID");
            // HasBotItem: a worn item of that id
            epic_allowed = item == 0
                || b.worn
                    .iter()
                    .any(|w| i64::from(w.item.ID) == i64::from(item));
        }
        if pet_type > 0 {
            return match pet_type {
                SUM_WATER => "SumWater".into(),
                SUM_FIRE => "SumFire".into(),
                SUM_AIR => "SumAir".into(),
                SUM_EARTH => "SumEarth".into(),
                MONSTER_SUM => "MonsterSum".into(),
                SUM_MAGE_MULTI_ELEMENT if epic_allowed => epic_name,
                SUM_MAGE_MULTI_ELEMENT => {
                    if let Some(b) = self
                        .entity
                        .npcs
                        .get_mut(&bot)
                        .and_then(|n| n.bot.as_deref_mut())
                    {
                        b.base_settings.pet_chooser_id = 0;
                    }
                    String::new()
                }
                _ => String::new(),
            };
        }
        // the lowest Magician level of each kind of pet in the bot's Pet list
        let mut min = [255u8; 6]; // air, fire, water, earth, monster, epic
        for s in self.bot_spells_by_spell_type(bot, t::PET) {
            let Some(sp) = self.spells.get(s.spell_id) else {
                continue;
            };
            if !sp.formula.effect_id.contains(&SE_SUMMON_PET) {
                continue;
            }
            let lvl = sp.formula.classes[usize::from(CLASS_MAGICIAN) - 1];
            let z = sp.teleport_zone.as_str();
            let slot = if z.starts_with("SumWater") {
                2
            } else if z.starts_with("SumFire") {
                1
            } else if z.starts_with("SumAir") {
                0
            } else if z.starts_with("SumEarth") {
                3
            } else if z.starts_with("MonsterSum") {
                4
            } else if z.starts_with(&epic_name) {
                5
            } else {
                continue;
            };
            if lvl < min[slot] {
                min[slot] = lvl;
            }
        }
        if epic_allowed {
            let epic_min = i32::from(min[5]).max(self.rules.i("Bots:AllowMagicianEpicPetLevel"));
            return if i32::from(level) >= epic_min {
                epic_name
            } else {
                String::new()
            };
        }
        let mut result = String::new();
        let mut count = 0;
        let mut found = false;
        while count <= 4 && !found {
            let counter = self.zone.as_mut().map_or(1, |z| z.spawns.random.int(1, 4)) as u8;
            let (kind, name) = match counter {
                SUM_WATER => (2, "SumWater"),
                SUM_FIRE => (1, "SumFire"),
                SUM_AIR => (0, "SumAir"),
                SUM_EARTH => (3, "SumEarth"),
                _ => {
                    count += 1;
                    continue;
                }
            };
            if level >= min[kind] {
                result = name.into();
            }
            found = true;
            count += 1;
        }
        result
    }

    /// `Bot::GetBestBotMagicianPetSpell(caster, spell_type)` (botspellsai.cpp:1543): the first SummonPet spell of the
    /// type that is ready and of the kind `GetBotMagicianPetType` names.
    pub(crate) fn bot_magician_pet_spell(&mut self, bot: u16, spell_type: u16) -> BotSpellPick {
        let list = self.bot_spells_for_spell_effect(bot, spell_type, SE_SUMMON_PET);
        let pet_type = self.bot_magician_pet_type(bot);
        for s in list {
            if self.bot_spell_is("is_summon_pet_spell", s.spell_id)
                && self.bot_check_spell_recast_timer(bot, s.spell_id)
                && self
                    .spells
                    .get(s.spell_id)
                    .is_some_and(|sp| sp.teleport_zone.starts_with(&pet_type))
            {
                return s;
            }
        }
        BotSpellPick::default()
    }

    /// `Bot::BotCastPet(tar, bot_class, bot_spell, spell_type)` (botspellsai.cpp:380): a wizard whose familiar buff
    /// is up but whose pet is gone makes it again (and loses the buff when that fails: `bot_make_familiar`, at the
    /// next `Process`); otherwise the pet spell of the class is cast.
    pub(crate) fn bot_cast_pet(&mut self, bot: u16, tar: u16, class: u8, spell_type: u16) -> bool {
        let pick = if class == CLASS_WIZARD {
            let familiar = self.entity.npcs.get(&bot).and_then(|n| {
                n.mob.buffs.slots.iter().enumerate().find_map(|(i, b)| {
                    let id = b.as_ref()?.row.spell_id;
                    self.spells
                        .get(id)?
                        .formula
                        .effect_id
                        .contains(&SE_FAMILIAR)
                        .then_some((id, i))
                })
            });
            if let Some(f) = familiar {
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.process.pending_familiar = Some(f);
                }
                return false;
            }
            self.bot_first_spell_by_type(bot, spell_type)
        } else if class == CLASS_MAGICIAN {
            self.bot_magician_pet_spell(bot, spell_type)
        } else {
            self.bot_first_spell_by_type(bot, spell_type)
        };
        if !self.spell_is_valid(u32::from(pick.spell_id)) {
            return false;
        }
        let Some(spell) = self.spells.get(pick.spell_id).cloned() else {
            return false;
        };
        let has_los = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.has_los);
        if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
            return false;
        }
        if self
            .bot_ai_do_spell_cast(
                bot,
                pick.spell_index as usize,
                tar,
                i32::from(pick.mana_cost),
            )
            .is_none()
        {
            return false;
        }
        self.bot_set_casted_spell_type(bot, spell_type);
        let text = format!("Summoning a pet [{}].", spell.name);
        self.bot_raid_group_say(bot, &text);
        true
    }

    /// The `MakePet(familiar buff)` of `BotCastPet`, then `BuffFadeBySlot` when there is still no pet.
    pub(crate) async fn bot_make_familiar(&mut self, bot: u16, spell: u16, slot: usize) {
        let Some(zone) = self.spells.get(spell).map(|s| s.teleport_zone.clone()) else {
            return;
        };
        if self.pet_of(bot).is_none() {
            self.make_powered_pet(bot, spell, &zone, -1, None, 0.0)
                .await;
        }
        if self.pet_of(bot).is_none() {
            self.fade_spell_buff(bot, slot);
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
    /// A bot whose list holds the given pet spells (id, teleport_zone, magician level); the fixture bot's class is
    /// `class`.
    async fn pet_caster(class: u8, spells: &[(u16, &str, u8)]) -> (Server, u16, u16) {
        use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
        use crate::bot::spells::settings::category as c;
        use crate::spell_effects::tests::spell;
        let (mut s, bot, _npc, owner) = crate::bot::spells::casting::tests::world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        let mut entries = vec![];
        for &(id, zone, level) in spells {
            let mut sp = spell(id, SE_SUMMON_PET, 1, 0, false);
            sp.name = format!("Pet {id}");
            sp.teleport_zone = zone.into();
            sp.formula.mana = 10;
            sp.formula.target_type = 6;
            sp.formula.good_effect = 1;
            sp.formula.classes[usize::from(CLASS_MAGICIAN) - 1] = level;
            s.spells.insert_for_test(sp);
            entries.push(BotSpell {
                spellid: id,
                r#type: u32::from(t::PET),
                manacost: -1,
                priority: 1,
                recast_delay: -1,
                minlevel: 1,
                maxlevel: 255,
                ..Default::default()
            });
        }
        s.spells.records = 1000;
        let lists = BotSpellLists {
            spells: entries,
            ..Default::default()
        };
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.class_ = class;
        n.mob.class_ = class;
        n.mob.mana = 100;
        let b = n.bot.as_deref_mut().unwrap();
        b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
        b.spell_ai.lists = Some(lists);
        b.spell_ai.has_los = true;
        b.spell_ai.set_type_setting(c::SPELL_HOLD, t::PET, 0);
        (s, bot, owner)
    }

    /// botspellsai.cpp:1543-1640: a magician told a pet kind casts only that kind, and `epic` without the rule is
    /// reset to automatic; a level under every kind's minimum has no kind.
    #[tokio::test]
    async fn a_magician_picks_the_kind_of_pet_it_was_told() {
        let (mut s, bot, _) = pet_caster(
            CLASS_MAGICIAN,
            &[
                (970, "SumFire", 1),
                (971, "SumWater", 1),
                (972, "SumEarth", 1),
            ],
        )
        .await;
        let set = |s: &mut Server, v: u8| {
            s.entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .base_settings
                .pet_chooser_id = v;
        };
        set(&mut s, SUM_WATER);
        assert_eq!(s.bot_magician_pet_type(bot), "SumWater");
        assert_eq!(s.bot_magician_pet_spell(bot, t::PET).spell_id, 971);
        set(&mut s, SUM_FIRE);
        assert_eq!(s.bot_magician_pet_spell(bot, t::PET).spell_id, 970);
        // the epic pet is not allowed: the setting goes back to 0
        set(&mut s, SUM_MAGE_MULTI_ELEMENT);
        assert_eq!(s.bot_magician_pet_type(bot), "");
        assert_eq!(
            s.entity.npcs[&bot]
                .bot
                .as_deref()
                .unwrap()
                .base_settings
                .pet_chooser_id,
            0
        );
        // automatic: a random element it has the level for (the spell list has no air spell: none, or one of three)
        for _ in 0..20 {
            let k = s.bot_magician_pet_type(bot);
            assert!(
                ["", "SumFire", "SumWater", "SumEarth", "SumAir"].contains(&k.as_str()),
                "{k}"
            );
        }
    }

    /// botspellsai.cpp:380-433 and 196-202: a bot with a pet spell in its list summons the pet (the cast starts, the
    /// bot says so, the type is remembered); not while it has a pet or is a charmer.
    #[tokio::test]
    async fn a_bot_casts_its_pet_spell_unless_it_has_a_pet() {
        let (mut s, bot, _) = pet_caster(2, &[(970, "SumFire", 1)]).await;
        let mut st = crate::pets::PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_bot = true;
        let mut pet =
            crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
        pet.pet = Some(st);
        let pet = s.add_npc(pet);
        assert!(!s.bot_ai_cast_spell(bot, bot, 100, t::PET, u16::MAX, u16::MAX));
        s.entity.npcs.get_mut(&pet).unwrap().pet = None;
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .orders
            .charmer = true;
        assert!(!s.bot_ai_cast_spell(bot, bot, 100, t::PET, u16::MAX, u16::MAX));
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .orders
            .charmer = false;
        assert!(s.bot_ai_cast_spell(bot, bot, 100, t::PET, u16::MAX, u16::MAX));
        let ai = &s.entity.npcs[&bot].bot.as_deref().unwrap().spell_ai;
        assert_eq!(ai.casted_spell_type, t::PET);
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .unwrap()
                .spell
                .id,
            970
        );
    }

    /// botspellsai.cpp:380-400: a wizard with a familiar buff and no pet makes the familiar again at its next
    /// `Process` (no cast); when no pet comes the buff is faded.
    #[tokio::test]
    async fn a_wizard_with_a_familiar_buff_loses_it_when_no_pet_comes() {
        let (mut s, bot, _) = pet_caster(CLASS_WIZARD, &[]).await;
        let mut fam = crate::spell_effects::tests::spell(980, SE_FAMILIAR, 1, 0, false);
        fam.name = "Familiar".into();
        fam.teleport_zone = "no_such_pet".into();
        s.spells.insert_for_test(fam);
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.mob.buffs.slots.resize_with(2, || None);
            n.mob.buffs.slots[1] = Some(crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 980,
                    caster_level: 20,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        assert!(!s.bot_cast_pet(bot, bot, CLASS_WIZARD, t::PET));
        assert_eq!(
            s.entity.npcs[&bot]
                .bot
                .as_deref()
                .unwrap()
                .process
                .pending_familiar,
            Some((980, 1))
        );
        s.bot_process(bot).await;
        assert!(
            s.entity.npcs[&bot]
                .bot
                .as_deref()
                .unwrap()
                .process
                .pending_familiar
                .is_none()
        );
        assert!(s.entity.npcs[&bot].mob.buffs.slots[1].is_none());
    }
    /// NPC::PetOnSpawn: the pet of a bot is `IsPetOwnerBot` and `IsPetOwnerOfClientBot`, not `IsPetOwnerNPC`; the
    /// pet of a plain NPC is the other way round.
    #[tokio::test]
    async fn a_bots_pet_is_owned_by_a_bot_for_scripts() {
        let (mut s, bot, npc, _owner) = crate::bot::spells::casting::tests::world().await;
        let add = |s: &mut Server, owner: u16, bot_owner: bool| {
            let mut st = crate::pets::PetState::new(owner, b"X".to_vec(), pet_type::NORMAL, 5, 0);
            st.owner_npc = true;
            st.owner_bot = bot_owner;
            let mut p =
                crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
            p.pet = Some(st);
            s.add_npc(p)
        };
        let (bp, np) = (add(&mut s, bot, true), add(&mut s, npc, false));
        let get = |s: &Server, id: u16, k: &str| s.quest_mob_reads(id, k, [0.0, 0.0]);
        assert_eq!(get(&s, bp, "IsPetOwnerBot"), Some(1.0));
        assert_eq!(get(&s, bp, "IsPetOwnerOfClientBot"), Some(1.0));
        assert_eq!(get(&s, bp, "IsPetOwnerNPC"), Some(0.0));
        assert_eq!(get(&s, np, "IsPetOwnerBot"), Some(0.0));
        assert_eq!(get(&s, np, "IsPetOwnerOfClientBot"), Some(0.0));
        assert_eq!(get(&s, np, "IsPetOwnerNPC"), Some(1.0));
    }
    /// `IsPetOwnerOfClientBot`: the pet of a bot reads its owner's buffs for `GetPetACBonusFromOwner` and the like.
    #[tokio::test]
    async fn a_bots_pet_reads_the_bots_pet_bonuses() {
        use crate::spell_effects::tests::spell;
        let (mut s, bot, npc, _owner) = crate::bot::spells::casting::tests::world().await;
        let mut sp = spell(985, 397, 7, 100, false);
        sp.name = "Pet armor".into();
        s.spells.insert_for_test(sp.clone());
        let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
            spell_id: 985,
            caster_level: 20,
            ticsremaining: 50,
            ..Default::default()
        };
        s.add_spell_buff(bot, &sp, crate::buffs::Buff { row, caster: bot })
            .unwrap();
        let mut st = crate::pets::PetState::new(bot, b"X".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_npc = true;
        st.owner_bot = true;
        let mut p =
            crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
        p.pet = Some(st);
        let pet = s.add_npc(p);
        // an NPC caster's pet has no such owner
        let mut st = crate::pets::PetState::new(npc, b"Y".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_npc = true;
        let mut q =
            crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
        q.pet = Some(st);
        let npc_pet = s.add_npc(q);
        assert_eq!(s.pet_bonus_owner(pet), Some(bot));
        assert_eq!(s.pet_bonus_owner(npc_pet), None);
        s.refresh_pet_owner_bonuses();
        assert_eq!(s.entity.npcs[&pet].pet.as_ref().unwrap().owner_bonus.ac, 7);
        assert_eq!(
            s.entity.npcs[&npc_pet].pet.as_ref().unwrap().owner_bonus.ac,
            0
        );
    }
}
