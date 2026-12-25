//! The pets that are not a summoned `pets`-table pet: charmed NPCs (SE_Charm) and swarm /
//! temporary pets (SE_TemporaryPets). Upstream: `Mob::SpellEffect` (Charm), `Mob::BuffFadeBySlot`
//! (Charm), `Mob::DoBuffTic` (Charm), `Mob::PassCharismaCheck`, `Mob::PassCharmTargetRestriction`,
//! `Mob::TemporaryPets` (aa.cpp), `NPC::DepopSwarmPets`, `EntityList::DestroyTempPets`.

use crate::Server;
use std::sync::Arc;

use crate::movement;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::pets::{PetState, pet_type};
use crate::spell_data::SpellData;
use crate::timer::Timer;

/// SE_Charm
pub(crate) const SE_CHARM: i32 = 22;
/// SE_CharmBreakChance (Total Domination)
const SE_CHARM_BREAK_CHANCE: i32 = 243;
/// `AppearanceType::Pet`
/// AppearanceType::Pet: the entity id of the owner, 0 for none (14 is the animation)
const APPEARANCE_PET: u16 = 25;
const CANNOT_CHARM: u32 = 267;
const CANNOT_CHARM_YET: u32 = 248;
const TARGET_RESISTED: u32 = 425;
const CANNOT_AFFECT_PC: u32 = 210;
/// `SpecialAbility::CharmImmunity`
const CHARM_IMMUNITY: usize = 14;

impl Server {
    /// `IsCharmSpell`
    pub(crate) fn is_charm_spell(spell: &SpellData) -> bool {
        spell.formula.effect_id.contains(&SE_CHARM)
    }

