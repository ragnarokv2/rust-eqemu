//! Charm (SE_Charm, 22): the effect and its fade of zone/spell_effects.cpp, `Mob::PassCharmTargetRestriction`,
//! the charm part of `Mob::IsImmuneToSpell` (spells.cpp), `Mob::PassCharismaCheck` (aggro.cpp), the break check
//! of `Mob::DoBuffTic`, and what Client::Death, ~Mob and NPC::Death do with a charmed pet.
//!
//! A charmed NPC is a pet (`Npc::pet` with `pet_type::CHARMED`) for as long as the charm buff is on it, so
//! everything pets.rs does for a pet (the orders, following, defending the owner, the side it is on, the kill
//! credit) holds for it. It is no summoned pet where the two differ: it is never saved, `/pet get lost` does
//! nothing, it does not depop when the owner dies or leaves (the charm fades and it is an NPC again), and its
//! death starts its spawn point's timer.
//!
//! Only a client's charm of an NPC is ported: see PORTING_STATUS.md for what is not.

use eq_formulas::Mob;
use eq_formulas::spells::ResistOptions;
use eq_rof2::ops::{OP_Charm, OP_Death};

use crate::Server;
use crate::combat::FormulaRandom;
use crate::npc::EA_STANDING;
use crate::pets::{PetState, button, pet_type, sid as pet_sid};
use crate::spell_data::SpellData;

/// SpellEffect::Charm
pub const SE_CHARM: i32 = 22;
/// SpecialAbility::CharmImmunity
const CHARM_IMMUNITY: usize = 14;
/// AppearanceType::Pet: the parameter is the owner's entity id, 0 when the charm breaks
const AT_PET: u16 = 25;
/// Chat::Red
const RED: u32 = 13;
/// CANNOT_AFFECT_PC, CANNOT_CHARM_YET, CANNOT_CHARM (zone/string_ids.h)
const CANNOT_AFFECT_PC: u32 = 210;
const CANNOT_CHARM_YET: u32 = 248;
const CANNOT_CHARM: u32 = 267;

pub(crate) fn is_charm_spell(spell: &SpellData) -> bool {
    spell.formula.effect_id.contains(&SE_CHARM)
}

/// Charm_Struct: owner_id, pet_id, command (1: make pet, 0: release pet)
fn charm_packet(owner: u16, pet: u16, command: u32) -> Vec<u8> {
    let mut p = Vec::with_capacity(12);
    p.extend(u32::from(owner).to_le_bytes());
    p.extend(u32::from(pet).to_le_bytes());
    p.extend(command.to_le_bytes());
    p
}

impl Server {
    /// Mob::IsCharmed for an NPC.
    pub(crate) fn is_charmed(&self, id: u16) -> bool {
        self.entity.npcs.get(&id).is_some_and(|n| {
            n.pet
                .as_ref()
                .is_some_and(|p| p.pet_type == pet_type::CHARMED)
        })
    }

