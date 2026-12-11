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
    /// hate of the attempt are done).
    ///
    /// `Bot::IsImmuneToSpell` (bot.cpp:6018) for a bot target: no caster means none; a sacrifice spell, the
    /// Plane of Knowledge and a bot casting on itself are never immune (`Mob::IsImmuneToSpell` is not asked);
    /// otherwise it adds, for a bot caster, the body type of an undead / summoned target-type spell.
    pub(crate) fn is_immune_to_spell(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> bool {
        const POKNOWLEDGE: u32 = 202;
        let is_bot = |s: &Self, id: u16| s.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        if !is_bot(self, target) {
            return self.mob_is_immune_to_spell(caster, target, spell);
        }
        if caster == 0 || self.entity.mob_ref(caster).is_none() {
            return false;
        }
        let zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
        if spell.formula.effect_id.contains(&SE_SACRIFICE)
            || zone == POKNOWLEDGE
            || target == caster
        {
            return false;
        }
        if self.mob_is_immune_to_spell(caster, target, spell) {
            return true;
        }
        if is_bot(self, caster) {
            let body = self.entity.mob_ref(target).map_or(0, |m| m.bodytype);
            // SummonedUndead 8, Undead 3, Vampire 12; Summoned 24, 27, 28
            let tt = spell.formula.target_type;
            if tt == crate::spell_targets::st::UNDEAD && !matches!(body, 3 | 8 | 12) {
                return true;
            }
            if tt == crate::spell_targets::st::SUMMONED && !matches!(body, 8 | 24 | 27 | 28) {
                return true;
            }
        }
        false
    }

    /// `Mob::IsImmuneToSpell`
    fn mob_is_immune_to_spell(&mut self, caster: u16, target: u16, spell: &SpellData) -> bool {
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

#[cfg(test)]
mod tests {
    use crate::bot::spawn::bot_from_data;
    use crate::spell_effects::tests::spell;
    use eq_db_repos::tables::bot_data::BotData;

    /// bot.cpp:6018 `Bot::IsImmuneToSpell`: a bot caster's undead / summoned target-type spell is refused by a
    /// bot of another body type; a sacrifice spell, a self-cast and a missing caster never are.
    #[tokio::test]
    async fn a_bot_is_immune_to_the_wrong_body_type_of_a_bot_spell() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        let row = |bot_id: u32| BotData {
            bot_id,
            owner_id: 42,
            name: format!("Bot{bot_id}"),
            race: 1,
            class_: 2,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let a = s.add_bot(bot_from_data(&row(1), None));
        let b = s.add_bot(bot_from_data(&row(2), None));
        let mut undead = spell(500, 0, 10, 0, false);
        undead.formula.target_type = crate::spell_targets::st::UNDEAD;
        let mut summoned = undead.clone();
        summoned.formula.target_type = crate::spell_targets::st::SUMMONED;
        assert!(
            s.is_immune_to_spell(a, b, &undead),
            "a humanoid is no undead"
        );
        assert!(s.is_immune_to_spell(a, b, &summoned));
        s.mob_mut(b).unwrap().bodytype = 3;
        assert!(!s.is_immune_to_spell(a, b, &undead));
        assert!(s.is_immune_to_spell(a, b, &summoned));
        s.mob_mut(b).unwrap().bodytype = 24;
        assert!(!s.is_immune_to_spell(a, b, &summoned));
        // self, no caster, a sacrifice
        s.mob_mut(b).unwrap().bodytype = 1;
        assert!(!s.is_immune_to_spell(b, b, &undead));
        assert!(!s.is_immune_to_spell(0, b, &undead));
        let mut sac = undead.clone();
        sac.formula.effect_id[0] = 95;
        assert!(!s.is_immune_to_spell(a, b, &sac));
    }
}
