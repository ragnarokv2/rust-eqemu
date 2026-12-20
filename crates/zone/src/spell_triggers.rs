//! Spells that cast another spell when they land: SE_ApplyEffect (374), SE_SpellTrigger (340),
//! SE_Chance_Best_in_Spell_Grp (469) and SE_Trigger_Best_in_Spell_Grp (470) of `Mob::SpellEffect`, with
//! `Mob::TrySpellTrigger` (mob.cpp) and `Client::GetHighestScribedSpellinSpellGroup`.

use crate::Server;
use crate::spell_data::SpellData;

pub(crate) const SE_APPLY_EFFECT: i32 = 374;
pub(crate) const SE_SPELL_TRIGGER: i32 = 340;
pub(crate) const SE_CHANCE_BEST_IN_SPELL_GRP: i32 = 469;
pub(crate) const SE_TRIGGER_BEST_IN_SPELL_GRP: i32 = 470;
pub(crate) const SE_TRIGGER_MELEE_THRESHOLD: i32 = 453;
pub(crate) const SE_TRIGGER_SPELL_THRESHOLD: i32 = 454;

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

    /// `Mob::TryTriggerThreshHold`: a buff of SE_TriggerMeleeThreshold 453 / SE_TriggerSpellThreshold 454 (base: the
    /// spell to cast, limit: the damage that must be beaten) fades when a single hit beats the limit and casts the
    /// spell: a beneficial one on the mob itself, another one at the attacker.
    pub(crate) async fn try_trigger_threshold(
        &mut self,
        target: u16,
        damage: i64,
        effect: i32,
        attacker: u16,
    ) {
        if damage <= 0 {
            return;
        }
        let Some(m) = self.entity.mob_ref(target) else {
            return;
        };
        let slots: Vec<(usize, u16)> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id)))
            .collect();
        for (slot, sid) in slots {
            let Some(sp) = self.spells.get(sid).cloned() else {
                continue;
            };
            for i in 0..sp.formula.effect_id.len() {
                if sp.formula.effect_id[i] != effect || damage <= i64::from(sp.limit_value[i]) {
                    continue;
                }
                let trigger = sp.formula.base_value[i];
                self.fade_spell_buff(target, slot);
                if !self.valid_spell(trigger) {
                    continue;
                }
                let Some(trig) = self.spells.get(trigger as u16).cloned() else {
                    continue;
                };
                if trig.is_beneficial() {
                    self.cast_trigger(target, target, trig.id).await;
                } else if attacker != 0 && self.attackable_target(attacker) {
                    self.cast_trigger(target, attacker, trig.id).await;
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffs::Buff;
    use crate::spell_effects::tests::{spell, zone_fixture};
    use eq_db_repos::tables::character_buffs::CharacterBuffs;

    /// A threshold buff (SE 453 melee, 454 spell) fades when one hit beats its limit and not before; the
    /// beneficial spell it names is cast on its owner.
    #[tokio::test]
    async fn a_threshold_buff_fades_on_a_big_enough_hit() {
        let (mut s, client, npc) = zone_fixture();
        for (effect, id) in [
            (SE_TRIGGER_MELEE_THRESHOLD, 940),
            (SE_TRIGGER_SPELL_THRESHOLD, 941),
        ] {
            let mut b = spell(id, effect, 950, 50, false);
            b.limit_value[0] = 100;
            s.spells.insert_for_test(b);
            let heal = spell(950, 0, 10, 0, false);
            s.spells.insert_for_test(heal);
            let buffs = s.buffs_mut(client).unwrap();
            if buffs.slots.is_empty() {
                buffs.slots.push(None);
            }
            buffs.slots[0] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: id,
                    caster_level: 10,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
            // the wrong kind and a small hit leave it
            let other = if effect == SE_TRIGGER_MELEE_THRESHOLD {
                SE_TRIGGER_SPELL_THRESHOLD
            } else {
                SE_TRIGGER_MELEE_THRESHOLD
            };
            s.try_trigger_threshold(client, 500, other, npc).await;
            s.try_trigger_threshold(client, 100, effect, npc).await;
            assert!(s.buffs_mut(client).unwrap().slots[0].is_some());
            s.try_trigger_threshold(client, 101, effect, npc).await;
            assert!(s.buffs_mut(client).unwrap().slots[0].is_none());
        }
    }
}
