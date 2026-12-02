//! Mesmerise, spell fear, memory blur and the lull line: zone/spell_effects.cpp `SpellEffect::Mez`, `Fear`,
//! `WipeHateList` (their landing, tic and fade parts) and `Mob::GetMemoryBlurChance`, spells.cpp
//! `Mob::Mesmerize` and the mez and fear parts of `IsImmuneToSpell`, attack.cpp (damage wakes a mesmerised
//! mob), bonuses.cpp `ChangeFrenzyRad` / `Harmony` and fearpath.cpp - upstream 57a09d4.
//!
//! Whether a mob is mesmerised or frightened is read from its buffs when they are recalculated
//! (`Buffs::mezzed`, `Buffs::feared`, like `rooted`), so the state ends with the last such buff. A
//! mesmerised mob is held like a stunned one (`MobState::held`). A frightened NPC runs with the fear
//! pathing the low-health flee already uses (ai.rs).
//!
//! Not ported: fear on a client (the server would have to walk the client: `AI_Start`), so a client
//! is never frightened; blindness; `SpellEffect::IncreaseChanceMemwipe`; the War Cry immunity; the
//! stun that stands in for fear with `Combat:EnableFearPathing` off (an NPC then keeps fighting).

use eq_formulas::Mob;
use eq_formulas::spells::ResistOptions;

use crate::Server;
use crate::combat::FormulaRandom;
use crate::npc::APPEARANCE_ANIMATION;
use crate::spell_data::SpellData;

/// SpellEffect::Lull
pub(crate) const SE_LULL: i32 = 18;
pub(crate) const SE_FEAR: i32 = 23;
pub(crate) const SE_CHANGE_FRENZY_RAD: i32 = 30;
pub(crate) const SE_MEZ: i32 = 31;
pub(crate) const SE_WIPE_HATE_LIST: i32 = 63;
pub(crate) const SE_HARMONY: i32 = 86;

/// SpecialAbility::MesmerizeImmunity, FearImmunity
const MEZ_IMMUNITY: usize = 13;
const FEAR_IMMUNITY: usize = 17;
/// SpecialAbility::PacifyImmunity
const PACIFY_IMMUNITY: usize = 31;

const RED: u32 = 13;
const CHAT_SHOUT: u32 = 262;
const CHAT_SPELL_WORN_OFF: u32 = 284;
const CHAT_SPELL_FAILURE: u32 = 289;
/// "Your target cannot be mesmerized."
const CANNOT_MEZ: u32 = 239;
/// "Your target cannot be mesmerized (with this spell)."
const CANNOT_MEZ_WITH_SPELL: u32 = 240;
/// "Your target is immune to fear spells."
const IMMUNE_FEAR: u32 = 243;
/// "Your target is immune to changes in its attack speed."
const IMMUNE_ATKSPEED: u32 = 242;
/// SpecialAbility::SlowImmunity, SpellEffect::AttackSpeed
const SLOW_IMMUNITY: usize = 12;
const SE_ATTACK_SPEED: i32 = 11;
/// "Your target looks unaffected."
const SPELL_NO_EFFECT: u32 = 268;
/// "Your target is too high of a level for your fear spell."
const FEAR_TOO_HIGH: u32 = 9035;
/// "%1 has been awakened by %2."
const HAS_BEEN_AWAKENED: u32 = 9037;
/// Animation::Standing
const ANIMATION_STANDING: u32 = 100;

pub(crate) fn is_mez_spell(s: &SpellData) -> bool {
    s.formula.effect_id.contains(&SE_MEZ)
}

pub(crate) fn is_fear_spell(s: &SpellData) -> bool {
    s.formula.effect_id.contains(&SE_FEAR)
}

/// IsHarmonySpell: the lull line (lull, harmony, pacify)
pub(crate) fn is_harmony_spell(s: &SpellData) -> bool {
    s.formula
        .effect_id
        .iter()
        .any(|e| matches!(*e, SE_CHANGE_FRENZY_RAD | SE_HARMONY | SE_LULL))
}

