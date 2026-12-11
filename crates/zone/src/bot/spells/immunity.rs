//! `Bot::IsImmuneToBotSpell` (bot.cpp:13349) and `Bot::IsValidSpellRange` (botspellsai.cpp:2747): the quiet versions
//! of the immunity and range checks (no messages, no hate), for the bot spell AI.

use crate::Server;
use crate::quest_spell_preds::Ctx;

const CHARM_IMMUNITY: usize = 14;
const SLOW_IMMUNITY: usize = 12;
const MESMERIZE_IMMUNITY: usize = 13;
const SNARE_IMMUNITY: usize = 16;
const FEAR_IMMUNITY: usize = 17;
const DISPEL_IMMUNITY: usize = 18;
const PACIFY_IMMUNITY: usize = 31;
const SE_MOVEMENT_SPEED: i32 = 3;
const SE_ATTACK_SPEED: i32 = 11;
const SE_CHARM: i32 = 22;
const SE_FEAR: i32 = 23;
const SE_MEZ: i32 = 31;
const SE_SACRIFICE: i32 = 95;
const SE_ROOT: i32 = 99;
const SPELL_ANCIENT_LIFEBANE: u16 = 2115;
const ST_AE_TARGET_HATE_LIST: i32 = 0x20;
const SE_ILLUSION: i32 = 58;

impl Server {
    /// Runs `f` with the predicate context of spdat.cpp (the spells, the zone type, the rules).
    pub(crate) fn with_spell_ctx<R>(&self, f: impl FnOnce(&Ctx) -> R) -> R {
        let get = |i: u16| self.spells.get(i).cloned();
        let ctx = Ctx {
            get: &get,
            zone_type: self.zone.as_ref().map_or(0, |z| i32::from(z.zone_type)),
            resurrection_ids: [
                self.rules.i("Character:ResurrectionSicknessSpellID"),
                self.rules.i("Character:OldResurrectionSicknessSpellID"),
            ],
            max_level: self.rules.i("Character:MaxLevel"),
        };
        f(&ctx)
    }

    /// `Bot::IsImmuneToBotSpell(spell_id, caster)` on `tar`. (`tar->CastToBot()` is what upstream calls for any
    /// target: a client or NPC has no special abilities of a bot's kind, so it is read the same way.)
    pub fn bot_is_immune_to_bot_spell(&self, tar: u16, spell_id: u16, caster: u16) -> bool {
        let Some(spell) = self.spells.get(spell_id) else {
            return true;
        };
        let f = &spell.formula;
        let has = |e: i32| f.effect_id.contains(&e);
        let index = |e: i32| f.effect_id.iter().position(|&x| x == e);
        let level = self.entity.mob_ref(tar).map_or(0, |m| i32::from(m.level));
        let ability = |a| self.has_ability(tar, a);
        let dispel = has(27) || has(209);
        if ability(DISPEL_IMMUNITY) && dispel {
            return true;
        }
        if ability(PACIFY_IMMUNITY) && crate::spell_hate::is_harmony_spell(spell) {
            return true;
        }
        let caster_npc = self
            .entity
            .npcs
            .get(&caster)
            .is_some_and(|n| n.bot.is_none());
        if !ability(MESMERIZE_IMMUNITY)
            && let Some(i) = index(SE_MEZ)
            && level > f.max_value[i]
            && (!caster_npc || !self.rules.b("Spells:NPCIgnoreBaseImmunity"))
        {
            return true;
        }
        if ability(SLOW_IMMUNITY) && has(SE_ATTACK_SPEED) {
            return true;
        }
        if !ability(FEAR_IMMUNITY)
            && let Some(i) = index(SE_FEAR)
        {
            let gm = self.entity.clients.get(&caster).is_some_and(|c| c.get_gm());
            if self.entity.clients.contains_key(&tar)
                && self.entity.clients.contains_key(&caster)
                && !gm
            {
                return true;
            }
            if level > f.max_value[i] && f.max_value[i] != 0 {
                return true;
            }
            if self
                .entity
                .clients
                .get(&tar)
                .is_some_and(|c| c.combat.warcry.remaining() > 0)
            {
                return true;
            }
        }
        if !ability(CHARM_IMMUNITY)
            && let Some(i) = index(SE_CHARM)
        {
            if tar == caster {
                return true;
            }
            if !caster_npc
                && !self
                    .entity
                    .npcs
                    .get(&caster)
                    .is_some_and(|n| n.bot.is_none())
                && level > f.max_value[i]
                && f.max_value[i] != 0
            {
                return true;
            }
        }
        if ability(SNARE_IMMUNITY) && (has(SE_ROOT) || has(SE_MOVEMENT_SPEED)) {
            return true;
        }
        let lifetap = matches!(f.target_type, 13 | 20) || spell.id == SPELL_ANCIENT_LIFEBANE;
        (lifetap || has(SE_SACRIFICE)) && tar == caster
    }

