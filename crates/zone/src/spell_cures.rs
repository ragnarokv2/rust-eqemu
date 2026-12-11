//! The four counter effects (SE_PoisonCounter 36, SE_DiseaseCounter 35, SE_CurseCounter 116,
//! SE_CorruptionCounter 369): a detrimental spell with positive base values is a buff with `counters` to
//! cure (`CalculateCounters`, set when it lands), a cure spell with negative values pays them off buff by
//! buff in slot order (`Mob::SpellEffect`); SE_CastOnCurer (386) / SE_CastOnCure (387); and the cast-on-fade
//! effects (SE_CastOnFadeEffect 289, SE_CastOnFadeEffectNPC 377, SE_CastOnFadeEffectAlways 373,
//! SE_CastOnRuneFadeEffect 333) of `DoBuffTic` and `Mob::TryFadeEffect`.

use crate::Server;
use crate::spell_data::SpellData;

pub(crate) const DISEASE_COUNTER: i32 = 35;
pub(crate) const POISON_COUNTER: i32 = 36;
pub(crate) const CURSE_COUNTER: i32 = 116;
pub(crate) const CORRUPTION_COUNTER: i32 = 369;
const CAST_ON_CURER: i32 = 386;
const CAST_ON_CURE: i32 = 387;
const CAST_ON_FADE: i32 = 289;
const CAST_ON_FADE_NPC: i32 = 377;
const CAST_ON_FADE_ALWAYS: i32 = 373;
const CAST_ON_RUNE_FADE: i32 = 333;
/// Chat::Spells
const CHAT_SPELLS: u32 = 264;

/// `Calculate<Poison|Disease|Curse|Corruption>Counters`: the positive base values of one counter effect.
pub(crate) fn counters_of(spell: &SpellData, effect: i32) -> i32 {
    let f = &spell.formula;
    (0..f.effect_id.len())
        .filter(|&i| f.effect_id[i] == effect && f.base_value[i] > 0)
        .map(|i| f.base_value[i])
        .sum()
}

/// `CalculateCounters`: the first of poison, disease, curse and corruption that is not zero.
pub(crate) fn calculate_counters(spell: &SpellData) -> u32 {
    [
        POISON_COUNTER,
        DISEASE_COUNTER,
        CURSE_COUNTER,
        CORRUPTION_COUNTER,
    ]
    .into_iter()
    .map(|e| counters_of(spell, e))
    .find(|&c| c != 0)
    .unwrap_or(0) as u32
}

impl Server {
    /// A cure spell's counter effect on `target` (`effect_value` < 0 pays off counters buff by buff).
    pub(crate) async fn cure_counters(
        &mut self,
        caster: u16,
        target: u16,
        effect: i32,
        effect_value: i64,
    ) {
        if effect_value >= 0 {
            return;
        }
        let mut left = -effect_value;
        for slot in 0..self
            .entity
            .mob_ref(target)
            .map_or(0, |m| m.buffs.slots.len())
        {
            let Some((spell_id, counters)) = self
                .entity
                .mob_ref(target)
                .and_then(|m| m.buffs.slots[slot].as_ref())
                .map(|b| (b.row.spell_id, i64::from(b.row.counters)))
            else {
                continue;
            };
            let Some(sp) = self.spells.get(spell_id).cloned() else {
                continue;
            };
            if counters_of(&sp, effect) == 0 {
                continue;
            }
            if left >= counters {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message(
                        CHAT_SPELLS,
                        &format!("You have cured your target of {}!", sp.name),
                    );
                }
                self.cast_on_cure_effects(caster, target, spell_id).await;
                left -= counters;
                if let Some(b) = self.buffs_mut(target).and_then(|b| b.slots[slot].as_mut()) {
                    b.row.counters = 0;
                }
                self.fade_spell_buff(target, slot);
            } else {
                if let Some(b) = self.buffs_mut(target).and_then(|b| b.slots[slot].as_mut()) {
                    b.row.counters -= left as u32;
                }
                break;
            }
        }
    }

    /// (Mob::CastOnCurer and Mob::CastOnCure: both loops are here)
    /// `caster->CastOnCurer(spell); CastOnCure(spell)`: the cured buff's SE_CastOnCurer spell goes on the
    /// curer, its SE_CastOnCure spell on the cured.
    async fn cast_on_cure_effects(&mut self, caster: u16, target: u16, cured: u16) {
        let Some(sp) = self.spells.get(cured).cloned() else {
            return;
        };
        for (who, effect) in [(caster, CAST_ON_CURER), (target, CAST_ON_CURE)] {
            for i in 0..sp.formula.effect_id.len() {
                if sp.formula.effect_id[i] == effect
                    && self.valid_spell(sp.formula.base_value[i])
                    && self.entity.mob_ref(who).is_some()
                    && let Some(e) = self.spells.get(sp.formula.base_value[i] as u16).cloned()
                {
                    Box::pin(self.spell_finished(who, who, &e)).await;
                }
            }
        }
    }

    /// `DoBuffTic`'s SE_CastOnFadeEffect / NPC / Always: on the last tic (`ticsremaining` 0) the spell of
    /// base value is cast on the buffed mob.
    pub(crate) async fn cast_on_fade_effects(&mut self, target: u16, spell: &SpellData) {
        for i in 0..spell.formula.effect_id.len() {
            if matches!(
                spell.formula.effect_id[i],
                CAST_ON_FADE | CAST_ON_FADE_NPC | CAST_ON_FADE_ALWAYS
            ) && self.valid_spell(spell.formula.base_value[i])
                && let Some(e) = self.spells.get(spell.formula.base_value[i] as u16).cloned()
            {
                Box::pin(self.spell_finished(target, target, &e)).await;
            }
        }
    }

    /// `Mob::TryFadeEffect` for a buff that a rune or hit count used up: SE_CastOnFadeEffectAlways and
    /// SE_CastOnRuneFadeEffect fade the buff and cast their spell. True when it did (the caller then does
    /// not fade the buff again). The cast waits for the next spell pass (`flush_fade_casts`).
    pub(crate) fn try_fade_effect(&mut self, id: u16, slot: usize) -> bool {
        let Some(spell_id) = self
            .entity
            .mob_ref(id)
            .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
            .map(|b| b.row.spell_id)
        else {
            return false;
        };
        let Some(sp) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        for i in 0..sp.formula.effect_id.len() {
            if !matches!(
                sp.formula.effect_id[i],
                CAST_ON_FADE_ALWAYS | CAST_ON_RUNE_FADE
            ) {
                continue;
            }
            let cast = sp.formula.base_value[i];
            self.fade_spell_buff(id, slot);
            if cast != 0 {
                if !self.valid_spell(cast) {
                    return false;
                }
                self.fade_casts.push((id, cast as u16));
                return true;
            }
        }
        false
    }

    /// The casts `try_fade_effect` queued.
    pub(crate) async fn flush_fade_casts(&mut self) {
        for (id, spell) in std::mem::take(&mut self.fade_casts) {
            if let Some(e) = self.spells.get(spell).cloned()
                && self.entity.mob_ref(id).is_some()
            {
                Box::pin(self.spell_finished(id, id, &e)).await;
            }
        }
    }
}
