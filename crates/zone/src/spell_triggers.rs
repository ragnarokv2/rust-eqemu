//! Spells that cast another spell when they land: SE_ApplyEffect (374), SE_SpellTrigger (340),
//! SE_Chance_Best_in_Spell_Grp (469) and SE_Trigger_Best_in_Spell_Grp (470) of `Mob::SpellEffect`, with
//! `Mob::TrySpellTrigger` (mob.cpp) and `Client::GetHighestScribedSpellinSpellGroup`.

use crate::Server;
use crate::spell_data::SpellData;

pub(crate) const SE_APPLY_EFFECT: i32 = 374;
pub(crate) const SE_SPELL_TRIGGER: i32 = 340;
pub(crate) const SE_CHANCE_BEST_IN_SPELL_GRP: i32 = 469;
pub(crate) const SE_TRIGGER_BEST_IN_SPELL_GRP: i32 = 470;

impl Server {
    /// `Client::GetHighestScribedSpellinSpellGroup`: the highest ranked scribed spell of the group.
    pub(crate) fn highest_scribed_in_group(&self, client: u16, group: u32) -> Option<u16> {
        let book = self.entity.clients.get(&client)?.pp.spell_book;
        let mut best: Option<(i32, u16)> = None;
        for id in book.into_iter().filter_map(|s| u16::try_from(s).ok()) {
            let Some(sp) = self.spells.get(id) else {
                continue;
            };
            if sp.spell_group as u32 == group
                && best.is_none_or(|(rank, _)| rank < sp.rank)
                && sp.rank > 0
            {
                best = Some((sp.rank, id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// `caster->SpellFinished(spell_id, target, CastingSlot::Item, 0, -1, resist_difficulty)`
    async fn cast_trigger(&mut self, caster: u16, target: u16, spell: u16) {
        if let Some(entry) = self.spells.get(spell).cloned() {
            Box::pin(self.spell_finished(caster, target, &entry)).await;
        }
    }

    /// `Mob::TrySpellTrigger`: the triggers of one spell share a single roll when their chances add up to 100;
    /// otherwise each rolls its own chance. True when a spell was cast (or a group was tried).
    pub(crate) async fn try_spell_trigger(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        effect: usize,
    ) -> bool {
        let f = &spell.formula;
        let is_trigger = |e: i32| e == SE_SPELL_TRIGGER || e == SE_CHANCE_BEST_IN_SPELL_GRP;
        let total: i32 = (0..f.effect_id.len())
            .filter(|&i| is_trigger(f.effect_id[i]))
            .map(|i| f.base_value[i])
            .sum();
        let mut slot = effect;
        let mut cast = false;
        if total == 100 {
            let mut cumulative = 0;
            let mut chance = [0i32; 12];
            for i in 0..f.effect_id.len() {
                if is_trigger(f.effect_id[i]) {
                    cumulative += f.base_value[i];
                    chance[i] = cumulative;
                }
            }
            let roll = self
                .zone
                .as_mut()
                .map_or(0, |z| z.spawns.random.int(1, 100));
            if let Some(i) = (0..chance.len()).find(|&i| chance[i] != 0 && roll <= chance[i]) {
                slot = i;
                cast = true;
            }
        } else if self.roll_percent(i64::from(f.base_value[effect])) {
            cast = true;
        }
        if !cast {
            return false;
        }
        let limit = spell.limit_value[slot];
        if f.effect_id[slot] == SE_SPELL_TRIGGER && self.valid_spell(limit) {
            self.cast_trigger(caster, target, limit as u16).await;
            return true;
        }
        if self.entity.clients.contains_key(&caster)
            && f.effect_id[slot] == SE_CHANCE_BEST_IN_SPELL_GRP
        {
            // nothing happens when no spell of the group is scribed
            if let Some(best) = self.highest_scribed_in_group(caster, limit as u32) {
                self.cast_trigger(caster, target, best).await;
            }
            return true;
        }
        false
    }

    pub(crate) fn valid_spell(&self, id: i32) -> bool {
        u16::try_from(id).is_ok_and(|id| id != 0 && self.spells.get(id).is_some())
    }

    /// The trigger effects of `Mob::SpellEffect`; `done` is `spell_trigger_cast_complete`.
    pub(crate) async fn spell_trigger_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        i: usize,
        done: &mut bool,
    ) {
        if self.entity.mob_ref(caster).is_none() {
            return;
        }
        let f = &spell.formula;
        let limit = spell.limit_value[i];
        match f.effect_id[i] {
            SE_APPLY_EFFECT => {
                if self.valid_spell(limit) && self.roll_percent(i64::from(f.base_value[i])) {
                    self.cast_trigger(caster, target, limit as u16).await;
                }
            }
            SE_SPELL_TRIGGER | SE_CHANCE_BEST_IN_SPELL_GRP => {
                if !*done && self.try_spell_trigger(caster, target, spell, i).await {
                    *done = true;
                }
            }
            SE_TRIGGER_BEST_IN_SPELL_GRP => {
                if self.entity.clients.contains_key(&caster)
                    && self.roll_percent(i64::from(f.base_value[i]))
                    && let Some(best) = self.highest_scribed_in_group(caster, limit as u32)
                {
                    self.cast_trigger(caster, target, best).await;
                }
            }
            _ => {}
        }
    }
}
