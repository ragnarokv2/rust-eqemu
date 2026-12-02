//! The pets that are not a summoned `pets`-table pet: charmed NPCs (SE_Charm) and swarm /
//! temporary pets (SE_TemporaryPets). Upstream: `Mob::SpellEffect` (Charm), `Mob::BuffFadeBySlot`
//! (Charm), `Mob::DoBuffTic` (Charm), `Mob::PassCharismaCheck`, `Mob::PassCharmTargetRestriction`,
//! `Mob::TemporaryPets` (aa.cpp), `NPC::DepopSwarmPets`, `EntityList::DestroyTempPets`.

use crate::Server;
use crate::pets::{PetState, pet_type};
use crate::spell_data::SpellData;
use crate::timer::Timer;

/// SE_Charm
pub(crate) const SE_CHARM: i32 = 22;
/// SE_CharmBreakChance (Total Domination)
const SE_CHARM_BREAK_CHANCE: i32 = 243;
/// `AppearanceType::Pet`
const APPEARANCE_PET: u16 = 14;
const CANNOT_CHARM: u32 = 267;
const CANNOT_CHARM_YET: u32 = 248;
const TARGET_RESISTED: u32 = 425;
const CANNOT_AFFECT_PC: u32 = 1204;
/// `SpecialAbility::CharmImmunity`
const CHARM_IMMUNITY: usize = 14;

impl Server {
    /// `IsCharmSpell`
    pub(crate) fn is_charm_spell(spell: &SpellData) -> bool {
        spell.formula.effect_id.contains(&SE_CHARM)
    }