    /// `Bot::IsValidSpellRange` (botspellsai.cpp:2747): the target is within the spell's range band.
    pub fn bot_is_valid_spell_range(&mut self, bot: u16, spell_id: u16, tar: u16) -> bool {
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let Some((a, b)) = self.combat_body(bot).zip(self.combat_body_or_corpse(tar)) else {
            return false;
        };
        let f = &spell.formula;
        let (any_ae, targetable) = self.with_spell_ctx(|c| {
            (
                crate::bot::spells::spdat::is_any_ae(&spell, c),
                crate::quest_spell_preds::spell_pred(&spell, c, "is_targetable_ae_spell", 0)
                    .is_some_and(|v| matches!(v, eq_quest_lua::ItemVal::Bool(true))),
            )
        });
        let mut range = spell.range + crate::special_attacks::range_size_mod(a.size, b.size);
        if f.target_type != ST_AE_TARGET_HATE_LIST && !targetable && any_ae {
            range = self.caster_aoe_range(bot, &spell);
        }
        if self.rules.b("Bots:EnableBotTGB")
            && Self::tgb_compatible(&spell)
            && crate::quest_spell_preds::is_group(&spell)
        {
            range = spell.aoe_range;
        }
        let Some(mob) = self.spell_mob_for(bot, &spell) else {
            return false;
        };
        range = self.rules.f().act_spell_range(&mob, range);
        // HasProjectIllusion (only a client's SE_ProjectIllusion is kept by the port)
        if self
            .entity
            .clients
            .get(&bot)
            .is_some_and(|c| c.combat.project_illusion)
            && f.effect_id.contains(&SE_ILLUSION)
        {
            range = 100.0;
        }
        let d = crate::spells::distance(a, b);
        d <= range * range && d >= spell.min_range * spell.min_range
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spells::casting::tests::world;
    use crate::spell_effects::tests::spell;

    /// bot.cpp:13349-13445: a spell that is not valid is an immunity; a charm or a lifetap on oneself is; mez over the
    /// target's level is; an ordinary nuke is not.
    #[tokio::test]
    async fn immunity_and_range() {
        let (mut s, bot, npc, _) = world().await;
        let mut charm = spell(920, 0, -20, 0, true);
        charm.formula.effect_id[0] = 22;
        charm.formula.max_value[0] = 5;
        s.spells.insert_for_test(charm);
        let mut mez = spell(921, 0, -20, 0, true);
        mez.formula.effect_id[0] = 31;
        mez.formula.max_value[0] = 5;
        s.spells.insert_for_test(mez);
        s.spells.insert_for_test(spell(922, 0, -20, 0, true));
        assert!(s.bot_is_immune_to_bot_spell(npc, 0, bot));
        assert!(s.bot_is_immune_to_bot_spell(bot, 920, bot));
        // a charm over the target's level 10 (max level 5) from a bot, which is not an NPC
        assert!(s.bot_is_immune_to_bot_spell(npc, 920, bot));
        // the NPC is level 10, over the mez's max level 5
        assert!(s.bot_is_immune_to_bot_spell(npc, 921, bot));
        assert!(!s.bot_is_immune_to_bot_spell(npc, 922, bot));
        // the range band: in range at the bot's own spot, too close under the minimum range
        let mut near = spell(923, 0, -20, 0, true);
        near.range = 100.0;
        s.spells.insert_for_test(near.clone());
        assert!(s.bot_is_valid_spell_range(bot, 923, bot));
        near.id = 924;
        near.min_range = 10.0;
        s.spells.insert_for_test(near);
        assert!(!s.bot_is_valid_spell_range(bot, 924, bot));
    }

    /// bot.cpp:6018: a bot is never "immune" to its own spell or a sacrifice, and an NPC's mez over its max level still
    /// counts.
    #[tokio::test]
    async fn a_bot_is_immune_to_what_a_mob_would_be() {
        let (mut s, bot, npc, owner) = world().await;
        let mut mez = spell(930, 0, -20, 0, true);
        mez.formula.effect_id[0] = 31;
        mez.formula.max_value[0] = 5;
        let mez = std::sync::Arc::new(mez);
        // cast on itself: Bot::IsImmuneToSpell checks nothing
        assert!(!s.is_immune_to_spell(bot, bot, &mez));
        s.entity.npcs.get_mut(&bot).unwrap().level = 10;
        // a client's mez over the bot's level (10 > 5) lands the generic check (an NPC caster ignores the max level)
        assert!(s.is_immune_to_spell(owner, bot, &mez));
        let mut sac = spell(931, 0, -20, 0, true);
        sac.formula.effect_id[0] = 95;
        assert!(!s.is_immune_to_spell(npc, bot, &sac));
    }
}