/// Mob::GetMemoryBlurChance for a caster of `level` and `cha`: the spell's chance, a tenth of the
/// charisma (15 at most) and a part for the level that shrinks from 100 below 17 to 25 above 53.
pub(crate) fn memory_blur_chance(base: i64, level: i32, cha: i32) -> i32 {
    let cha_mod = (cha / 10).min(15);
    let lvl_mod = if level < 17 {
        100
    } else if level > 53 {
        25
    } else {
        100 - (level - 16) * 2
    };
    (i64::from(cha_mod + lvl_mod) + base).clamp(0, i64::from(i32::MAX)) as i32
}

impl Server {
    /// `Mob::IsMezzed`
    pub(crate) fn is_mezzed(&self, id: u16) -> bool {
        self.entity.mob_ref(id).is_some_and(|m| m.buffs.mezzed)
    }

    /// The mez and fear parts of Mob::IsImmuneToSpell; the caster is told why. (The hate a refused
    /// spell earns was given when the spell touched the target.)
    pub(crate) fn crowd_control_immune(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> bool {
        let Some(t) = self.entity.mob_ref(target) else {
            return false;
        };
        let level = i32::from(t.level);
        let target_is_client = self.entity.clients.contains_key(&target);
        let special = |id: usize| {
            self.entity.npcs.get(&target).is_some_and(|n| {
                crate::combat_data::ability(&n.npc_type.special_abilities, id).0 != 0
            })
        };
        let caster_is_npc = self.entity.npcs.contains_key(&caster);
        let caster_gm = self
            .entity
            .clients
            .get(&caster)
            .is_some_and(|c| c.pp.gm != 0);
        let f = &spell.formula;
        let mut refusal = None;
        if let Some(i) = f.effect_id.iter().position(|&e| e == SE_MEZ) {
            if special(MEZ_IMMUNITY) {
                refusal = Some((CHAT_SPELL_FAILURE, CANNOT_MEZ));
            } else if level > f.max_value[i]
                && !(caster_is_npc && self.rules.b("Spells:NPCIgnoreBaseImmunity"))
            {
                refusal = Some((CHAT_SPELL_FAILURE, CANNOT_MEZ_WITH_SPELL));
            }
        }
        // "slow and haste spells": neither lands on an NPC whose attack speed cannot change
        if refusal.is_none() && special(SLOW_IMMUNITY) && f.effect_id.contains(&SE_ATTACK_SPEED) {
            refusal = Some((RED, IMMUNE_ATKSPEED));
        }
        if refusal.is_none()
            && let Some(i) = f.effect_id.iter().position(|&e| e == SE_FEAR)
        {
            if special(FEAR_IMMUNITY) {
                refusal = Some((RED, IMMUNE_FEAR));
            } else if target_is_client && !caster_is_npc && !caster_gm {
                // clients do not frighten each other
                refusal = Some((RED, IMMUNE_FEAR));
            } else if f.max_value[i] != 0 && level > f.max_value[i] {
                refusal = Some((CHAT_SHOUT, FEAR_TOO_HIGH));
            }
        }
        let Some((color, line)) = refusal else {
            return false;
        };
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(color, line);
        }
        true
    }

    /// SpellOnTarget's Mob::HarmonySpellLevelCheck for a client's lull: a target over the level of
    /// any of its parts, or immune to pacify, "looks unaffected". True when the spell may go on.
    pub(crate) fn harmony_level_check(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> bool {
        if !is_harmony_spell(spell) || !self.entity.clients.contains_key(&caster) {
            return true;
        }
        let Some(level) = self.entity.mob_ref(target).map(|t| i32::from(t.level)) else {
            return true;
        };
        let immune = self.entity.npcs.get(&target).is_some_and(|n| {
            crate::combat_data::ability(&n.npc_type.special_abilities, PACIFY_IMMUNITY).0 != 0
        });
        let f = &spell.formula;
        let refused = f.effect_id.iter().zip(&f.max_value).any(|(&e, &max)| {
            matches!(e, SE_CHANGE_FRENZY_RAD | SE_HARMONY) && ((max != 0 && level > max) || immune)
        });
        if refused && let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(CHAT_SPELL_FAILURE, SPELL_NO_EFFECT);
        }
        !refused
    }

