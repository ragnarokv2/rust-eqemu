//! SE_Fear (23) and SE_Blind (20) of `Mob::SpellEffect`, and their fade (`BuffFadeBySlot`). An NPC runs from
//! fear point to fear point under `ai::engaged_step` while `currently_fleeing` (`Combat:EnableFearPathing`).
//! Not ported: the blind of bots. A client's server-driven fear run (`Client::AI_Start`) is client_fear.rs.

use crate::Server;
use crate::spell_data::SpellData;

const SE_BLIND: i32 = 20;

impl Server {
    /// The NPC starts running: the first fear point is found by the AI pass, which sees the target reached.
    fn start_spell_fleeing(&mut self, id: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.ai.currently_fleeing = true;
            n.ai.fear_target = [n.position[0], n.position[1], n.position[2]];
        }
    }

    pub(crate) fn fear_effect(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        effect: i32,
        buff_slot: i32,
    ) {
        if effect == SE_BLIND {
            // 'cure blind': a beneficial instant spell takes a blind buff off with a dispel roll
            if spell.is_beneficial() && spell.formula.buff_duration == 0 {
                let level = self.entity.mob_ref(caster).map(|m| m.level);
                let slots = self
                    .entity
                    .mob_ref(target)
                    .map_or(0, |m| m.buffs.slots.len());
                for slot in 0..slots {
                    let blind = self
                        .entity
                        .mob_ref(target)
                        .and_then(|m| m.buffs.slots[slot].as_ref())
                        .filter(|b| {
                            self.spells
                                .get(b.row.spell_id)
                                .is_some_and(|s| s.formula.effect_id.contains(&SE_BLIND))
                        })
                        .map(|b| b.row.caster_level);
                    if let Some(buff_level) = blind
                        && let Some(level) = level
                        && self.try_dispel(level, buff_level, 1)
                    {
                        self.fade_spell_buff(target, slot);
                        break;
                    }
                }
            } else if self.entity.npcs.contains_key(&target) {
                self.start_spell_fleeing(target);
            }
            return;
        }
        // SE_Fear: a player's fear is cut short
        if let Ok(slot) = usize::try_from(buff_slot)
            && self.entity.clients.contains_key(&target)
        {
            let cap = self
                .rules
                .i("Character:MaxFearDurationForPlayerCharacter")
                .max(0);
            if let Some(b) = self
                .buffs_mut(target)
                .and_then(|b| b.slots.get_mut(slot))
                .and_then(Option::as_mut)
                && b.row.ticsremaining > cap
            {
                b.row.ticsremaining = cap;
            }
        }
        if self.rules.b("Combat:EnableFearPathing") {
            if self.entity.clients.contains_key(&target) {
                // Client::AI_Start: the zone runs the client
                self.client_ai_start(target);
            }
            self.start_spell_fleeing(target);
        } else if let Ok(slot) = usize::try_from(buff_slot)
            && let Some(tics) = self
                .entity
                .mob_ref(target)
                .and_then(|m| m.buffs.slots.get(slot)?.as_ref())
                .map(|b| b.row.ticsremaining)
        {
            // the C++ stuns for the buff's duration instead of running
            let ms = tics.max(0).saturating_mul(6000);
            if let Some(n) = self.entity.npcs.get_mut(&target) {
                n.combat.stun.start(ms);
            } else if let Some(c) = self.entity.clients.get_mut(&target) {
                c.combat.stun.start(ms);
            }
        }
    }

    /// `BuffFadeBySlot`: no fear or blind buff left means the NPC stops fleeing.
    pub(crate) fn fear_faded(&mut self, id: u16) {
        let (feared, blind) = self
            .entity
            .mob_ref(id)
            .map_or((false, false), |m| (m.buffs.feared, m.buffs.blind));
        if !feared && !blind && self.client_ai_controlled(id) {
            self.client_ai_stop(id);
        }
        if !feared
            && !blind
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.ai.currently_fleeing = false;
        }
    }
}