    /// Mob::PassCharmTargetRestriction for a client that casts on `target`; `tell` sends the lines
    /// (the cast's start does, the landing spell checks again without a word).
    pub(crate) fn pass_charm_target_restriction(
        &mut self,
        caster: u16,
        target: u16,
        tell: bool,
    ) -> bool {
        let line = if self.entity.clients.contains_key(&target) {
            Some(CANNOT_AFFECT_PC)
        } else if !self.entity.npcs.contains_key(&target) {
            // a corpse, nobody
            return false;
        } else if self.pet_of(caster).is_some() {
            Some(pet_sid::ONLY_ONE_PET)
        } else if self.entity.npcs[&target].pet.is_some() {
            Some(CANNOT_CHARM)
        } else {
            None
        };
        let Some(line) = line else {
            return true;
        };
        if tell && let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(RED, line);
        }
        false
    }

    /// The charm part of Mob::IsImmuneToSpell for a client's charm of an NPC: an NPC that cannot be
    /// charmed, or one over the level the spell takes. The caster is told (the NPC already hates it:
    /// a detrimental spell that lands or not adds its hate before this).
    pub(crate) fn charm_immune(&mut self, caster: u16, target: u16, spell: &SpellData) -> bool {
        let Some(n) = self.entity.npcs.get(&target) else {
            return false;
        };
        let limit = spell
            .formula
            .effect_id
            .iter()
            .position(|&e| e == SE_CHARM)
            .map_or(0, |i| spell.formula.max_value[i]);
        let line = if n.ai.ability(CHARM_IMMUNITY) != 0 {
            Some(CANNOT_CHARM)
        } else if limit != 0 && i32::from(n.level) > limit {
            // Spells:CharmAggroOverLevel reads as a resist instead
            (!self.rules.b("Spells:CharmAggroOverLevel")).then_some(CANNOT_CHARM_YET)
        } else {
            return false;
        };
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            match line {
                Some(line) => c.message_string(RED, line),
                None => c.message(RED, "Your target resisted the spell."),
            }
        }
        true
    }

    /// SE_Charm of Mob::SpellEffect: the NPC `target` becomes the pet of the client `caster`. `slot` is the
    /// buff the spell made, `resist` what the resist check left of the spell (0 to 100).
    pub(crate) fn charm_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        slot: usize,
        resist: f32,
        target_cha: i32,
    ) {
        // "can't be someone's pet unless we know who that someone is": here a client, and an NPC
        // that is nobody's pet yet
        let Some(owner_name) = self
            .entity
            .clients
            .get(&caster)
            .filter(|c| !c.combat.dead)
            .map(|c| c.name.clone())
        else {
            return;
        };
        if self.pet_of(caster).is_some()
            || self
                .entity
                .npcs
                .get(&target)
                .is_none_or(|n| n.pet.is_some())
        {
            return;
        }
        // RemoveDebuffs(this): what it cast on others ends
        self.fade_detrimental_buffs_by(target);
        // RemoveFromHateLists(this)
        self.remove_from_hate_lists(target);
        let Some(n) = self.entity.npcs.get_mut(&target) else {
            return;
        };
        // InterruptSpell, WipeHateList
        n.casting.active = None;
        n.combat.hate.clear();
        n.combat.target = None;
        crate::movement::stop_navigation(n);
        let mut state = PetState::new(caster, owner_name, pet_type::CHARMED, 0, 0);
        // SaveGuardSpotCharm
        state.guard_saved = Some(n.guard_point);
        n.pet = Some(state);
        n.appearance = EA_STANDING;
        // the duration: "charm spells with -1 in field 209 are all of fixed duration"
        if spell.formula.no_resist == 0
            && let Some(b) = n.buffs.slots.get_mut(slot).and_then(Option::as_mut)
        {
            let part = (resist as i32 + target_cha / 25).min(100);
            b.row.ticsremaining = part * b.row.ticsremaining / 100;
            n.buffs.mark_dirty();
        }
        // "Client has saved previous pet sit/stand - make all new pets stand and follow on charm."
        for (b, s) in [
            (button::SIT, 0),
            (button::FOLLOW, 1),
            (button::GUARD, 0),
            (button::STOP, 0),
        ] {
            self.pet_button(caster, b, s);
        }
        self.entity
            .queue_clients(None, false, OP_Charm, &charm_packet(caster, target, 1));
        self.send_pet_buffs(target);
        self.send_appearance(target, AT_PET, u32::from(caster), true);
    }

    /// EntityList::RemoveDebuffs: every detrimental buff `caster` put on somebody ends.
    fn fade_detrimental_buffs_by(&mut self, caster: u16) {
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
                    .filter_map(|(i, b)| b.as_ref().map(|b| (i, b)))
                    .filter(|(_, b)| {
                        b.caster == caster
                            && self
                                .spells
                                .get(b.row.spell_id)
                                .is_some_and(|s| s.formula.detrimental)
                    })
                    .map(|(i, _)| i)
                    .collect()
            });
            for slot in slots {
                self.fade_spell_buff(id, slot);
            }
        }
    }

    /// EntityList::RemoveFromHateLists: no NPC hates `id` any more.
    pub(crate) fn remove_from_hate_lists(&mut self, id: u16) {
        for n in self.entity.npcs.values_mut() {
            if !n.combat.hate.contains(id) {
                continue;
            }
            n.combat.hate.remove(id);
            n.combat.rampage.retain(|&r| r != id);
            if n.combat.target == Some(id) {
                n.combat.target = n.combat.hate.target();
            }
        }
    }

    /// Mob::BuffFadeByEffect(SE_Charm).
    pub(crate) fn fade_charm(&mut self, id: u16) {
        let slots: Vec<usize> = self.entity.npcs.get(&id).map_or(vec![], |n| {
            n.buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id)))
                .filter(|&(_, spell)| self.spells.get(spell).is_some_and(|s| is_charm_spell(s)))
                .map(|(i, _)| i)
                .collect()
        });
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// The owner is gone (dead, out of the zone): `SetPet(0)`, then the charm fades. The NPC does not
    /// turn on a client that is not there.
    pub(crate) fn release_charmed_pet(&mut self, pet: u16) {
        if !self.is_charmed(pet) {
            return;
        }
        if let Some(p) = self.entity.npcs.get_mut(&pet).and_then(|n| n.pet.as_mut()) {
            p.owner = 0;
        }
        self.fade_charm(pet);
        // a script kept the buff (EVENT_SPELL_FADE), or it was gone already: the pet is none all the same
        self.charm_faded(pet);
    }

    /// SE_Charm of Mob::BuffFadeBySlot: the pet is an NPC again. With its owner still there it turns on
    /// the owner, and so does everybody who fought the pet; with the owner gone the fights just end.
    pub(crate) fn charm_faded(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let Some(state) = n.pet.take_if(|p| p.pet_type == pet_type::CHARMED) else {
            return;
        };
        // RestoreGuardSpotCharm
        if let Some(g) = state.guard_saved {
            n.guard_point = g;
        }
        crate::movement::stop_navigation(n);
        n.appearance = EA_STANDING;
        let owner = Some(state.owner).filter(|o| {
            self.entity
                .clients
                .get(o)
                .is_some_and(|c| c.connected() && !c.zoning && !c.combat.dead)
        });
        self.send_appearance(id, AT_PET, 0, true);
        match owner {
            Some(owner) => {
                // EntityList::ReplaceWithTarget: who hated the pet hates the owner in its place
                for other in self.entity.npcs.values_mut() {
                    if other.id == id || !other.combat.hate.contains(id) {
                        continue;
                    }
                    other.combat.hate.remove(id);
                    other.combat.rampage.retain(|&r| r != id);
                    other.combat.hate.add(owner, 1, 0);
                    if other.combat.target == Some(id) {
                        other.combat.target = other.combat.hate.target();
                    }
                }
                // WipeHateList, AddToHateList(owner, 1, 0)
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.combat.hate.clear();
                    n.combat.hate.add(owner, 1, 0);
                    n.combat.target = Some(owner);
                }
                self.entity
                    .queue_clients(None, false, OP_Charm, &charm_packet(owner, id, 0));
                // the pet window's buttons fall back with the pet gone
                self.pet_button(owner, button::SIT, 0);
            }
            None => {
                self.remove_from_hate_lists(id);
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.casting.active = None;
                    n.combat.hate.clear();
                    n.combat.target = None;
                }
                // "If NPC targeting charmed pet are in process of casting on it ... stop the cast"
                for other in self.entity.npcs.values_mut() {
                    if other
                        .casting
                        .active
                        .as_ref()
                        .is_some_and(|c| c.target == Some(id))
                    {
                        other.casting.active = None;
                    }
                }
            }
        }
    }

    /// Mob::PassCharismaCheck for a charm spell, asked every tic of the buff: false breaks the charm.
    pub(crate) fn pass_charisma_check(
        &mut self,
        target: &Mob,
        caster: &Mob,
        spell: &SpellData,
    ) -> bool {
        let s = &spell.formula;
        // "If charm spell has this set(-1), it can not break till end of duration."
        if s.resist_difficulty <= -600 || s.no_resist != 0 {
            return true;
        }
        let Some(zone) = self.zone.as_mut() else {
            return true;
        };
        let mut rng = FormulaRandom(zone.spawns.random.as_mut());
        // "The mob has a default 25% chance of being allowed a resistance check against the charm."
        if zone_int(&mut rng, 0, 99) > self.rules.i("Spells:CharmBreakCheckChance") {
            return true;
        }
        let resist = self.rules.f().resist_spell(
            target,
            &self.rules.formula,
            s.resist_type as u8,
            spell.id,
            s,
            Some(caster),
            None,
            ResistOptions {
                charisma_check: self.rules.b("Spells:CharismaCharmDuration"),
                charm_tick: true,
                ..Default::default()
            },
            &mut rng,
        );
        // (Total Domination, the SE_CharmBreakChance bonus, is not computed here)
        resist == 100.0
    }

    /// DoBuffTic's SE_Charm when the check failed: the charm fades, and the NPC is out of every fight
    /// with other NPCs (its owner stays on its list).
    pub(crate) fn charm_break(&mut self, id: u16) {
        self.fade_charm(id);
        self.remove_from_hate_lists(id);
        let npcs: Vec<u16> = self.entity.npcs.get(&id).map_or(vec![], |n| {
            n.combat
                .hate
                .ids()
                .filter(|h| self.entity.npcs.contains_key(h))
                .collect()
        });
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            for h in npcs {
                n.combat.hate.remove(h);
            }
            n.combat.target = n.combat.hate.target();
        }
    }

    /// Each pass (pets_tick): a charmed pet whose owner is gone or dead, or whose charm buff is gone some
    /// other way, is an NPC again.
    pub(crate) fn charmed_pets_tick(&mut self) {
        let mut release = vec![];
        let mut faded = vec![];
        for n in self.entity.npcs.values() {
            let Some(p) = n.pet.as_ref().filter(|p| p.pet_type == pet_type::CHARMED) else {
                continue;
            };
            if self
                .entity
                .clients
                .get(&p.owner)
                .is_none_or(|c| c.combat.dead)
            {
                release.push(n.id);
            } else if !n.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| is_charm_spell(s))
            }) {
                faded.push(n.id);
            }
        }
        for id in release {
            self.release_charmed_pet(id);
        }
        for id in faded {
            self.charm_faded(id);
        }
    }

    /// The charmed pets of `owner` when the owner dies, leaves or is removed.
    pub(crate) fn release_charmed_pets_of(&mut self, owner: u16) {
        let pets: Vec<u16> = self
            .entity
            .npcs
            .values()
            .filter(|n| {
                n.pet
                    .as_ref()
                    .is_some_and(|p| p.pet_type == pet_type::CHARMED && p.owner == owner)
            })
            .map(|n| n.id)
            .collect();
        for pet in pets {
            self.release_charmed_pet(pet);
        }
    }

    /// NPC::Death for a charmed NPC: its script's EVENT_DEATH, OP_Death, the spawn point's timer; no
    /// corpse (`!HasOwner()`), no faction hits (`!IsCharmed()`) and no experience (the owner is a client).
    pub(crate) async fn charmed_npc_death(
        &mut self,
        target: u16,
        source: u16,
        hit: &eq_formulas::combat::DamageHitInfo,
        spell: Option<u16>,
    ) {
        if self.quest_npc_death(target, Some(source), hit) != 0 {
            if let Some(n) = self.entity.npcs.get_mut(&target) {
                n.current_hp = 0;
            }
            return;
        }
        let Some(n) = self.take_npc(target) else {
            return;
        };
        let owner = n.pet.as_ref().map(|p| p.owner);
        self.entity.queue_clients(
            None,
            false,
            OP_Death,
            &crate::death::death_packet(target, source, 0, hit, spell),
        );
        if let Some(z) = self.zone.as_mut()
            && let Some(spawn) = z
                .spawns
                .spawn2_list
                .iter_mut()
                .find(|s| s.npc == Some(target))
        {
            let duration = spawn.death_reset(true, z.spawns.random.as_mut());
            if let Some(seconds) = duration {
                self.update_respawn_time(n.spawn2_id, seconds).await;
            }
        }
        self.release_entity_id(target, 1);
        if let Some(o) = owner {
            self.pet_button(o, button::SIT, 0);
        }
        self.quest_npc_death_complete(&n, Some(source), hit, None);
        self.quest_flush().await;
    }
}