    /// Mob::PassCharismaCheck for a resisted lull: a second resist check; when that is resisted
    /// too the caster is hated. True when it passed.
    pub(crate) fn lull_charisma_check(
        &mut self,
        target: &Mob,
        caster: &Mob,
        spell: &SpellData,
    ) -> bool {
        if spell.formula.resist_difficulty <= -600 {
            return true;
        }
        let Some(zone) = self.zone.as_mut() else {
            return true;
        };
        let mut rng = FormulaRandom(zone.spawns.random.as_mut());
        let resist = self.rules.f().resist_spell(
            target,
            &self.rules.formula,
            spell.formula.resist_type as u8,
            spell.id,
            &spell.formula,
            Some(caster),
            None,
            ResistOptions {
                charisma_check: true,
                ..Default::default()
            },
            &mut rng,
        );
        resist == 100.0
    }

    /// Mob::Mesmerize: the cast or song under way is lost and the mob stands still. (The state
    /// itself is the buff: `Buffs::mezzed`.)
    pub(crate) fn mesmerize(&mut self, id: u16) {
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.casting.song.is_some())
        {
            self.end_song(id, true);
        }
        self.interrupt_active_spell(id);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
    }

    /// CommonDamage: "fade mez if we are mezzed". Any damage with an attacker wakes the mob.
    pub(crate) fn break_mez(&mut self, id: u16, attacker: u16) {
        if !self.is_mezzed(id) {
            return;
        }
        if let Some(from) = self.combat_body(id)
            && self.entity.mob_ref(attacker).is_some()
        {
            let name = self.clean_name(id);
            let attacker_name = self.clean_name(attacker);
            let range = self.rules.i("Range:SpellMessages") as f32;
            let squared = range * range;
            for c in self.entity.clients.values_mut() {
                // "skip sender": the mob that wakes is not told
                if c.id != id && crate::combat::dist_squared((&*c).into(), from) <= squared {
                    c.message_string_args(
                        CHAT_SPELL_WORN_OFF,
                        HAS_BEEN_AWAKENED,
                        &[&name, &attacker_name],
                    );
                }
            }
        }
        self.fade_buffs_with_effect(id, SE_MEZ);
    }

    /// Mob::BuffFadeByEffect.
    pub(crate) fn fade_buffs_with_effect(&mut self, id: u16, effect: i32) {
        let slots: Vec<usize> = self.entity.mob_ref(id).map_or(vec![], |m| {
            m.buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id)))
                .filter(|&(_, spell)| {
                    self.spells
                        .get(spell)
                        .is_some_and(|s| s.formula.effect_id.contains(&effect))
                })
                .map(|(i, _)| i)
                .collect()
        });
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
    }

    /// The landing of SpellEffect::Fear on an NPC: it runs. A client's fear is capped
    /// (`Character:MaxFearDurationForPlayerCharacter`) but the client is not walked.
    pub(crate) fn fear_effect(&mut self, target: u16, slot: Option<usize>) {
        let cap = self.rules.i("Character:MaxFearDurationForPlayerCharacter");
        if let Some(c) = self.entity.clients.get_mut(&target) {
            if let Some(b) = slot
                .and_then(|s| c.mob.buffs.slots.get_mut(s))
                .and_then(Option::as_mut)
                && b.row.ticsremaining > cap
            {
                b.row.ticsremaining = cap;
            }
            return;
        }
        if !self.rules.b("Combat:EnableFearPathing") {
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            // CalculateNewFearpoint: the movement step owns the pathfinder; a fear point that is
            // reached at once makes it choose a real one on its next pass
            n.ai.currently_fleeing = true;
            n.ai.fear_target = [n.position[0], n.position[1], n.position[2]];
        }
    }

    /// DoBuffTic's SpellEffect::Fear: now and then (`Spells:FearBreakCheckChance`) the frightened
    /// mob resists again. False when the fear is to fade.
    pub(crate) fn fear_holds(
        &mut self,
        target: &Mob,
        caster: Option<&Mob>,
        spell: &SpellData,
    ) -> bool {
        let Some(zone) = self.zone.as_mut() else {
            return true;
        };
        let mut rng = FormulaRandom(zone.spawns.random.as_mut());
        use eq_formulas::rng::EqRandom;
        if !rng.roll(self.rules.i("Spells:FearBreakCheckChance")) {
            return true;
        }
        let resist = self.rules.f().resist_spell(
            target,
            &self.rules.formula,
            spell.formula.resist_type as u8,
            spell.id,
            &spell.formula,
            caster,
            None,
            ResistOptions {
                charisma_check: true,
                ..Default::default()
            },
            &mut rng,
        );
        resist == 100.0
    }

    /// SpellEffect::WipeHateList: with the caster's chance the target forgets whom it hates. The
    /// blur of a mesmerise is tried only on a target that was not mesmerised already.
    pub(crate) fn wipe_hate_effect(
        &mut self,
        caster: &Mob,
        target: u16,
        spell: &SpellData,
        value: i64,
        was_mezzed: bool,
    ) {
        if was_mezzed && is_mez_spell(spell) {
            return;
        }
        if self.rules.b("Spells:EvacClearAggroInSameZone")
            && self.entity.clients.contains_key(&target)
        {
            self.remove_from_hate_lists(target);
        }
        let chance = memory_blur_chance(value, i32::from(caster.level), caster.cha);
        if !self.roll(chance.min(100)) {
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            n.combat.hate.clear();
            n.combat.rampage.clear();
            n.combat.target = None;
        } else if let Some(c) = self.entity.clients.get_mut(&target) {
            c.message(
                RED,
                "Your mind fogs. Who are my friends? Who are my enemies?... it was all so clear a moment ago...",
            );
        }
    }

    /// BuffFadeBySlot for a buff of `spell` that left `id`: a mesmerised mob is unfrozen, a
    /// frightened NPC that nothing frightens any more stops running.
    pub(crate) fn crowd_control_faded(&mut self, id: u16, spell: &SpellData) {
        if is_mez_spell(spell) {
            self.send_appearance(id, APPEARANCE_ANIMATION, ANIMATION_STANDING, true);
        }
        if is_fear_spell(spell)
            && self.rules.b("Combat:EnableFearPathing")
            && let Some(n) = self.entity.npcs.get_mut(&id)
            && !n.buffs.feared
            && !n.ai.flee_mode
            && n.ai.currently_fleeing
        {
            n.ai.currently_fleeing = false;
            crate::movement::stop_navigation(n);
        }
    }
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

    const MEZ: u16 = 310;
    const FEAR: u16 = 311;
    const LULL: u16 = 312;
    const BLUR: u16 = 313;
    const CHARM: u16 = 314;
    /// "%1 tells you, 'I am unable to wake %2, master.'"
    const CANNOT_WAKE: u32 = 555;

    /// A detrimental spell of 20 tics with the `effects` (id, base, max), unresisted.
    fn spell(id: u16, effects: &[(i32, i32, i32)]) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), id);
        spell.formula.effect_id = [254; 12];
        for (i, &(effect, base, max)) in effects.iter().enumerate() {
            spell.formula.effect_id[i] = effect;
            spell.formula.formula[i] = 100;
            spell.formula.base_value[i] = base;
            spell.formula.max_value[i] = max;
        }
        spell.formula.buff_duration_formula = 3;
        spell.formula.buff_duration = 20;
        spell.formula.detrimental = true;
        spell.formula.target_type = 5;
        spell.formula.resist_type = 0;
        spell
    }

    fn mez(max_level: i32) -> SpellData {
        spell(MEZ, &[(SE_MEZ, 1, max_level)])
    }

    fn fear(max_level: i32) -> SpellData {
        spell(FEAR, &[(SE_FEAR, 1, max_level)])
    }

    fn npc_of(s: &mut Server, t: NpcType, at: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(Arc::new(t), 0, at, None))
    }

    fn npc(s: &mut Server, level: u8, special: &str, at: [f32; 4]) -> u16 {
        npc_of(
            s,
            NpcType {
                class_: 1,
                level,
                max_hp: 1000,
                current_hp: 1000,
                aggroradius: 70,
                assistradius: 60,
                special_abilities: special.into(),
                ..Default::default()
            },
            at,
        )
    }

    /// A zone, an enchanter at the origin and a level 10 NPC beside them.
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
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 14;
        c.level = 30;
        c.name = b"Ench".to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.mana = 500;
        let caster = s.entity.add_client(c);
        let target = npc(&mut s, 10, "", [5.0, 5.0, 0.0, 0.0]);
        (s, caster, target)
    }

    async fn cast(s: &mut Server, caster: u16, target: u16, spell: &SpellData) {
        s.spells.insert_for_test(spell.clone());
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

    fn has_buff(s: &Server, id: u16, spell: u16) -> bool {
        s.entity.npcs[&id]
            .buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == spell)
    }

    /// The NPC fights `foe`: whether its next pass swings (the swing timer starts).
    async fn swings(s: &mut Server, id: u16, foe: u16) -> bool {
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.combat.hate.add(foe, 100, 0);
        n.combat.target = Some(foe);
        s.npc_melee_tick(id).await;
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .combat
            .timers
            .primary
            .enabled()
    }

    #[tokio::test]
    async fn a_mesmerised_npc_stands_still_until_the_spell_ends() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &mez(55)).await;
        assert!(s.is_mezzed(target));
        assert!(has_buff(&s, target, MEZ));
        assert!(s.entity.npcs.get_mut(&target).unwrap().held());
        assert!(!swings(&mut s, target, caster).await);
        // 20 tics later it is over
        for tic in 1..=21 {
            crate::timer::set_for_test(tic * 6001);
            s.process_spell_ticks().await;
        }
        assert!(!s.is_mezzed(target));
        assert!(!s.entity.npcs.get_mut(&target).unwrap().held());
        assert!(swings(&mut s, target, caster).await);
    }

    #[tokio::test]
    async fn some_npcs_cannot_be_mesmerised() {
        let (mut s, caster, _) = world();
        let immune = npc(&mut s, 10, "13,1", [1.0; 4]);
        cast(&mut s, caster, immune, &mez(55)).await;
        assert!(!s.is_mezzed(immune));
        assert_eq!(lines(&mut s, caster), vec![CANNOT_MEZ]);
        let high = npc(&mut s, 56, "", [1.0; 4]);
        cast(&mut s, caster, high, &mez(55)).await;
        assert!(!s.is_mezzed(high));
        assert_eq!(lines(&mut s, caster), vec![CANNOT_MEZ_WITH_SPELL]);
        // it is hated for the try all the same
        assert!(s.entity.npcs[&high].combat.hate.contains(caster));
    }

    #[tokio::test]
    async fn damage_wakes_a_mesmerised_npc() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &mez(55)).await;
        lines(&mut s, caster);
        s.apply_spell_damage(caster, target, 5, 0, false).await;
        assert!(!s.is_mezzed(target));
        assert!(!has_buff(&s, target, MEZ));
        assert!(lines(&mut s, caster).contains(&HAS_BEEN_AWAKENED));
        assert!(swings(&mut s, target, caster).await);
    }

    #[test]
    fn the_chance_of_a_memory_blur() {
        // below 17 the level gives all of it
        assert_eq!(memory_blur_chance(0, 10, 100), 110);
        assert_eq!(memory_blur_chance(-200, 10, 100), 0);
        // from 17 to 53 it shrinks by two a level, above that it is 25
        assert_eq!(memory_blur_chance(1, 30, 75), 7 + 72 + 1);
        assert_eq!(memory_blur_chance(40, 60, 255), 15 + 25 + 40);
    }

    #[tokio::test]
    async fn a_memory_blur_empties_the_hate_list() {
        let (mut s, caster, target) = world();
        let other = npc(&mut s, 10, "", [9.0, 9.0, 0.0, 0.0]);
        let blur = spell(BLUR, &[(SE_MEZ, 1, 55), (SE_WIPE_HATE_LIST, 100, 0)]);
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(other, 900, 0);
        cast(&mut s, caster, target, &blur).await;
        assert!(s.is_mezzed(target));
        let n = &s.entity.npcs[&target];
        assert!(n.combat.hate.is_empty() && n.combat.target.is_none());
        // "CanMemoryBlurFromMez": a second mesmerise on top of the first does not blur again
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(other, 900, 0);
        cast(&mut s, caster, target, &blur).await;
        assert!(s.entity.npcs[&target].combat.hate.contains(other));
    }

    #[tokio::test]
    async fn a_lasting_memory_blur_is_tried_every_tic() {
        let (mut s, caster, target) = world();
        let mut blur = spell(BLUR, &[(SE_WIPE_HATE_LIST, 100, 0)]);
        blur.formula.detrimental = false;
        cast(&mut s, caster, target, &blur).await;
        let other = npc(&mut s, 10, "", [9.0, 9.0, 0.0, 0.0]);
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .hate
            .add(other, 900, 0);
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(s.entity.npcs[&target].combat.hate.is_empty());
    }

    #[tokio::test]
    async fn a_frightened_npc_runs_and_does_not_fight() {
        let (mut s, caster, target) = world();
        cast(&mut s, caster, target, &fear(0)).await;
        let n = &s.entity.npcs[&target];
        assert!(n.buffs.feared && n.is_feared());
        assert!(n.ai.currently_fleeing && !n.ai.flee_mode);
        assert!(!swings(&mut s, target, caster).await);
        // the low-health flee check of a tic does not stop it
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(s.entity.npcs[&target].ai.currently_fleeing);
        // rooted, it fights where it stands
        cast(&mut s, caster, target, &spell(320, &[(99, 1, 0)])).await;
        assert!(swings(&mut s, target, caster).await);
        let slot = s.entity.npcs[&target]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 320))
            .unwrap();
        s.fade_spell_buff(target, slot);
        // the fear ends
        s.fade_buffs_with_effect(target, SE_FEAR);
        let n = &s.entity.npcs[&target];
        assert!(!n.buffs.feared && !n.is_feared() && !n.ai.currently_fleeing);
        s.entity
            .npcs
            .get_mut(&target)
            .unwrap()
            .combat
            .timers
            .primary
            .disable();
        assert!(swings(&mut s, target, caster).await);
    }

    #[tokio::test]
    async fn some_npcs_cannot_be_frightened() {
        let (mut s, caster, _) = world();
        let immune = npc(&mut s, 10, "17,1", [1.0; 4]);
        cast(&mut s, caster, immune, &fear(0)).await;
        assert!(!s.entity.npcs[&immune].buffs.feared);
        assert_eq!(lines(&mut s, caster), vec![IMMUNE_FEAR]);
        let high = npc(&mut s, 53, "", [1.0; 4]);
        cast(&mut s, caster, high, &fear(52)).await;
        assert!(!s.entity.npcs[&high].buffs.feared);
        assert_eq!(lines(&mut s, caster), vec![FEAR_TOO_HIGH]);
        // a client does not frighten a client
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.name = b"Other".to_vec();
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        let other = s.entity.add_client(c);
        cast(&mut s, caster, other, &fear(0)).await;
        assert!(!s.entity.clients[&other].buffs.feared);
        assert_eq!(lines(&mut s, caster), vec![IMMUNE_FEAR]);
    }

    /// The break check of a tic: an NPC that resists stops running.
    #[tokio::test]
    async fn a_fear_breaks_when_the_npc_resists_a_tic() {
        let (mut s, caster, _) = world();
        s.rules.set("Spells:FearBreakCheckChance", "100");
        let target = npc_of(
            &mut s,
            NpcType {
                class_: 1,
                level: 60,
                max_hp: 100,
                current_hp: 100,
                combat: crate::combat_data::NpcCombatData {
                    resists: [2000, 0, 0, 0, 0, 0, 0],
                    ..Default::default()
                },
                ..Default::default()
            },
            [5.0, 5.0, 0.0, 0.0],
        );
        let mut magic = fear(0);
        magic.formula.resist_type = 1;
        s.spells.insert_for_test(magic.clone());
        // the first check is given (an override that nothing resists)
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell_with(caster, target, &mob, &magic, Some(-100_000))
            .await;
        assert!(s.entity.npcs[&target].ai.currently_fleeing);
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        let n = &s.entity.npcs[&target];
        assert!(!has_buff(&s, target, FEAR));
        assert!(!n.buffs.feared && !n.ai.currently_fleeing);
    }

    #[tokio::test]
    async fn a_lull_shortens_how_far_an_npc_looks_and_helps() {
        let (mut s, caster, target) = world();
        assert_eq!(s.entity.npcs[&target].aggro_range(), 70.0);
        let lull = spell(
            LULL,
            &[
                (SE_LULL, 0, 0),
                (SE_CHANGE_FRENZY_RAD, 10, 20),
                (SE_HARMONY, 15, 20),
            ],
        );
        cast(&mut s, caster, target, &lull).await;
        let n = &s.entity.npcs[&target];
        assert_eq!(n.aggro_range(), 10.0);
        assert_eq!(n.buffs.assist_range, Some(15.0));
        assert!(n.combat.hate.is_empty(), "a lull that lands is not noticed");
        s.fade_buffs_with_effect(target, SE_HARMONY);
        let n = &s.entity.npcs[&target];
        assert_eq!(n.aggro_range(), 70.0);
        assert_eq!(n.buffs.assist_range, None);
    }

    #[tokio::test]
    async fn a_lull_does_nothing_to_an_npc_over_its_level() {
        let (mut s, caster, _) = world();
        let lull = spell(
            LULL,
            &[(SE_CHANGE_FRENZY_RAD, 10, 20), (SE_HARMONY, 15, 20)],
        );
        let high = npc(&mut s, 21, "", [1.0; 4]);
        cast(&mut s, caster, high, &lull).await;
        assert!(!has_buff(&s, high, LULL));
        assert_eq!(lines(&mut s, caster), vec![SPELL_NO_EFFECT]);
        assert!(s.entity.npcs[&high].combat.hate.is_empty());
        let immune = npc(&mut s, 10, "31,1", [1.0; 4]);
        cast(&mut s, caster, immune, &lull).await;
        assert!(!has_buff(&s, immune, LULL));
        assert_eq!(lines(&mut s, caster), vec![SPELL_NO_EFFECT]);
    }

    /// A resisted lull is noticed only when the second check fails as well.
    #[tokio::test]
    async fn a_resisted_lull_can_make_the_npc_angry() {
        let (mut s, caster, _) = world();
        let target = npc_of(
            &mut s,
            NpcType {
                class_: 1,
                level: 60,
                max_hp: 100,
                current_hp: 100,
                combat: crate::combat_data::NpcCombatData {
                    resists: [2000, 0, 0, 0, 0, 0, 0],
                    ..Default::default()
                },
                ..Default::default()
            },
            [5.0, 5.0, 0.0, 0.0],
        );
        // Lull: the frenzy radius and the reaction radius (which is what earns the hate)
        let mut lull = spell(LULL, &[(SE_CHANGE_FRENZY_RAD, 10, 0), (SE_HARMONY, 10, 0)]);
        lull.formula.resist_type = 1;
        cast(&mut s, caster, target, &lull).await;
        assert!(!has_buff(&s, target, LULL));
        assert!(s.entity.npcs[&target].combat.hate.contains(caster));
        // one that nothing resists the second time is not noticed
        let calm = npc_of(
            &mut s,
            NpcType {
                class_: 1,
                level: 60,
                max_hp: 100,
                current_hp: 100,
                combat: crate::combat_data::NpcCombatData {
                    resists: [2000, 0, 0, 0, 0, 0, 0],
                    ..Default::default()
                },
                ..Default::default()
            },
            [5.0, 5.0, 0.0, 0.0],
        );
        lull.formula.resist_difficulty = -600;
        s.spells.insert_for_test(lull.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell_with(caster, calm, &mob, &lull, Some(100_000))
            .await;
        assert!(!has_buff(&s, calm, LULL));
        assert!(s.entity.npcs[&calm].combat.hate.is_empty());
    }

    #[tokio::test]
    async fn a_pet_does_not_wake_a_mesmerised_npc() {
        let (mut s, caster, target) = world();
        let pet = npc(&mut s, 10, "", [6.0, 6.0, 0.0, 0.0]);
        let mut charm = spell(CHARM, &[(crate::charm::SE_CHARM, 1, 0)]);
        charm.formula.buff_duration = 200;
        cast(&mut s, caster, pet, &charm).await;
        assert_eq!(s.pet_of(caster), Some(pet));
        cast(&mut s, caster, target, &mez(55)).await;
        lines(&mut s, caster);
        // it was fighting the target already
        assert!(!swings(&mut s, pet, target).await);
        let n = &s.entity.npcs[&pet];
        assert!(!n.combat.hate.contains(target) && n.combat.target.is_none());
        assert_eq!(lines(&mut s, caster), vec![CANNOT_WAKE]);
        assert!(s.is_mezzed(target));
        // and it is not sent at it
        let mut order = crate::pets::cmd::ATTACK.to_le_bytes().to_vec();
        order.extend(u32::from(target).to_le_bytes());
        s.handle_pet_commands(caster, &order).await;
        assert_eq!(lines(&mut s, caster), vec![CANNOT_WAKE]);
        assert!(!s.entity.npcs[&pet].combat.hate.contains(target));
    }
}