    /// `Mob::PassCharmTargetRestriction`, the cast start's check (spells.cpp:880): no client on a client, no corpse,
    /// no second pet for a client, no pet (owned mob).
    pub(crate) fn pass_charm_target_restriction(&mut self, caster: u16, target: u16) -> bool {
        let caster_client = self.entity.clients.contains_key(&caster);
        if caster_client && self.entity.clients.contains_key(&target) {
            self.msg_red_string(caster, CANNOT_AFFECT_PC);
            return false;
        }
        if self.entity.corpses.contains_key(&target) {
            return false;
        }
        if caster_client && self.pet_of(caster).is_some() {
            self.msg_red_string(caster, crate::pets::sid::ONLY_ONE_PET);
            return false;
        }
        let owned = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.pet.is_some())
            || self.swarm_owner(target).is_some();
        if owned {
            self.msg_red_string(caster, CANNOT_CHARM);
            return false;
        }
        true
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
        // an NPC's charm on a client: not on one that is a pet already, not on itself; no level limit
        if let Some(c) = self.entity.clients.get(&target) {
            return c.charmed_by.is_none() && caster != target;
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
                // `CheckAggroAmount` of the charm (the target's hit points over 15), else 1 (spells.cpp:5156-5167)
                let aggro = self.check_aggro_amount(caster, spell, target, false);
                self.spell_hate(caster, target, aggro.max(1), 0);
            } else if let Some(c) = self.entity.clients.get_mut(&caster) {
                // "You cannot charm yourself." adds no hate (spells.cpp:5169-5174)
                c.message(13, "You cannot charm yourself.");
            }
            return false;
        }
        // let npcs cast whatever charm on anyone: a caster that is no NPC (a client, a bot) has the level limit (spells.cpp:5176-5195)
        let not_npc = caster_client
            || self
                .entity
                .npcs
                .get(&caster)
                .is_some_and(|n| n.bot.is_some());
        let i = spell
            .formula
            .effect_id
            .iter()
            .position(|&e| e == SE_CHARM)
            .unwrap_or(0);
        let max = spell.formula.max_value[i];
        if not_npc && max != 0 && level > max {
            if self.rules.b("Spells:CharmAggroOverLevel") {
                let name = spell.name.clone();
                let aggro = self.check_aggro_amount(caster, spell, target, false);
                self.spell_hate(caster, target, aggro.max(1), 0);
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string_args(289, TARGET_RESISTED, &[name.as_bytes()]);
                }
            } else {
                self.msg_red_string(caster, CANNOT_CHARM_YET);
                self.spell_hate(caster, target, 1, 0);
            }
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
                n.try_depop_target_locked();
            }
        }
    }

    /// `EntityList::RemoveDebuffs(caster)`: the detrimental buffs `caster` put on any mob fade
    /// (`Mob::BuffFadeDetrimentalByCaster` on each).
    pub(crate) fn remove_debuffs_by(&mut self, caster: u16) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.entity.npcs.keys())
            .copied()
            .collect();
        for id in ids {
            let slots: Vec<usize> = self.entity.mob_ref(id).map_or(vec![], |m| {
                m.buffs
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        b.as_ref().is_some_and(|b| {
                            b.caster == caster
                                && self
                                    .spells
                                    .get(b.row.spell_id)
                                    .is_some_and(|e| !e.is_beneficial())
                        })
                    })
                    .map(|(i, _)| i)
                    .collect()
            });
            for slot in slots {
                self.fade_spell_buff(id, slot);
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
        // a client charmed by an NPC (client_charm.rs)
        if self.entity.clients.contains_key(&target) {
            if self.entity.npcs.contains_key(&caster) {
                self.client_charm_start(target, caster);
                self.charm_duration(target, spell, buff_slot, effectiveness);
            }
            return;
        }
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
        self.remove_debuffs_by(target);
        self.remove_from_hate_lists(target);
        self.npc_wipe_hate_list(target);
        // caster->SetPet(this), PetOrder::Follow, standing, PetType::Charmed, SetPetSpellID(0)
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            let mut p = PetState::new(caster, owner_name, pet_type::CHARMED, 0, 0);
            p.taunting = n.taunting; // the charm leaves NPC::taunting as it was, both ways
            n.pet = Some(p);
        }
        self.pet_stand_after_charm(target);
        // NPC::ModifyStatsOnCharm(false, charmer): EVENT_CHARM_START
        self.quest_event_npc(
            crate::quest::Event::CharmStart,
            target,
            Some(eq_quest_lua::EntRef::client(u32::from(caster))),
            "",
            0,
            &[],
        );
        self.modify_stats_on_charm(target, false);
        for (b, s) in [
            (crate::pets::button::SIT, 0),
            (crate::pets::button::FOLLOW, 1),
            (crate::pets::button::GUARD, 0),
            (crate::pets::button::STOP, 0),
        ] {
            self.pet_button(caster, b, s);
        }
        // "This was done in AddBuff, but we were not a pet yet, so the target windows didn't get updated" (spell_effects.cpp:814):
        // the buff list again to every client that targets the NPC, which is a pet now (no PVP, GM or inspect filter: the default `inspect_buffs` false of QueueClientsByTarget)
        if let Some(packet) = self.make_buffs_packet(target, true) {
            for c in self.entity.clients.values_mut() {
                if c.combat.target == Some(target) {
                    c.queue(eq_rof2::ops::OP_TargetBuffs, packet.clone());
                }
            }
        }
        // OP_Charm command 1 to everyone, the pet buff window, the pet appearance
        self.send_charm_packet(caster, target, 1);
        self.send_pet_buffs(target);
        self.send_appearance(target, APPEARANCE_PET, u32::from(caster), true);
        self.charm_duration(target, spell, buff_slot, effectiveness);
    }

    /// The charm's duration: resist and charisma shorten it unless the spell has a fixed one, and
    /// `Character:MaxCharmDurationForPlayerCharacter` caps it for a charmed player or bot (`IsOfClientBot`,
    /// spell_effects.cpp:854).
    pub(crate) fn charm_duration(
        &mut self,
        target: u16,
        spell: &SpellData,
        buff_slot: i32,
        effectiveness: f32,
    ) {
        if buff_slot > -1 {
            let cha = self.spell_mob(target).map_or(0, |m| m.cha);
            let fixed = spell.formula.no_resist != 0;
            let max_player = self.rules.i("Character:MaxCharmDurationForPlayerCharacter");
            let player = self.is_of_client_bot(target);
            if let Some(b) = self
                .buffs_mut(target)
                .and_then(|b| b.slots.get_mut(buff_slot as usize))
                .and_then(Option::as_mut)
            {
                if !fixed {
                    let resist_mod = (effectiveness as i32 + cha / 25).min(100);
                    b.row.ticsremaining = resist_mod * b.row.ticsremaining / 100;
                }
                if player && b.row.ticsremaining > max_player {
                    b.row.ticsremaining = max_player;
                }
            }
        }
    }

    /// `SetAppearance(eaStanding)`: the animation goes out when the appearance changes (mob.cpp, `_appearance != app`).
    fn pet_stand_after_charm(&mut self, pet: u16) {
        let Some(n) = self.entity.npcs.get_mut(&pet) else {
            return;
        };
        if std::mem::replace(&mut n.appearance, crate::npc::EA_STANDING) != crate::npc::EA_STANDING
        {
            self.npc_appearance_packet(pet, crate::npc::EA_STANDING, false);
        }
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
        if self.client_charm_faded(id) {
            return;
        }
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
        // NPC::ModifyStatsOnCharm(true, GetOwner()): EVENT_CHARM_END
        self.quest_event_npc(
            crate::quest::Event::CharmEnd,
            id,
            self.entity
                .clients
                .contains_key(&owner)
                .then(|| eq_quest_lua::EntRef::client(u32::from(owner))),
            "",
            0,
            &[],
        );
        self.modify_stats_on_charm(id, true);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.guard_point = n.guard_point_charm;
            n.taunting = n.is_taunting();
            // SetOwnerID(0), SetPetType(None), SetHeld(false) ...: the whole pet state
            n.pet = None;
        }
        // Spells:PreventFactionWarOnCharmBreak: the damage over time the pet put on its enemies, and theirs on it,
        // ends with the charm, and both stop casting
        if self.rules.b("Spells:PreventFactionWarOnCharmBreak") {
            self.prevent_faction_war_on_charm_break(id);
        }
        self.send_appearance(id, APPEARANCE_PET, 0, true);
        let owner_alive = self.entity.clients.contains_key(&owner);
        // ReplaceWithTarget(this, owner), WipeHateList, AddToHateList(owner, 1, 0) (what hated the pet takes the owner only if its
        // own immunities allow it)
        self.replace_with_target(id, owner);
        self.remove_from_hate_lists_if_ownerless(id, owner_alive);
        let pet_refuses_owner = self.hate_refused(id, owner);
        self.npc_wipe_hate_list(id);
        if owner_alive
            && !pet_refuses_owner
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.combat.hate.add(owner, 1, 0);
        }
        self.npc_appearance_packet(id, crate::npc::EA_STANDING, false);
        if owner_alive {
            self.send_charm_packet(owner, id, 0);
        }
    }

    /// `NPC::ModifyStatsOnCharm(remove_charm, charmer)` without the event: the charm stats (AC, attack delay,
    /// accuracy and avoidance ratings, ATK, damage; 0 keeps the normal one) replace the NPC's own while it is
    /// charmed, and they come back with the charm; with `Spells:CharmDisablesSpecialAbilities` the special
    /// abilities are cleared for the charm and come back.
    pub(crate) fn modify_stats_on_charm(&mut self, id: u16, remove: bool) {
        let clear = self.rules.b("Spells:CharmDisablesSpecialAbilities");
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        n.combat.timers.timed_for = None;
        // default_ac, default_attack_delay ... as the constructor took them
        let spawn = n.spawn_type.clone();
        let own = &spawn.combat;
        let mut c = n.npc_type.combat.clone();
        let pick = |charm: i64, default: i64| if remove { default } else { charm };
        let ac = pick(i64::from(c.charm_ac), i64::from(own.ac));
        let delay = pick(i64::from(c.charm_attack_delay), i64::from(own.attack_delay));
        let accuracy = pick(i64::from(c.charm_accuracy_rating), i64::from(own.accuracy));
        let avoidance = pick(
            i64::from(c.charm_avoidance_rating),
            i64::from(own.avoidance),
        );
        let atk = pick(i64::from(c.charm_atk), i64::from(own.atk));
        let min = pick(i64::from(c.charm_min_dmg), i64::from(own.min_damage));
        let max = pick(i64::from(c.charm_max_dmg), i64::from(own.max_damage));
        if ac != 0 {
            c.ac = ac as i32;
        }
        if delay != 0 {
            c.attack_delay = delay as u32;
        }
        if accuracy != 0 {
            c.accuracy = accuracy as i32;
        }
        if avoidance != 0 {
            c.avoidance = avoidance as i32;
        }
        if atk != 0 {
            c.atk = atk as i32;
        }
        if min != 0 || max != 0 {
            c.min_damage = min as u32;
            c.max_damage = max as u32;
        }
        // base_damage = round((new_max_dmg - new_min_dmg) / 1.9); min_damage = new_min_dmg - round(base_damage / 10.0):
        // no swap of a min above the max here (the constructor swaps; the default_* values it keeps are swapped)
        n.charm_damage = (!remove && (min != 0 || max != 0) && min > max).then(|| {
            let base = ((max - min) as f64 / 1.9).round();
            (base as i64, min - (base / 10.0).round() as i64)
        });
        std::sync::Arc::make_mut(&mut n.npc_type).combat = c;
        if clear {
            if remove {
                let (special, param) = crate::combat_data::abilities(&spawn.special_abilities);
                n.ai.special = special;
                n.ai.special_param = param;
            } else {
                n.ai.special = [0; eq_formulas::mob::special::MAX];
                n.ai.special_param = [[0; eq_formulas::mob::special::MAX_PARAMETERS];
                    eq_formulas::mob::special::MAX];
            }
            n.sync_special_abilities();
        }
    }

    /// `Mob::BuffFadeBySlot` (SE_Charm) with `Spells:PreventFactionWarOnCharmBreak`: whoever was on the NPC's hate
    /// list stops casting, and loses the damage over time buffs the NPC cast; the NPC stops casting and loses its own.
    fn prevent_faction_war_on_charm_break(&mut self, id: u16) {
        let hated: Vec<u16> = self
            .entity
            .npcs
            .get(&id)
            .map(|n| n.combat.hate.ids().collect())
            .unwrap_or_default();
        for tar in hated {
            if self
                .entity
                .mob_ref(tar)
                .is_some_and(|m| m.casting.is_casting())
            {
                self.interrupt_active_spell(tar);
            }
            self.fade_damage_buffs(tar, Some(id));
        }
        if self
            .entity
            .mob_ref(id)
            .is_some_and(|m| m.casting.is_casting())
        {
            self.interrupt_active_spell(id);
        }
        self.fade_damage_buffs(id, None);
    }

    /// The detrimental SE_CurrentHP buffs of `id` fade, those of one caster only when `caster` is given.
    fn fade_damage_buffs(&mut self, id: u16, caster: Option<u16>) {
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
                            caster.is_none_or(|c| b.caster == c)
                                && self.spells.get(b.row.spell_id).is_some_and(|s| {
                                    s.formula.good_effect == 0 && s.formula.effect_id.contains(&0)
                                })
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

    /// What `Mob::ResistSpell` adds on every call, a tic's break check and a lull's second check too (spells.cpp): the caster's resist rate
    /// focus and the target's incoming resist focus. Answers the owner a pet resists with.
    pub(crate) fn tic_resist_inputs(
        &mut self,
        target: u16,
        caster: u16,
        spell: &SpellData,
        t: &mut eq_formulas::mob::Mob,
        c: Option<&mut eq_formulas::mob::Mob>,
    ) -> Option<Box<eq_formulas::mob::Mob>> {
        use crate::spell_mods::FocusKind;
        use eq_formulas::mob::special;
        use eq_formulas::spells::focus;
        // a call that ends before the foci (no caster, an immune target) uses no charge of them
        let c = c?;
        if t.special_ability(special::MAGIC_IMMUNITY) != 0
            || t.special_ability(special::CASTING_FROM_RANGE_IMMUNITY) != 0 && !c.in_combat_range
        {
            return None;
        }
        c.focus[focus::RESIST_RATE] =
            i64::from(self.focus_effect(caster, FocusKind::ResistRate, spell));
        t.focus[focus::FC_RESIST_INCOMING] =
            i64::from(self.focus_effect(target, FocusKind::ResistIncoming, spell));
        let owner = self.entity.npcs.get(&target)?.pet.as_ref()?.owner;
        self.spell_mob(owner).map(Box::new)
    }

    /// `Mob::PassCharismaCheck` for a charm spell on a tick: false when the charm breaks.
    pub(crate) fn charm_tick_passes(
        &mut self,
        target: u16,
        caster: u16,
        spell: &SpellData,
    ) -> bool {
        let (Some(mut t), Some(mut c)) = (self.spell_mob(target), self.spell_mob(caster)) else {
            return false;
        };
        c.in_combat_range = self.in_combat_range_of(caster, target);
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
        let owner = self.tic_resist_inputs(target, caster, spell, &mut t, Some(&mut c));
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let mut rng = crate::combat::FormulaRandom(z.spawns.random.as_mut());
        let resist = self.rules.f().resist_spell(
            &t,
            &self.rules.formula,
            spell.formula.resist_type as u8,
            spell.id,
            &spell.formula,
            Some(&c),
            owner.as_deref(),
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
    /// the owner's bonuses `TryPetCriticalHit` reads (a swarm pet crits as a pet), refreshed like a pet's
    pub owner_bonus: crate::pets::PetOwnerBonus,
    pub duration: Timer,
    /// `SwarmPet::target`: the mob it was sent after (0: none)
    pub target: u16,
}

impl Server {
    /// `NPC::GetSwarmOwner`: the mob a temporary pet belongs to.
    pub(crate) fn swarm_owner(&self, id: u16) -> Option<u16> {
        self.entity.npcs.get(&id)?.swarm.as_ref().map(|s| s.owner)
    }

    /// `EntityList::AddTempPetsToHateListOnOwnerDamage`: `attacker` hurt `owner`, whose idle swarm pets turn
    /// on it (unless aggro immune to its kind). Traps and corpses are neither clients nor NPCs here.
    pub(crate) fn swarm_defend_owner(&mut self, owner: u16, attacker: u16) {
        let client = self.entity.clients.contains_key(&attacker);
        if !client && !self.entity.npcs.contains_key(&attacker) {
            return;
        }
        // the loop's own test (entity.cpp:4381-4385): AggroImmunity and the immunity to the kind of the attacker (a bot is no NPC)
        let bot = self
            .entity
            .npcs
            .get(&attacker)
            .is_some_and(|a| a.bot.is_some());
        let skips: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.swarm.as_ref().is_some_and(|s| s.owner == owner))
            .filter(|(_, n)| {
                let sp = &n.ai.special;
                sp[24] != 0
                    || (bot && sp[56] != 0)
                    || (client && sp[49] != 0)
                    || (!client && !bot && sp[50] != 0)
            })
            .map(|(&id, _)| id)
            .collect();
        // AddToHateList(attacker, 1, 0, true, ...): the yell-for-help path of `npc_add_to_hate_list`, which has the refusals
        // (the attacker's BeingAggroImmunity keeps the hate off, not the target; a swarm pet refuses its own owner), AddRampage and the
        // initial aggro bonus; then SetTarget(attacker) whatever it answered
        let pets: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(id, n)| {
                **id != attacker
                    && n.swarm.as_ref().is_some_and(|s| s.owner == owner)
                    && !n.is_engaged()
                    && !skips.contains(id)
            })
            .map(|(&id, _)| id)
            .collect();
        for id in pets {
            self.npc_add_to_hate_list(id, attacker, 1, true);
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.combat.target = Some(attacker);
            }
        }
    }
}