    /// `Mob::PassCharmTargetRestriction` plus the charm part of `IsImmuneToSpell` (immunity, the
    /// caster itself, the level limit): false when the charm does not land.
    pub(crate) fn charm_allowed(&mut self, caster: u16, target: u16, spell: &SpellData) -> bool {
        let caster_client = self.entity.clients.contains_key(&caster);
        // PassCharmTargetRestriction
        if self.entity.clients.contains_key(&target) && caster_client {
            self.msg_red_string(caster, CANNOT_AFFECT_PC);
            return false;
        }
        let Some(n) = self.entity.npcs.get(&target) else {
            return false;
        };
        if caster_client && self.pet_of(caster).is_some() {
            self.msg_red_string(caster, crate::pets::sid::ONLY_ONE_PET);
            return false;
        }
        if n.pet.is_some() || self.swarm_owner(target).is_some() {
            self.msg_red_string(caster, CANNOT_CHARM);
            return false;
        }
        let level = i32::from(n.mob.level);
        let immune = self
            .spell_mob(target)
            .is_some_and(|m| m.special[CHARM_IMMUNITY] != 0);
        if immune || caster == target {
            if immune {
                self.msg_red_string(caster, CANNOT_CHARM);
            } else if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(13, "You cannot charm yourself.");
            }
            self.spell_hate(caster, target, 1, 0);
            return false;
        }
        // let npcs cast whatever charm on anyone: only a client caster has the level limit
        let i = spell
            .formula
            .effect_id
            .iter()
            .position(|&e| e == SE_CHARM)
            .unwrap_or(0);
        let max = spell.formula.max_value[i];
        if caster_client && max != 0 && level > max {
            if self.rules.b("Spells:CharmAggroOverLevel") {
                let name = spell.name.clone();
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string_args(289, TARGET_RESISTED, &[name.as_bytes()]);
                }
            } else {
                self.msg_red_string(caster, CANNOT_CHARM_YET);
            }
            self.spell_hate(caster, target, 1, 0);
            return false;
        }
        true
    }

    fn msg_red_string(&mut self, id: u16, string: u32) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(13, string);
        }
    }

    /// `EntityList::RemoveFromHateLists(mob)`: nobody hates or targets `id` any more.
    pub(crate) fn remove_from_hate_lists(&mut self, id: u16) {
        for n in self.entity.npcs.values_mut() {
            n.combat.hate.remove(id);
            if n.combat.target == Some(id) {
                n.combat.target = None;
            }
        }
    }

    /// The charm part of `Mob::SpellEffect` for an NPC `target` charmed by the client `caster`.
    /// `buff_slot` is the slot the charm buff took, `effectiveness` the resist result (`partial`).
    pub(crate) fn charm_effect(
        &mut self,
        target: u16,
        caster: u16,
        spell: &SpellData,
        buff_slot: i32,
        effectiveness: f32,
    ) {
        // can't be someone's pet unless we know who that someone is; only clients own pets here
        let Some(owner_name) = self.entity.clients.get(&caster).map(|c| c.name.clone()) else {
            return;
        };
        if !self.entity.npcs.contains_key(&target) {
            return;
        }
        // SaveGuardSpotCharm, InterruptSpell, RemoveDebuffs, RemoveFromHateLists, WipeHateList
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            n.guard_point_charm = n.guard_point;
        }
        self.interrupt_active_spell(target);
        self.remove_from_hate_lists(target);
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            n.combat.hate = Default::default();
            n.combat.target = None;
        }
        // caster->SetPet(this), PetOrder::Follow, standing, PetType::Charmed, SetPetSpellID(0)
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            n.pet = Some(PetState::new(caster, owner_name, pet_type::CHARMED, 0, 0));
        }
        self.pet_stand_after_charm(target);
        for (b, s) in [
            (crate::pets::button::SIT, 0),
            (crate::pets::button::FOLLOW, 1),
            (crate::pets::button::GUARD, 0),
            (crate::pets::button::STOP, 0),
        ] {
            self.pet_button(caster, b, s);
        }
        // OP_Charm command 1 to everyone, the pet buff window, the pet appearance
        self.send_charm_packet(caster, target, 1);
        self.send_pet_buffs(target);
        self.send_appearance(target, APPEARANCE_PET, u32::from(caster), true);
        // the duration: resist and charisma shorten it unless the spell has a fixed one
        if buff_slot > -1 {
            let cha = self.spell_mob(target).map_or(0, |m| m.cha);
            let fixed = spell.formula.no_resist != 0;
            let max_player = self.rules.i("Character:MaxCharmDurationForPlayerCharacter");
            if let Some(b) = self
                .buffs_mut(target)
                .and_then(|b| b.slots.get_mut(buff_slot as usize))
                .and_then(Option::as_mut)
            {
                if !fixed {
                    let resist_mod = (effectiveness as i32 + cha / 25).min(100);
                    b.row.ticsremaining = resist_mod * b.row.ticsremaining / 100;
                }
                if b.row.ticsremaining > max_player {
                    b.row.ticsremaining = max_player;
                }
            }
        }
    }

    fn pet_stand_after_charm(&mut self, pet: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            n.appearance = crate::npc::EA_STANDING;
        }
        self.npc_appearance_packet(pet, crate::npc::EA_STANDING, false);
    }

    /// OP_Charm: `Charm_Struct { owner_id, pet_id, command }` to every client (1 = charmed, 0 = broken).
    fn send_charm_packet(&mut self, owner: u16, pet: u16, command: u32) {
        let mut b = Vec::with_capacity(12);
        for v in [u32::from(owner), u32::from(pet), command] {
            b.extend(v.to_le_bytes());
        }
        self.entity
            .queue_clients(None, false, eq_rof2::ops::OP_Charm, &b);
    }

    /// `Mob::BuffFadeBySlot` for SE_Charm, once the buff is gone from `id`: the NPC is nobody's pet
    /// again, its guard spot comes back, everyone who hated it hates the former owner, and the NPC
    /// hates the owner too.
    pub(crate) fn charm_faded(&mut self, id: u16) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.pet.as_ref())
            .filter(|p| p.pet_type == pet_type::CHARMED)
            .map(|p| p.owner)
        else {
            return;
        };
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.guard_point = n.guard_point_charm;
            // SetOwnerID(0), SetPetType(None), SetHeld(false) ...: the whole pet state
            n.pet = None;
        }
        self.send_appearance(id, APPEARANCE_PET, 0, true);
        let owner_alive = self.entity.clients.contains_key(&owner);
        // ReplaceWithTarget(this, owner), WipeHateList, AddToHateList(owner, 1, 0)
        if owner_alive {
            for n in self.entity.npcs.values_mut() {
                if n.id != id && n.combat.hate.contains(id) {
                    n.combat.hate.remove(id);
                    n.combat.hate.add(owner, 1, 0);
                }
            }
        }
        self.remove_from_hate_lists_if_ownerless(id, owner_alive);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.hate = Default::default();
            n.combat.target = None;
            if owner_alive {
                n.combat.hate.add(owner, 1, 0);
            }
        }
        self.npc_appearance_packet(id, crate::npc::EA_STANDING, false);
        if owner_alive {
            self.send_charm_packet(owner, id, 0);
        }
    }

    /// An owner that is gone: nothing may keep hating the freed NPC ("briefly immune" in the C++).
    fn remove_from_hate_lists_if_ownerless(&mut self, id: u16, owner_alive: bool) {
        if !owner_alive {
            self.remove_from_hate_lists(id);
        }
    }

    /// `Mob::BuffFadeByEffect(SpellEffect::Charm)`: the charm buffs of `id` fade.
    pub(crate) fn buff_fade_charm(&mut self, id: u16) {
        let slots: Vec<usize> = self
            .entity
            .mob_ref(id)
            .map(|m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        b.as_ref().is_some_and(|b| {
                            self.spells
                                .get(b.row.spell_id)
                                .is_some_and(|s| Self::is_charm_spell(s))
                        })
                    })
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// `Mob::PassCharismaCheck` for a charm spell on a tick: false when the charm breaks.
    pub(crate) fn charm_tick_passes(
        &mut self,
        target: u16,
        caster: u16,
        spell: &SpellData,
    ) -> bool {
        let (Some(t), Some(c)) = (self.spell_mob(target), self.spell_mob(caster)) else {
            return false;
        };
        if spell.formula.resist_difficulty <= -600 {
            return true;
        }
        // a charm with no_resist can not break till the end of its duration
        if spell.formula.no_resist != 0 {
            return true;
        }
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        // 1: a default 25% chance of a resistance check against the charm
        if z.spawns.random.int(0, 99) > self.rules.i("Spells:CharmBreakCheckChance") {
            return true;
        }
        let mut rng = crate::combat::FormulaRandom(z.spawns.random.as_mut());
        let resist = self.rules.f().resist_spell(
            &t,
            &self.rules.formula,
            spell.formula.resist_type as u8,
            spell.id,
            &spell.formula,
            Some(&c),
            None,
            eq_formulas::spells::ResistOptions {
                charisma_check: self.rules.b("Spells:CharismaCharmDuration"),
                charm_tick: true,
                ..Default::default()
            },
            &mut rng,
        );
        // 2: the mob makes a resistance check against the charm
        if resist == 100.0 {
            return true;
        }
        // 3: Total Domination
        if c.is_client {
            let bonus = self.aa_effect_sum(caster, SE_CHARM_BREAK_CHANCE)
                + self.buff_effect_sum(caster, SE_CHARM_BREAK_CHANCE).0;
            if let Some(z) = self.zone.as_mut()
                && i64::from(z.spawns.random.int(0, 99)) < bonus
            {
                return true;
            }
        }
        false
    }
}

/// `NPC::swarmInfoPtr` (`SwarmPet`): the owner of a temporary pet, its lifetime and the target it
/// was thrown at.
#[derive(Debug)]
pub struct SwarmInfo {
    pub owner: u16,
    pub duration: Timer,
    /// `SwarmPet::target`: the mob it was sent after (0: none)
    pub target: u16,
}

impl Server {
    /// `NPC::GetSwarmOwner`: the mob a temporary pet belongs to.
    pub(crate) fn swarm_owner(&self, id: u16) -> Option<u16> {
        self.entity.npcs.get(&id)?.swarm.as_ref().map(|s| s.owner)
    }
}