/// `zone->random.Int(low, high)`
fn zone_int(rng: &mut FormulaRandom, low: i32, high: i32) -> i32 {
    use eq_formulas::rng::EqRandom;
    rng.int(low, high)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage};

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::pets::{CmdCtx, cmd};

    const CHARM: u16 = 300;

    /// A charm for 20 tics on any target up to level `max_level` (0: any level), unresisted.
    fn charm(max_level: i32) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), CHARM);
        spell.formula.effect_id = [254; 12];
        spell.formula.effect_id[0] = SE_CHARM;
        spell.formula.formula[0] = 100;
        spell.formula.base_value[0] = 1;
        spell.formula.max_value[0] = max_level;
        spell.formula.buff_duration_formula = 3;
        spell.formula.buff_duration = 20;
        spell.formula.detrimental = true;
        spell.formula.target_type = 5;
        spell.formula.resist_type = 0;
        spell
    }

    fn npc(s: &mut Server, level: u8, special: &str, at: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level,
                max_hp: 100,
                current_hp: 100,
                special_abilities: special.into(),
                ..Default::default()
            }),
            0,
            at,
            None,
        ))
    }

    fn client(s: &mut Server, name: &[u8]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 14;
        c.level = 30;
        c.name = name.to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.mana = 500;
        s.entity.add_client(c)
    }

    /// A zone, an enchanter and a level 10 NPC with a guard spot.
    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().can_combat = true;
        s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 600;
        s.spells.insert_for_test(charm(0));
        let caster = client(&mut s, b"Ench");
        let target = npc(&mut s, 10, "", [5.0, 5.0, 0.0, 0.0]);
        s.entity.npcs.get_mut(&target).unwrap().guard_point = [5.0, 5.0, 0.0, 64.0];
        (s, caster, target)
    }

    async fn cast(s: &mut Server, caster: u16, target: u16, spell: &SpellData) {
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, spell).await;
    }

    /// The eqstr ids the client was sent since the last look.
    fn lines(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter_map(|(op, b)| {
                let at = if *op == OP_SimpleMessage {
                    0
                } else if *op == OP_FormattedMessage {
                    4
                } else {
                    return None;
                };
                Some(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()))
            })
            .collect();
        c.outbox.clear();
        out
    }

    fn charm_packets(s: &Server, id: u16) -> Vec<Vec<u8>> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Charm)
            .map(|(_, b)| b.clone())
            .collect()
    }

    #[tokio::test]
    async fn a_charmed_npc_is_its_caster_s_pet() {
        let (mut s, caster, target) = world();
        let other = npc(&mut s, 10, "", [9.0, 9.0, 0.0, 0.0]);
        // it was in a fight, and so was somebody with it
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(caster, 500, 0);
        s.entity
            .npcs
            .get_mut(&other)
            .unwrap()
            .combat
            .hate
            .add(target, 50, 0);
        cast(&mut s, caster, target, &charm(0)).await;
        assert_eq!(s.pet_of(caster), Some(target));
        assert!(s.is_charmed(target));
        let n = &s.entity.npcs[&target];
        assert!(n.combat.hate.is_empty(), "its fights are over");
        assert!(
            n.buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == CHARM)
        );
        assert_eq!(n.pet.as_ref().unwrap().owner_name, b"Ench");
        assert!(!s.entity.npcs[&other].combat.hate.contains(target));
        assert_eq!(
            charm_packets(&s, caster),
            vec![charm_packet(caster, target, 1)]
        );
        // the spawn of a client that zones in later names the owner
        let spawn = s.entity.npcs[&target].create_spawn_packet(&s.rules);
        assert_eq!({ spawn.spawn.petOwnerId }, u32::from(caster));
    }

    #[tokio::test]
    async fn who_cannot_be_charmed() {
        let (mut s, caster, target) = world();
        // an NPC that cannot be charmed says so and hates the caster
        let immune = npc(&mut s, 10, "14,1", [1.0; 4]);
        cast(&mut s, caster, immune, &charm(0)).await;
        assert!(!s.is_charmed(immune));
        assert!(
            s.entity.npcs[&immune]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        assert!(s.entity.npcs[&immune].combat.hate.contains(caster));
        assert_eq!(lines(&mut s, caster), vec![CANNOT_CHARM]);
        // one over the spell's level
        let high = npc(&mut s, 30, "", [1.0; 4]);
        cast(&mut s, caster, high, &charm(25)).await;
        assert!(!s.is_charmed(high));
        assert_eq!(lines(&mut s, caster), vec![CANNOT_CHARM_YET]);
        // one at the level is charmed, and nobody has two pets
        cast(&mut s, caster, target, &charm(10)).await;
        assert!(s.is_charmed(target));
        lines(&mut s, caster);
        let second = npc(&mut s, 5, "", [1.0; 4]);
        assert!(!s.pass_charm_target_restriction(caster, second, true));
        assert_eq!(lines(&mut s, caster), vec![pet_sid::ONLY_ONE_PET]);
        cast(&mut s, caster, second, &charm(0)).await;
        assert!(!s.is_charmed(second));
        assert!(
            s.entity.npcs[&second]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        // somebody's pet is not charmed away, and a player is not charmed
        let rival = client(&mut s, b"Rival");
        assert!(!s.pass_charm_target_restriction(rival, target, true));
        assert_eq!(lines(&mut s, rival), vec![CANNOT_CHARM]);
        cast(&mut s, rival, target, &charm(0)).await;
        assert_eq!(s.pet_of(caster), Some(target));
        assert_eq!(s.pet_of(rival), None);
        assert!(!s.pass_charm_target_restriction(rival, caster, true));
        assert_eq!(lines(&mut s, rival), vec![CANNOT_AFFECT_PC]);
    }

    /// ApplyBardPulse: the song goes on while the charm holds and takes the NPC again when it is gone.
    #[tokio::test]
    async fn a_charm_song_takes_the_npc_again_when_the_charm_runs_out() {
        let (mut s, caster, target) = world();
        s.entity.clients.get_mut(&caster).unwrap().class_ = 8;
        let mut song = charm(0);
        song.formula.classes = [255; 16];
        song.formula.classes[7] = 10;
        song.formula.buff_duration = 1;
        song.range = 100.0;
        s.spells.insert_for_test(song.clone());
        assert!(crate::bard::is_pulsing_song(&song));
        cast(&mut s, caster, target, &song).await;
        s.start_song(caster, &Arc::new(song), 0, target);
        assert!(s.is_charmed(target));
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();

        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        s.process_bard_songs().await;
        assert!(s.is_charmed(target), "the first tic leaves it");
        assert!(
            lines(&mut s, caster).is_empty(),
            "and the pulse says nothing"
        );

        crate::timer::set_for_test(12_002);
        s.process_spell_ticks().await;
        assert!(!s.is_charmed(target), "the charm ran out");
        assert!(s.entity.npcs[&target].combat.hate.contains(caster));
        s.process_bard_songs().await;
        assert!(s.is_charmed(target), "the next pulse took it again");
        assert_eq!(s.pet_of(caster), Some(target));
        assert!(s.entity.npcs[&target].combat.hate.is_empty());
        assert!(s.entity.clients[&caster].casting.song.is_some());
    }

    #[tokio::test]
    async fn the_charm_runs_out_and_the_npc_turns_on_its_owner() {
        let (mut s, caster, target) = world();
        let foe = npc(&mut s, 10, "", [9.0, 9.0, 0.0, 0.0]);
        let mut short = charm(0);
        short.formula.buff_duration = 1;
        s.spells.insert_for_test(short.clone());
        cast(&mut s, caster, target, &short).await;
        assert!(s.is_charmed(target));
        // the pet was sent somewhere and fought somebody
        s.entity.npcs.get_mut(&target).unwrap().guard_point = [50.0, 50.0, 0.0, 0.0];
        s.entity
            .npcs
            .get_mut(&foe)
            .unwrap()
            .combat
            .hate
            .add(target, 80, 0);
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(foe, 80, 0);
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        for time in [6001, 12002] {
            crate::timer::set_for_test(time);
            s.process_spell_ticks().await;
        }
        assert!(!s.is_charmed(target));
        assert_eq!(s.pet_of(caster), None);
        let n = &s.entity.npcs[&target];
        assert!(
            n.pet.is_none() && !n.p_depop,
            "an NPC again, and still here"
        );
        assert_eq!(n.guard_point, [5.0, 5.0, 0.0, 64.0], "its own guard spot");
        assert_eq!(n.combat.hate.ids().collect::<Vec<_>>(), vec![caster]);
        // who fought the pet has the owner in its place
        let f = &s.entity.npcs[&foe];
        assert!(!f.combat.hate.contains(target) && f.combat.hate.contains(caster));
        assert_eq!(
            charm_packets(&s, caster),
            vec![charm_packet(caster, target, 0)]
        );
    }

    /// The break check of every tic: an NPC that resists throws the charm off, and is out of the fights
    /// its owner sent it into.
    #[tokio::test]
    async fn the_charm_breaks_when_the_npc_resists_a_tic() {
        let (mut s, caster, _) = world();
        s.rules.set("Spells:CharmBreakCheckChance", "100");
        let target = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 60,
                max_hp: 100,
                current_hp: 100,
                combat: crate::combat_data::NpcCombatData {
                    resists: [2000, 0, 0, 0, 0, 0, 0],
                    ..Default::default()
                },
                ..Default::default()
            }),
            0,
            [5.0, 5.0, 0.0, 0.0],
            None,
        ));
        let foe = npc(&mut s, 10, "", [9.0, 9.0, 0.0, 0.0]);
        let mut magic = charm(0);
        magic.formula.resist_type = 1;
        s.spells.insert_for_test(magic.clone());
        // the first check is given (an override that nothing resists)
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell_with(caster, target, &mob, &magic, Some(-100_000))
            .await;
        assert!(s.is_charmed(target));
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(foe, 80, 0);
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(!s.is_charmed(target));
        let n = &s.entity.npcs[&target];
        assert!(
            n.buffs
                .slots
                .iter()
                .flatten()
                .all(|b| b.row.spell_id != CHARM)
        );
        assert_eq!(n.combat.hate.ids().collect::<Vec<_>>(), vec![caster]);
    }

    /// A charm that cannot be resisted (field 209) holds for its whole time whatever the NPC's resists.
    #[tokio::test]
    async fn a_charm_of_fixed_duration_does_not_break() {
        let (mut s, caster, _) = world();
        s.rules.set("Spells:CharmBreakCheckChance", "100");
        let target = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 60,
                max_hp: 100,
                current_hp: 100,
                combat: crate::combat_data::NpcCombatData {
                    resists: [2000, 0, 0, 0, 0, 0, 0],
                    ..Default::default()
                },
                ..Default::default()
            }),
            0,
            [5.0; 4],
            None,
        ));
        let mut fixed = charm(0);
        fixed.formula.resist_type = 1;
        fixed.formula.no_resist = 1;
        s.spells.insert_for_test(fixed.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell_with(caster, target, &mob, &fixed, Some(-100_000))
            .await;
        let tics = |s: &Server| {
            s.entity.npcs[&target]
                .buffs
                .slots
                .iter()
                .flatten()
                .next()
                .map(|b| b.row.ticsremaining)
        };
        let before = tics(&s);
        for i in 1..=5 {
            crate::timer::set_for_test(6001 * i);
            s.process_spell_ticks().await;
        }
        assert!(s.is_charmed(target));
        assert_eq!(tics(&s), before.map(|t| t - 5));
    }

    #[tokio::test]
    async fn a_dead_owner_s_pet_is_an_npc_again_and_leaves_the_corpse_alone() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &charm(0)).await;
        let foe = npc(&mut s, 10, "", [9.0, 9.0, 0.0, 0.0]);
        s.entity
            .npcs
            .get_mut(&foe)
            .unwrap()
            .combat
            .hate
            .add(target, 80, 0);
        // Client::Death: the pet goes first
        s.depop_pet_of(caster);
        let n = &s.entity.npcs[&target];
        assert!(n.pet.is_none() && !n.p_depop);
        assert!(n.combat.hate.is_empty(), "nobody to turn on");
        assert!(
            n.buffs
                .slots
                .iter()
                .flatten()
                .all(|b| b.row.spell_id != CHARM)
        );
        assert!(!s.entity.npcs[&foe].combat.hate.contains(target));
        assert!(!s.entity.npcs[&foe].combat.hate.contains(caster));
    }

    #[tokio::test]
    async fn an_owner_who_leaves_the_zone_leaves_the_npc_behind() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &charm(0)).await;
        s.remove_entity(caster, None);
        s.pets_tick();
        let n = &s.entity.npcs[&target];
        assert!(n.pet.is_none() && !n.p_depop);
        assert!(n.combat.hate.is_empty());
        // and one whose owner is only marked dead is found by the pass
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &charm(0)).await;
        s.entity.clients.get_mut(&caster).unwrap().combat.dead = true;
        s.pets_tick();
        assert!(s.entity.npcs[&target].pet.is_none());
        assert!(!s.entity.npcs[&target].p_depop);
    }

    /// A charm buff that went some other way (a dispel, a script) ends the charm at the next pass.
    #[tokio::test]
    async fn no_charm_without_its_buff() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &charm(0)).await;
        s.entity.npcs.get_mut(&target).unwrap().buffs.slots.clear();
        s.pets_tick();
        assert!(!s.is_charmed(target));
        assert!(s.entity.npcs[&target].combat.hate.contains(caster));
    }

    #[tokio::test]
    async fn a_charmed_npc_dies_without_a_corpse() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &charm(0)).await;
        let hit = eq_formulas::combat::DamageHitInfo::default();
        s.npc_death(target, caster, &hit, None).await;
        assert!(!s.entity.npcs.contains_key(&target));
        assert!(s.entity.corpses.is_empty());
        assert_eq!(s.pet_of(caster), None);
        assert!(
            s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_Death)
        );
    }

    /// Through the NPC pass of the loop: the pet follows `/pet attack`, hurts what it is sent at, and
    /// what it fights hates pet and owner; when the charm is gone the NPC goes for its owner.
    #[tokio::test]
    async fn a_charmed_pet_fights_for_its_owner_and_then_against() {
        let (mut s, caster, target) = world();
        s.rules.set("Spells:CharmBreakCheckChance", "0");
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.position = [6.0, 6.0, 0.0, 0.0];
            c.max_hp = 100_000;
            c.set_combat_hp(100_000);
        }
        let foe = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100_000,
                current_hp: 100_000,
                ..Default::default()
            }),
            0,
            [7.0, 5.0, 0.0, 0.0],
            None,
        ));
        for id in [target, foe] {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.spawned = true;
            n.max_hp = 100_000;
            n.current_hp = 100_000;
        }
        cast(&mut s, caster, target, &charm(0)).await;
        assert!(s.is_charmed(target));
        // /pet attack <foe>
        let mut p: eq_rof2::structs::emu::PetCommand_Struct = eq_rof2::pod::zeroed();
        p.command = cmd::ATTACK;
        p.target = u32::from(foe);
        s.handle_pet_commands(caster, eq_rof2::pod::bytes(&p)).await;
        assert!(s.entity.npcs[&target].combat.hate.contains(foe));
        let mut now = 0;
        for _ in 0..600 {
            now += 33;
            crate::timer::set_for_test(now);
            s.npc_process_all().await;
        }
        let f = &s.entity.npcs[&foe];
        assert!(f.current_hp < 100_000, "the pet hit it");
        assert!(
            f.combat.hate.contains(target) && f.combat.hate.contains(caster),
            "{:?} (pet {target}, owner {caster})",
            f.combat.hate.entries().collect::<Vec<_>>()
        );
        assert!(
            s.entity.npcs[&target].current_hp < 100_000,
            "and was hit back"
        );
        let hp = s.entity.clients[&caster].combat_hp();
        // the charm is taken off: the NPC and its foe are on the owner now
        s.fade_charm(target);
        assert!(!s.is_charmed(target));
        for _ in 0..600 {
            now += 33;
            crate::timer::set_for_test(now);
            s.npc_process_all().await;
        }
        assert!(
            s.entity.clients[&caster].combat_hp() < hp,
            "the owner is hit"
        );
        assert_eq!(s.entity.npcs[&target].combat.target, Some(caster));
    }

    /// OP_CastSpell: a charm for animals refuses another kind of creature with the line, and a client
    /// with a pet is told so before the cast begins.
    #[tokio::test]
    async fn the_cast_begins_only_at_a_target_the_charm_takes() {
        let (mut s, caster, humanoid) = world();
        let mut animal_charm = charm(0);
        animal_charm.formula.target_type = crate::spell_targets::st::ANIMAL;
        animal_charm.formula.classes = [1; 16];
        animal_charm.range = 100.0;
        s.spells.insert_for_test(animal_charm);
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            // a GM never fizzles
            c.pp.gm = 1;
            c.pp.mem_spells[0] = u32::from(CHARM);
        }
        let wolf = npc(&mut s, 10, "", [6.0, 6.0, 0.0, 0.0]);
        s.entity.npcs.get_mut(&wolf).unwrap().bodytype = 21;
        let bear = npc(&mut s, 10, "", [4.0, 4.0, 0.0, 0.0]);
        s.entity.npcs.get_mut(&bear).unwrap().bodytype = 21;
        let cast_at = |target: u16| {
            let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
            r.slot = 0;
            r.spell_id = u32::from(CHARM);
            r.inventoryslot = 0xFFFF;
            r.target_id = u32::from(target);
            eq_rof2::pod::to_vec(&r)
        };
        s.handle_cast_spell(caster, &cast_at(humanoid)).await;
        assert!(!s.is_charmed(humanoid));
        // CANNOT_AFFECT_NPC
        assert_eq!(lines(&mut s, caster), vec![251]);
        s.handle_cast_spell(caster, &cast_at(wolf)).await;
        assert!(s.is_charmed(wolf), "no cast time: it landed");
        lines(&mut s, caster);
        // the recast and the recovery are over
        crate::timer::set_for_test(600_000);
        s.handle_cast_spell(caster, &cast_at(bear)).await;
        assert!(!s.is_charmed(bear));
        assert_eq!(lines(&mut s, caster), vec![pet_sid::ONLY_ONE_PET]);
    }

    #[test]
    fn a_charmed_pet_does_not_get_lost() {
        let aa = |_: u32| false;
        let cx = CmdCtx {
            feared: false,
            aa: &aa,
            feign_chance: 0,
            feign_roll: 0,
        };
        let mut charmed = PetState::new(1, b"Ench".to_vec(), pet_type::CHARMED, 0, 0);
        assert!(charmed.command(cmd::GETLOST, &cx).is_empty());
        // it takes the other orders like any pet
        assert!(!charmed.command(cmd::GUARDHERE, &cx).is_empty());
        let mut summoned = PetState::new(1, b"Ench".to_vec(), pet_type::NORMAL, 1, 0);
        assert!(!summoned.command(cmd::GETLOST, &cx).is_empty());
    }

    #[test]
    fn spells_for_one_kind_of_creature() {
        use crate::spell_targets::{body_type_fits, st};
        // an animal charm takes animals only
        assert!(body_type_fits(st::ANIMAL, 21));
        assert!(!body_type_fits(st::ANIMAL, 1));
        for body in [3, 8, 12] {
            assert!(body_type_fits(st::UNDEAD, body));
        }
        assert!(!body_type_fits(st::UNDEAD, 21));
        for body in [24, 27, 28] {
            assert!(body_type_fits(st::SUMMONED, body));
        }
        assert!(body_type_fits(st::GIANT, 9) && body_type_fits(st::DRAGON, 30));
        assert!(!body_type_fits(st::PLANT, 26) && body_type_fits(st::PLANT, 25));
        // every other target type takes anybody
        assert!(body_type_fits(st::TARGET, 1) && body_type_fits(st::TARGET, 21));
    }
}
