//! `Mob::IsImmuneToSpell` (spells.cpp) for mesmerize, slow, fear, snare, lifetap and sacrifice. Charm is
//! checked by `charm_allowed` (pet_kinds.rs). Not ported: the Lua `IsImmuneToSpell` hook.

use crate::Server;
use crate::combat_data::ability;
use crate::spell_data::SpellData;

/// `SpecialAbility::` ids
const SLOW_IMMUNITY: usize = 12;
const MESMERIZE_IMMUNITY: usize = 13;
const SNARE_IMMUNITY: usize = 16;
const FEAR_IMMUNITY: usize = 17;
const SE_ATTACK_SPEED: i32 = 11;
const SE_FEAR: i32 = 23;
const SE_MEZ: i32 = 31;
const SE_ROOT: i32 = 99;
const SE_MOVEMENT_SPEED: i32 = 3;
const SE_SACRIFICE: i32 = 95;
const SPELL_ANCIENT_LIFEBANE: u16 = 2115;
/// Chat::SpellFailure, Chat::Red, Chat::Shout
const SPELL_FAILURE: u32 = 289;
const RED: u32 = 13;
const SHOUT: u32 = 262;
const CANNOT_SAC_SELF: u32 = 205;
const CANT_DRAIN_SELF: u32 = 224;
const CANNOT_MEZ: u32 = 239;
const CANNOT_MEZ_WITH_SPELL: u32 = 240;
const IMMUNE_ATKSPEED: u32 = 242;
const IMMUNE_FEAR: u32 = 243;
const IMMUNE_MOVEMENT: u32 = 244;
const FEAR_TOO_HIGH: u32 = 9035;

impl Server {
    pub(crate) fn has_ability(&self, id: u16, ability_id: usize) -> bool {
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| ability(&n.npc_type.special_abilities, ability_id).0 != 0)
    }

    /// The caster's message and the hate an immune NPC gives for the attempt (`CheckAggroAmount`, or 1).
    fn immune_attempt(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        msg: (u32, u32),
        by_effects: bool,
    ) {
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(msg.0, msg.1);
        }
        if self.entity.npcs.contains_key(&target) {
            let aggro = if by_effects {
                self.check_aggro_amount(caster, spell, target, false)
            } else {
                1
            };
            self.spell_hate(caster, target, aggro.max(1), 0);
        }
    }

    /// `target->IsImmuneToSpell(spell, caster)`: true when the spell must not land (the messages and the
    /// hate of the attempt are done). A bot target is `Bot::IsImmuneToSpell` (bot.cpp:6018): nothing is checked for a
    /// sacrifice spell, in the Plane of Knowledge or when the bot casts on itself; else the mob's checks, then a
    /// bot caster's undead and summoned target types must find that body type.
    pub(crate) fn is_immune_to_spell(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> bool {
        let bot_target = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.bot.is_some());
        if !bot_target {
            return self.mob_immune_to_spell(caster, target, spell);
        }
        const POKNOWLEDGE: u32 = 202;
        const SE_SACRIFICE: i32 = 95;
        if caster == 0
            || spell.formula.effect_id.contains(&SE_SACRIFICE)
            || self.zone.as_ref().is_some_and(|z| z.zone_id == POKNOWLEDGE)
            || caster == target
        {
            return false;
        }
        if self.mob_immune_to_spell(caster, target, spell) {
            return true;
        }
        if self
            .entity
            .npcs
            .get(&caster)
            .is_some_and(|n| n.bot.is_some())
        {
            let body = self.entity.mob_ref(target).map_or(0, |m| m.bodytype);
            // BodyType::Undead, SummonedUndead, Vampire; Summoned, Summoned2, Summoned3
            match spell.formula.target_type {
                10 if !matches!(body, 3 | 8 | 12) => return true,
                11 if !matches!(body, 8 | 24 | 27 | 28) => return true,
                _ => {}
            }
        }
        false
    }

    fn mob_immune_to_spell(&mut self, caster: u16, target: u16, spell: &SpellData) -> bool {
        // LuaMod::IsImmuneToSpell: a Lua mod may answer (ignore_default) with its return_value
        if let Some(o) = self.mod_hook("IsImmuneToSpell", &[target, caster], |s| {
            vec![
                ("self", s.mod_mob(target)),
                ("caster", s.mod_mob(caster)),
                ("spell_id", eq_quest_lua::ModVal::Num(f64::from(spell.id))),
            ]
        }) && o.ignore_default
        {
            return o.flag().unwrap_or(false);
        }
        let f = &spell.formula;
        // a beneficial spell of an NPC never counts, so NPCs do not aggro each other with buffs
        if spell.is_beneficial() && self.entity.npcs.contains_key(&caster) {
            return false;
        }
        let has = |e: i32| f.effect_id.contains(&e);
        let level = self
            .entity
            .mob_ref(target)
            .map_or(0, |m| i32::from(m.level));
        let index = |e: i32| f.effect_id.iter().position(|&x| x == e);
        if has(SE_MEZ) {
            if self.has_ability(target, MESMERIZE_IMMUNITY) {
                self.immune_attempt(caster, target, spell, (SPELL_FAILURE, CANNOT_MEZ), true);
                return true;
            }
            let i = index(SE_MEZ).unwrap_or(0);
            // NPCs get to ignore the max level
            let npc_caster = self.entity.npcs.contains_key(&caster);
            if level > f.max_value[i]
                && (!npc_caster || !self.rules.b("Spells:NPCIgnoreBaseImmunity"))
            {
                self.immune_attempt(
                    caster,
                    target,
                    spell,
                    (SPELL_FAILURE, CANNOT_MEZ_WITH_SPELL),
                    false,
                );
                return true;
            }
        }
        if self.has_ability(target, SLOW_IMMUNITY) && has(SE_ATTACK_SPEED) {
            self.immune_attempt(caster, target, spell, (RED, IMMUNE_ATKSPEED), true);
            return true;
        }
        if has(SE_FEAR) {
            let i = index(SE_FEAR).unwrap_or(0);
            if self.has_ability(target, FEAR_IMMUNITY) {
                self.immune_attempt(caster, target, spell, (RED, IMMUNE_FEAR), true);
                return true;
            }
            let gm = self.entity.clients.get(&caster).is_some_and(|c| c.get_gm());
            if self.entity.clients.contains_key(&target)
                && self.entity.clients.contains_key(&caster)
                && !gm
            {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string(RED, IMMUNE_FEAR);
                }
                return true;
            }
            if f.max_value[i] != 0 && level > f.max_value[i] {
                self.immune_attempt(caster, target, spell, (SHOUT, FEAR_TOO_HIGH), true);
                return true;
            }
            // the Warcry timer (SE_GroupFearImmunity)
            if let Some(c) = self.entity.clients.get_mut(&target)
                && c.combat.warcry.active()
            {
                c.message(RED, "Your are immune to fear.");
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string(RED, IMMUNE_FEAR);
                }
                return true;
            }
        }
        if (has(SE_ROOT) || has(SE_MOVEMENT_SPEED)) && self.has_ability(target, SNARE_IMMUNITY) {
            self.immune_attempt(caster, target, spell, (RED, IMMUNE_MOVEMENT), true);
            return true;
        }
        let lifetap = matches!(f.target_type, 13 | 20) || spell.id == SPELL_ANCIENT_LIFEBANE;
        if lifetap && caster == target {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(SPELL_FAILURE, CANT_DRAIN_SELF);
            }
            return true;
        }
        if has(SE_SACRIFICE) && caster == target {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(SPELL_FAILURE, CANNOT_SAC_SELF);
            }
            return true;
        }
        false
    }
}