/// `swarmPetLocations`: the offsets of the pets around their owner
const SWARM_PET_LOCATIONS: [[f32; 2]; 12] = [
    [5.0, 5.0],
    [-5.0, 5.0],
    [5.0, -5.0],
    [-5.0, -5.0],
    [10.0, 10.0],
    [-10.0, 10.0],
    [10.0, -10.0],
    [-10.0, -10.0],
    [8.0, 8.0],
    [-8.0, 8.0],
    [8.0, -8.0],
    [-8.0, -8.0],
];
/// `MAX_SWARM_PETS`
const MAX_SWARM_PETS: i32 = 12;
const SE_TEMPORARY_PETS: i32 = 152;

impl Server {
    /// `Mob::TemporaryPets(spell_id, targ, name_override, duration_override, followme, sticktarg)`:
    /// the swarm of `spell_id` around `owner`, sent after `targ`. Returns the pets' entity ids.
    ///
    /// Differences from the C++: the copy count is capped by the 12 offsets (the C++ indexes
    /// `swarmPetLocations[count]`, one past the end for a count of 12: Fixed vs C++, memory safety); a
    /// client's swarm pet carries a `PetState` of type `SWARM` so the pet code (owner credit, no
    /// aggro on players, allies of the owner) applies, while `Server::pet_of` skips it; an NPC
    /// owner's swarm is a plain NPC with the swarm link. The untargetable flags are not ported;
    /// `Spells:SwarmPetTargetLock` is, in `swarm_pet_first_mark`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn temporary_pets(
        &mut self,
        owner: u16,
        spell_id: u16,
        targ: Option<u16>,
        name_override: Option<Vec<u8>>,
        duration_override: u32,
        followme: bool,
        sticktarg: bool,
    ) -> Vec<u16> {
        // do nothing if it's a corpse
        if targ.is_some_and(|t| self.entity.corpses.contains_key(&t)) {
            return vec![];
        }
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return vec![];
        };
        let owner_client = self.entity.clients.contains_key(&owner);
        // yep, even these need pet power!
        let act_power = if owner_client {
            self.focus_effect(owner, crate::spell_mods::FocusKind::PetPower, &spell)
        } else {
            0
        };
        let Some(record) = self
            .powered_pet_entry(&spell.teleport_zone, act_power as i16)
            .await
        else {
            crate::log!(
                Error,
                "Unknown swarm pet spell id: {spell_id}, check pets table"
            );
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(
                    13,
                    &format!("Unable to find data for pet {}", spell.teleport_zone),
                );
            }
            return vec![];
        };
        let (mut count, mut duration) = (1, 1);
        for (i, &e) in spell.formula.effect_id.iter().enumerate() {
            if e == SE_TEMPORARY_PETS {
                count = spell.formula.base_value[i];
                duration = spell.formula.max_value[i];
            }
        }
        if owner_client {
            let extra = self.focus_effect(
                owner,
                crate::spell_mods::FocusKind::SwarmPetDuration,
                &spell,
            );
            duration += extra / 1000;
        }
        self.spawn_swarm(
            owner,
            record.npcID as u32,
            count,
            duration,
            targ,
            name_override,
            duration_override,
            followme,
            sticktarg,
        )
        .await
    }

    /// `Mob::TypesTemporaryPets(typesid, targ, ...)`: one pet of the NPC type for one second (the
    /// quest API gives the duration), sent after `targ`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn types_temporary_pets(
        &mut self,
        owner: u16,
        npc_type_id: u32,
        targ: Option<u16>,
        name_override: Option<Vec<u8>>,
        duration_override: u32,
        followme: bool,
        sticktarg: bool,
    ) -> Vec<u16> {
        self.spawn_swarm(
            owner,
            npc_type_id,
            1,
            1,
            targ,
            name_override,
            duration_override,
            followme,
            sticktarg,
        )
        .await
    }

    /// The NPC of one swarm pet of type `t` at `pos`: sent to its place, a swarm link of `secs` seconds and,
    /// for a client's owner, the `SWARM` pet state.
    pub(crate) async fn make_swarm_npc(
        &mut self,
        t: &NpcType,
        pos: [f32; 4],
        owner: u16,
        secs: u32,
        followme: bool,
    ) -> Npc {
        let owner_name = self.entity.clients.get(&owner).map(|c| c.name.clone());
        // NPC::NPC: a swarm pet's type with a max level rolls a level too
        let (scaled, level_roll) = self.npc_roll_level(Arc::new(t.clone()));
        let mut npc = Npc::new(scaled, 0, pos, level_roll);
        if let Some(zone) = self.zone.as_ref() {
            let sp = &zone.spawns;
            movement::send_to(
                sp.map.as_ref(),
                sp.water.as_ref(),
                &self.rules,
                &mut npc,
                eq_map::Vec3::new(pos[0], pos[1], pos[2]),
            );
        }
        npc.save_guard_spot(npc.position);
        npc.swarm = Some(SwarmInfo {
            owner_bonus: Default::default(),
            owner,
            duration: Timer::new(secs.saturating_mul(1000)),
            target: 0,
        });
        // Pets:UnTargetableSwarmPet: the spawn goes out as body type NoTarget (the old clients cannot target it)
        if self.rules.b("Pets:UnTargetableSwarmPet") {
            npc.bodytype = 11;
        }
        if let Some(name) = &owner_name {
            let mut p = PetState::new(owner, name.clone(), pet_type::SWARM, 0, 0);
            if !followme {
                p.set_order(crate::pets::PetOrder::Guard);
            }
            npc.pet = Some(p);
            if self.rules.b("Pets:ClientPetsUseOwnerNameInLastName") {
                let mut last = name.clone();
                last.extend_from_slice(b"'s Pet");
                if last.len() < 32 {
                    npc.lastname = last;
                }
            }
        }
        // NPC::NPC: AI_Start gives the swarm pet the `npc_spells_id` list of its type (mob_ai.cpp:494-497)
        self.npc_add_spells(&mut npc).await;
        npc
    }

    /// `LoadNPCTypesData` for a swarm pet type; "Unable to find pet!" to the owner when there is none.
    pub(crate) async fn load_swarm_type(&mut self, npc_id: u32, owner: u16) -> Option<NpcType> {
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let zone = self.zone.as_mut()?;
        let mut table = std::mem::take(&mut zone.spawns.npctable);
        let base = self
            .db
            .load_npc_types_data(&mut table, npc_id, None, disable_last)
            .await;
        if let Some(z) = self.zone.as_mut() {
            z.spawns.npctable = table;
        }
        let Some(base) = base else {
            crate::log!(Error, "Unknown npc type for swarm pet type id: [{npc_id}]");
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(0, "Unable to find pet!");
            }
            return None;
        };
        Some((*base).clone())
    }

    /// The first mark of a swarm pet that is not in the zone yet, `AddToHateList(target, hate, 1000)` (aa.cpp:149-167, 263-276 and
    /// 482-496, client.cpp:7264-7270): the refusals run after AddRampage, and its own owner is one of them (`GetOwner()` of a swarm
    /// pet is its swarm owner, attack.cpp:3146). A target that is not on the list yet adds `Aggro:InitialAggroBonus` (attack.cpp:3097-3101)
    /// and the damage on the list is at most the pet's hit points (:3172-3173). With `lock` (a sticky target,
    /// `Spells:SwarmPetTargetLock`) the pet is locked to it, `SetPetTargetLockID` and AggroImmunity: nobody else gets on its list, and
    /// it leaves when it goes for another target (`TryDepopTargetLockedPets`, in `pets_tick`) or the target goes.
    pub(crate) fn swarm_pet_first_mark(
        &self,
        npc: &mut Npc,
        owner: u16,
        target: u16,
        hate: i64,
        lock: bool,
    ) {
        let rampage = npc.rampage_ability();
        if self.hate_refused_by(&npc.ai.special, Some(owner), target) {
            npc.combat.add_rampage(target, rampage);
        } else {
            let hate = hate.saturating_add(crate::aggro::initial_aggro_bonus(&self.rules, npc));
            let tunnel_mod = f64::from(self.rules.r("Aggro:TunnelVisionAggroMod"));
            let hate = crate::aggro::tunnel_vision_hate(npc, target, hate, tunnel_mod);
            let damage = npc.current_hp.min(1000);
            npc.combat.add_hate(target, hate, damage, rampage);
        }
        if lock && let Some(s) = npc.swarm.as_mut() {
            s.target = target;
            npc.swarm_target_lock = target;
            npc.ai.special[crate::special_attacks::spec::AGGRO_IMMUNITY] = 1;
            npc.sync_special_abilities();
        }
    }

    /// The copies of NPC type `npc_id` the swarm spells and the quest API make.
    #[allow(clippy::too_many_arguments)]
    async fn spawn_swarm(
        &mut self,
        owner: u16,
        npc_id: u32,
        count: i32,
        duration: i32,
        targ: Option<u16>,
        name_override: Option<Vec<u8>>,
        duration_override: u32,
        followme: bool,
        sticktarg: bool,
    ) -> Vec<u16> {
        if targ.is_some_and(|t| self.entity.corpses.contains_key(&t)) {
            return vec![];
        }
        let Some(mut t) = self.load_swarm_type(npc_id, owner).await else {
            return vec![];
        };
        if let Some(n) = name_override {
            t.name = eq_db_repos::latin1_decode(&n);
        }
        let Some(from) = self.combat_body(owner).map(|b| b.pos) else {
            return vec![];
        };
        let secs = if duration_override > 0 {
            duration_override
        } else {
            duration.max(0) as u32
        };
        let mut made = vec![];
        let mut summon_count = count.min(MAX_SWARM_PETS);
        while summon_count > 0 {
            let [dx, dy] = SWARM_PET_LOCATIONS[(summon_count - 1) as usize];
            let pos = [from[0] + dx, from[1] + dy, from[2], from[3]];
            let mut npc = self.make_swarm_npc(&t, pos, owner, secs, followme).await;
            // give the pets somebody to "love"
            if let Some(t) = targ {
                let lock = self.rules.b("Spells:SwarmPetTargetLock") || sticktarg;
                self.swarm_pet_first_mark(&mut npc, owner, t, 1000, lock);
            }
            made.push(self.add_npc(npc));
            summon_count -= 1;
        }
        self.flush_spawn_now();
        // the target of these swarm pets will take offense to being cast on...
        if let Some(t) = targ.filter(|&t| t != owner)
            && !self.hate_refused(t, owner)
            && let Some(n) = self.entity.npcs.get_mut(&t)
        {
            n.combat.hate.add(owner, 1, 0);
        }
        made
    }

    /// The hit point regeneration of `NPC::Process`: `hp_regen_per_second` every second, and on the 6 s
    /// tick `hp_regen` (plus the buff `HPRegen`) with the sitting bonus of 3 and `NPC:OOCRegen` (a percent
    /// of the maximum, used when larger) while not engaged; a pet out of combat gets level / 5 on top of
    /// the plain regen unless the rule is on. Engaged NPCs keep only the plain regen. The plain regen
    /// includes the `HPRegen` of what the NPC wears.
    pub(crate) fn npc_regen_tick(&mut self) {
        let rule = i64::from(self.rules.i("NPC:OOCRegen"));
        let mut hurt = vec![];
        for n in self.entity.npcs.values_mut() {
            // a bot regenerates in Bot::Process (bot/process.rs), a merc in Merc::Process (merc_calc.rs), and an aura's
            // `Aura::Process` takes the place of `NPC::Process`: it never regenerates
            if n.asleep
                || n.p_depop
                || n.current_hp <= 0
                || n.bot.is_some()
                || n.merc.is_some()
                || n.aura.is_some()
            {
                continue;
            }
            let (base_regen, per_second) = (
                n.npc_type.combat.hp_regen,
                n.npc_type.combat.hp_regen_per_second,
            );
            // (`SetHP` of the per second regen sends nothing: the targeters see it at the next tic's SendHPUpdate)
            if per_second > 0 && n.regen_sec.check() && n.current_hp < n.max_hp {
                n.current_hp = (n.current_hp + per_second).clamp(0, n.max_hp.max(0));
            }
            if !n.regen_tic.check() {
                continue;
            }
            // SendHPUpdate at every tic, hurt or not (it says nothing when the percentage is the same)
            if n.current_hp >= n.max_hp {
                hurt.push((n.id, n.current_hp, n.max_hp));
                continue;
            }
            // GetNPCHPRegen: hp_regen + itembonuses.HPRegen + spellbonuses.HPRegen
            let item_regen = n.item_bonuses.as_ref().map_or(0, |b| b.hp_regen);
            let plain = base_regen + item_regen + n.buffs.stats.hp_regen;
            let sitting = if n.appearance == 1 { 3 } else { 0 };
            let ooc = n.ooc_regen.unwrap_or(rule);
            let ooc_calc = if ooc > 0 {
                n.max_hp.saturating_mul(ooc) / 100
            } else {
                0
            };
            let engaged = !n.combat.hate.is_empty();
            let gain = if engaged {
                plain
            } else if n.pet.is_some() {
                let bonus = if ooc > 0 {
                    ooc_calc.max(plain)
                } else {
                    plain + i64::from(n.mob.level) / 5
                };
                sitting + bonus
            } else {
                plain.max(ooc_calc) + sitting
            };
            n.current_hp = (n.current_hp + gain).clamp(0, n.max_hp.max(0));
            hurt.push((n.id, n.current_hp, n.max_hp));
        }
        // SendHPUpdate (npc.cpp:699): when the whole percentage is not the one sent last, to whoever targets it, holds it
        // in an extended target slot or the group health AA, and for a pet to its owner, the owner's group and raid
        for (id, _, _) in hurt {
            self.npc_hp_update(id, false);
        }
    }

    /// `NPC::DepopSwarmPets` (the swarm timer) and `EntityList::DestroyTempPets` (the owner is gone):
    /// swarm pets whose time is up, or whose owner left the zone, depop.
    pub(crate) fn swarm_pets_tick(&mut self) {
        // no list of who is alive to build when there is no swarm pet to ask it
        if self.entity.npcs.values().all(|n| n.swarm.is_none()) {
            return;
        }
        let alive: Vec<u16> = self
            .entity
            .clients
            .keys()
            .copied()
            .chain(
                self.entity
                    .npcs
                    .iter()
                    .filter(|(_, n)| !n.p_depop)
                    .map(|(&i, _)| i),
            )
            .collect();
        for n in self.entity.npcs.values_mut() {
            let Some(s) = n.swarm.as_mut() else { continue };
            // only the timer sleeps: a mob that goes takes its swarm pets along (`~Mob`, `DestroyTempPets`)
            let expired = !n.asleep && s.duration.check();
            if !n.p_depop && (expired || !alive.contains(&s.owner)) {
                n.p_depop = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc_types::NpcType;

    fn swarm_pet(s: &mut Server, owner: u16, secs: u32) -> u16 {
        let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        n.pet = Some(PetState::new(
            owner,
            b"Owner".to_vec(),
            pet_type::SWARM,
            0,
            0,
        ));
        n.swarm = Some(SwarmInfo {
            owner_bonus: Default::default(),
            owner,
            duration: Timer::new(secs * 1000),
            target: 0,
        });
        s.add_npc(n)
    }

    /// A swarm pet is not its owner's `GetPet()`, it ends with its timer, and it goes with its owner.
    #[test]
    fn swarm_pets_expire_and_leave_with_their_owner() {
        use crate::client::Client;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let owner = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        let short = swarm_pet(&mut s, owner, 3);
        let long = swarm_pet(&mut s, owner, 60);
        assert!(s.pet_of(owner).is_none(), "a swarm pet is not the pet");
        s.swarm_pets_tick();
        assert!(!s.entity.npcs[&short].p_depop && !s.entity.npcs[&long].p_depop);
        crate::timer::set_for_test(3001);
        s.swarm_pets_tick();
        assert!(s.entity.npcs[&short].p_depop && !s.entity.npcs[&long].p_depop);
        // the owner leaves: DestroyTempPets
        s.remove_entity(owner, None);
        s.swarm_pets_tick();
        assert!(s.entity.npcs[&long].p_depop);
    }

    /// An attacker that hurts the owner draws its idle swarm pets, but not an engaged or aggro immune one.
    #[test]
    fn swarm_pets_turn_on_who_hurts_their_owner() {
        use crate::client::Client;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let owner = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        let idle = swarm_pet(&mut s, owner, 60);
        let busy = swarm_pet(&mut s, owner, 60);
        let immune = swarm_pet(&mut s, owner, 60);
        let mob = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.entity
            .npcs
            .get_mut(&busy)
            .unwrap()
            .combat
            .hate
            .add(other, 5, 0);
        s.entity.npcs.get_mut(&immune).unwrap().ai.special[50] = 1;
        s.swarm_defend_owner(owner, mob);
        // an attacker with BeingAggroImmunity is not hated by anything
        let shy = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&shy).unwrap().ai.special[crate::aggro::BEING_AGGRO_IMMUNITY] = 1;
        s.entity.npcs.get_mut(&idle).unwrap().combat.hate = Default::default();
        s.swarm_defend_owner(owner, shy);
        assert!(!s.entity.npcs[&idle].combat.hate.contains(shy));
        // (AddToHateList refused, SetTarget did not)
        assert_eq!(s.entity.npcs[&idle].combat.target, Some(shy));
        // `GetOwner()` of a swarm pet is its swarm owner, so it refuses it as "its own owner" (attack.cpp:3142)
        assert!(s.hate_refused(idle, owner));
        s.swarm_defend_owner(owner, mob);
        assert_eq!(s.entity.npcs[&idle].combat.target, Some(mob));
        assert!(s.entity.npcs[&idle].combat.hate.contains(mob));
        assert!(!s.entity.npcs[&busy].combat.hate.contains(mob));
        assert!(!s.entity.npcs[&immune].combat.hate.contains(mob));
    }

    /// A charm that fades: what hated the pet takes the former owner onto its list as `AddToHateList` allows (ClientAggroImmunity
    /// keeps a client off it), and so does the NPC itself.
    #[tokio::test]
    async fn what_hated_a_charmed_pet_takes_its_owner_unless_it_refuses_clients() {
        use crate::client::Client;
        crate::timer::set_for_test(0);
        for (immune, takes) in [(0, true), (1, false)] {
            let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
            // (a client that is not connected is nobody's enemy: attack.cpp:3065)
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            let owner = s.entity.add_client(c);
            let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.pet = Some(PetState::new(
                owner,
                b"Owner".to_vec(),
                pet_type::CHARMED,
                0,
                0,
            ));
            let pet = s.add_npc(n);
            let foe = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
            let foe_state = s.entity.npcs.get_mut(&foe).unwrap();
            foe_state.combat.hate.add(pet, 5, 0);
            foe_state.ai.special[49] = immune;
            let p = s.entity.npcs.get_mut(&pet).unwrap();
            p.ai.special[49] = immune;
            // NPC::taunting outlives the charm as the button left it
            (p.taunting, p.pet.as_mut().unwrap().taunting) = (!takes, takes);
            s.charm_faded(pet);
            assert_eq!(s.entity.npcs[&pet].is_taunting(), takes);
            let hates = |s: &Server, id: u16| s.entity.npcs[&id].combat.hate.contains(owner);
            assert_eq!(hates(&s, foe), takes, "foe, immune {immune}");
            assert_eq!(hates(&s, pet), takes, "pet, immune {immune}");
            assert!(!s.entity.npcs[&foe].combat.hate.contains(pet));
        }
    }

    /// `GetOwner()` of a swarm pet is its swarm owner (mob.cpp:4533), so its hit brings the owner onto the target's hate list
    /// (attack.cpp:3080, :3247).
    #[test]
    fn a_swarm_pet_brings_its_owner_onto_a_hate_list() {
        use crate::client::{Client, ClientState, ConnState};
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let owner = s.entity.add_client(c);
        let swarm = swarm_pet(&mut s, owner, 60);
        let mob = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.pet_owner_joins_hate(swarm, mob);
        assert!(s.entity.npcs[&mob].combat.hate.contains(owner));
    }

    /// The swarm pets that turn on the owner's attacker go through `AddToHateList`: AddRampage runs whether the hate is accepted
    /// or refused (a BeingAggroImmunity attacker), and the target is set either way.
    #[test]
    fn swarm_pets_turning_on_an_attacker_add_rampage_before_the_refusals() {
        use crate::client::Client;
        crate::timer::set_for_test(0);
        for shy in [false, true] {
            let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
            let owner =
                s.entity
                    .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
            let pet = swarm_pet(&mut s, owner, 60);
            let t = NpcType {
                special_abilities: format!("{},1", crate::special_attacks::spec::RAMPAGE),
                ..Default::default()
            };
            s.entity.npcs.get_mut(&pet).unwrap().npc_type = Arc::new(t);
            let mob = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
            s.entity.npcs.get_mut(&mob).unwrap().ai.special[crate::aggro::BEING_AGGRO_IMMUNITY] =
                i32::from(shy);
            s.swarm_defend_owner(owner, mob);
            let p = &s.entity.npcs[&pet];
            assert!(p.combat.rampage.contains(&mob), "rampage, shy {shy}");
            assert_eq!(p.combat.target, Some(mob), "target, shy {shy}");
            assert_eq!(p.combat.hate.contains(mob), !shy, "hate, shy {shy}");
        }
    }

    /// `AddTempPetsToHateListOnOwnerDamage` has no owner check (entity.cpp:4364): an idle swarm pet of one who hurts itself
    /// refuses the hate (its own owner) and still takes it as its target.
    #[tokio::test]
    async fn swarm_pets_of_one_who_hurts_itself_target_it_without_hate() {
        use crate::client::{Client, ClientState, ConnState};
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.max_hp = 100;
        c.current_hp = 100;
        let owner = s.entity.add_client(c);
        let pet = swarm_pet(&mut s, owner, 60);
        s.self_damage(owner, 10).await;
        let p = &s.entity.npcs[&pet];
        assert_eq!(p.combat.target, Some(owner));
        assert!(!p.combat.hate.contains(owner));
    }
}
