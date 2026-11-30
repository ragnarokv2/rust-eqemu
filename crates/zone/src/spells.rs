//! Client spell gems, cast timers, channeling and ordinary spell target selection.

use std::collections::HashMap;
use std::sync::Arc;

use eq_formulas::{Formulas, Mob, Vanilla, rng::EqRandom};
use eq_rof2::{
    ops::*,
    pod,
    structs::emu::{BeginCast_Struct, CastSpell_Struct},
};

use crate::Server;
use crate::combat::{Body, FormulaRandom};
use crate::inventory_profile::{INV_WHERE_CURSOR, INV_WHERE_PERSONAL, INV_WHERE_WORN};
use crate::spell_data::SpellData;
use crate::timer::Timer;

const INTERRUPTED: u32 = 439;
const FIZZLE: u32 = 173;
const WHERE: u8 = INV_WHERE_WORN | INV_WHERE_PERSONAL | INV_WHERE_CURSOR;

#[derive(Default)]
pub struct CastingState {
    active: Option<Cast>,
    recovery: Option<Timer>,
    recast: HashMap<u16, Timer>,
}

struct Cast {
    spell: Arc<SpellData>,
    target: Option<u16>,
    slot: u32,
    origin: [f32; 4],
    attacks: u8,
    mana: u32,
    timer: Timer,
}

impl CastingState {
    pub fn is_casting(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn hit(&mut self) {
        if let Some(cast) = &mut self.active {
            cast.attacks = cast.attacks.saturating_add(1).min(15);
        }
    }

    pub(crate) fn detach_target(&mut self, id: u16) {
        if let Some(cast) = &mut self.active
            && cast.target == Some(id)
        {
            cast.target = None;
        }
    }
}

fn distance(a: Body, b: Body) -> f32 {
    (a.pos[0] - b.pos[0]).powi(2) + (a.pos[1] - b.pos[1]).powi(2) + (a.pos[2] - b.pos[2]).powi(2)
}

fn passes_fizzle(
    mob: &Mob,
    entry: &SpellData,
    rules: &crate::rules::Rules,
    rng: &mut impl EqRandom,
) -> bool {
    if mob.gm != 0 {
        return true;
    }
    let spell = &entry.formula;
    let level = i32::from(spell.classes[usize::from(mob.class - 1)]);
    let skill = usize::try_from(spell.skill)
        .ok()
        .and_then(|i| mob.skill.get(i))
        .copied()
        .unwrap_or(0);
    let spec = f32::from(Vanilla.specialize_skill_value(mob, spell));
    let int = Vanilla.is_intelligence_caster_class(mob, &rules.formula);
    let wis = Vanilla.is_wisdom_caster_class(mob, &rules.formula);
    let chance = if rules.b("Spells:UseLegacyFizzleCode") {
        let difficulty =
            (i32::from(spell.classes.iter().copied().min().unwrap_or(255)) * 5).min(255);
        let stat = if mob.class == 8 {
            mob.cha + mob.dex - 150
        } else if int {
            mob.int - 75
        } else if wis {
            mob.wis - 75
        } else {
            0
        };
        let adjustment = (entry.difficulty as f32 - (spec - 50.0).max(0.0) / 10.0).max(0.0);
        (difficulty as f32 + adjustment - f32::from(skill.min(255)) - stat as f32 / 10.0)
            .clamp(2.0, 95.0)
    } else {
        let spec = if spec > 0.0 && f64::from(spec / 6.0 + 15.0) < rng.real(0.0, 100.0) {
            spec * (11.0 / 200.0)
        } else {
            0.0
        };
        let stat = if mob.class == 8 {
            mob.cha - 110
        } else if int {
            mob.int - 125
        } else if wis {
            mob.wis - 125
        } else {
            0
        };
        let diff = (level * 5 - 10).min(235) + level + entry.difficulty
            - i32::from(skill)
            - i32::from(mob.level);
        (10.0 - spec + (diff as f32 - stat as f32 / 20.0) / 5.0).clamp(1.0, 95.0)
    };
    rng.real(0.0, 100.0) > f64::from(chance)
}

fn interrupt_chance(from: [f32; 4], to: [f32; 4], skill: u32, attacks: u8) -> Option<f32> {
    let mut chance = 30.0 + skill as f32 / 400.0 * 100.0 - f32::from(attacks) * 2.0;
    if from[..2] != to[..2] {
        // Preserve CastedSpellFinished's difference-of-absolute-coordinates calculation.
        let dx = (to[0].abs() - from[0].abs()).abs();
        let dy = (to[1].abs() - from[1].abs()).abs();
        if dx >= 5.0 || dy >= 5.0 {
            return Some(0.0);
        }
        chance -= (dx * dx + dy * dy) * 25.0;
    } else if attacks == 0 {
        return None;
    }
    Some(chance)
}

impl Server {
    pub(crate) fn spell_mob(&self, id: u16) -> Option<Mob> {
        if let Some(c) = self.entity.clients.get(&id).filter(|c| !c.combat.dead) {
            return Some(crate::combat::client_mob(c, &self.combat_data, &self.rules));
        }
        self.entity
            .npcs
            .get(&id)
            .filter(|n| !n.p_depop && n.current_hp > 0)
            .map(|n| crate::combat::npc_mob(n, &self.combat_data, &self.rules))
    }

    pub(crate) async fn handle_cast_spell(&mut self, id: u16, packet: &[u8]) {
        let Ok(request) = pod::read::<CastSpell_Struct>(packet) else {
            return;
        };
        if packet.len() != size_of::<CastSpell_Struct>() {
            return;
        }
        let Ok(spell_id) = u16::try_from(request.spell_id) else {
            return;
        };
        let Some(entry) = self.spells.get(spell_id).cloned() else {
            return;
        };
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let gems = c.pp.mem_spells;
        let slot = request.slot;
        c.casting.recast.retain(|_, timer| !timer.check());
        let recovering = c
            .casting
            .recovery
            .as_mut()
            .is_some_and(|timer| !timer.check());
        if !c.in_zone()
            || c.zoning
            || c.combat_hp() < 0
            || c.casting.is_casting()
            || recovering
            || c.combat.stun.active()
            || c.casting.recast.contains_key(&spell_id)
        {
            return;
        }
        let level = mob
            .class
            .checked_sub(1)
            .and_then(|i| entry.formula.classes.get(usize::from(i)))
            .copied();
        let f = &entry.formula;
        if gems.get(slot as usize) != Some(&u32::from(spell_id))
            || (slot >= 8 && self.rules.b("Spells:RequireMnemonicRetention"))
            || level.is_none_or(|level| level == 255 || mob.level < level)
            || f.endurance_cost != 0
            || Vanilla.is_bard_instrument_skill(f.skill)
            || (f.detrimental && !self.zone.as_ref().is_some_and(|z| z.can_combat))
        {
            self.send_cast_interrupt(id, spell_id, slot, INTERRUPTED);
            return;
        }
        let requested = u16::try_from(request.target_id).ok().unwrap_or(0);
        let Some(target) = self.cast_center(id, requested, &entry, &mob) else {
            self.send_cast_interrupt(id, spell_id, slot, INTERRUPTED);
            return;
        };
        let mana = f.mana.max(0) as u32;
        let c = &self.entity.clients[&id];
        if i64::from(mana) > c.vitals.mana {
            self.send_cast_interrupt(id, spell_id, slot, INTERRUPTED);
            return;
        }
        let origin = c.position;
        let Some(zone) = self.zone.as_mut() else {
            return;
        };
        let mut rng = FormulaRandom(zone.spawns.random.as_mut());
        if !passes_fizzle(&mob, &entry, &self.rules, &mut rng) {
            let c = self.entity.clients.get_mut(&id).unwrap();
            c.vitals.mana = (c.vitals.mana - i64::from(f.mana.max(0) / 4)).max(0);
            self.send_cast_interrupt(id, spell_id, slot, FIZZLE);
            return;
        }
        let duration = Vanilla
            .act_spell_casttime(&mob, &self.rules.formula, f, f.cast_time as i32)
            .max(0) as u32;
        let begin = BeginCast_Struct {
            caster_id: id,
            spell_id,
            cast_time: f.cast_time,
        };
        self.entity.queue_close_clients(
            id,
            false,
            self.rules.i("Range:BeginCast") as f32,
            OP_BeginCast,
            pod::bytes(&begin),
        );
        let cast = Cast {
            spell: entry,
            target: Some(target),
            slot,
            origin,
            attacks: 0,
            mana,
            timer: Timer::new(duration),
        };
        if duration == 0 {
            self.finish_client_spell(id, cast).await;
        } else {
            self.entity.clients.get_mut(&id).unwrap().casting.active = Some(cast);
        }
    }

    fn cast_center(
        &self,
        caster: u16,
        requested: u16,
        spell: &SpellData,
        mob: &Mob,
    ) -> Option<u16> {
        match spell.formula.target_type {
            4 | 6 => Some(caster),
            5 | 8 => {
                let target = if requested == 0 && !spell.formula.detrimental {
                    caster
                } else {
                    requested
                };
                let (a, b) = self.combat_body(caster).zip(self.combat_body(target))?;
                let range = Vanilla.act_spell_range(mob, spell.range);
                (distance(a, b) <= range * range
                    && (target == caster || !spell.formula.detrimental || self.melee_los(a, b)))
                .then_some(target)
            }
            _ => None,
        }
    }

    pub(crate) async fn process_client_spells(&mut self) {
        let ids: Vec<_> = self.entity.clients.keys().copied().collect();
        for id in ids {
            let c = self.entity.clients.get_mut(&id).unwrap();
            if c.casting
                .active
                .as_mut()
                .is_some_and(|cast| cast.timer.check())
            {
                let cast = c.casting.active.take().unwrap();
                self.finish_client_spell(id, cast).await;
            }
        }
    }

    async fn finish_client_spell(&mut self, id: u16, cast: Cast) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let entry = &cast.spell;
        if c.combat.dead || !c.in_zone() || c.zoning {
            return;
        }
        let interrupted = c.combat.stun.active()
            || c.vitals.mana < i64::from(cast.mana)
            || (!entry.uninterruptible
                && interrupt_chance(cast.origin, c.position, c.pp.skills[18], cast.attacks)
                    .is_some_and(|chance| {
                        self.zone.as_mut().unwrap().spawns.random.real(0.0, 100.0)
                            > f64::from(chance)
                    }));
        if interrupted {
            self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
            return;
        }
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let Some(center) = cast
            .target
            .and_then(|target| self.cast_center(id, target, entry, &mob))
        else {
            self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
            return;
        };
        let mut targets = vec![center];
        let ae = matches!(entry.formula.target_type, 4 | 8);
        if ae {
            let Some(pos) = self.combat_body(center) else {
                return;
            };
            let range = Vanilla.act_spell_range(&mob, entry.aoe_range);
            targets = self
                .entity
                .clients
                .keys()
                .chain(self.entity.npcs.keys())
                .copied()
                .filter(|&target| {
                    self.combat_body(target).is_some_and(|b| {
                        distance(pos, b) <= range * range
                            && (target == center || self.melee_los(pos, b))
                    })
                })
                .collect();
        }
        targets.retain(|&target| {
            self.spell_mob(target).is_some_and(|d| {
                if entry.formula.detrimental {
                    d.is_npc || (target == id && !ae)
                } else {
                    d.is_client
                }
            })
        });
        if targets.is_empty() && !ae {
            self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
            return;
        }
        let c = &self.entity.clients[&id];
        let mut reagents = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for ((item, count), no_expend) in entry
            .components
            .into_iter()
            .zip(entry.component_counts)
            .zip(entry.no_expend)
        {
            if item <= 0 || count <= 0 {
                continue;
            }
            let slot = c
                .items
                .inv
                .has_item(item as u32, count.min(255) as u8, WHERE);
            // The simple reagent path consumes one inventory stack per component.
            if !seen.insert(item)
                || slot < 0
                || count > i32::from(i16::MAX)
                || c.items
                    .inv
                    .get(slot)
                    .is_none_or(|i| count > i32::from(i.charges.max(1)))
            {
                self.send_cast_interrupt(id, entry.id, cast.slot, INTERRUPTED);
                return;
            }
            if no_expend != item {
                reagents.push((slot, count as i16));
            }
        }
        for (slot, count) in reagents {
            self.delete_item_in_inventory(id, slot, count, true, true)
                .await;
        }
        let c = self.entity.clients.get_mut(&id).unwrap();
        let cost = Vanilla
            .act_spell_cost(
                &mob,
                entry.id,
                &entry.formula,
                cast.mana as i32,
                false,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            )
            .max(0) as u32;
        c.vitals.mana = (c.vitals.mana - i64::from(cost)).max(0);
        if entry.formula.recovery_time != 0 {
            c.casting.recovery = Some(Timer::new(entry.formula.recovery_time));
        }
        if entry.formula.recast_time != 0 {
            c.casting
                .recast
                .insert(entry.id, Timer::new(entry.formula.recast_time));
        }
        for target in targets {
            self.land_spell(id, target, &mob, entry).await;
        }
        self.send_spell_mana(id, entry.id, cast.slot as i32, false);
    }

    fn send_cast_interrupt(&mut self, id: u16, spell_id: u16, slot: u32, message: u32) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut packet = u32::from(id).to_le_bytes().to_vec();
        packet.extend(message.to_le_bytes());
        c.queue(OP_InterruptCast, packet.clone());
        packet.truncate(4);
        let other: u32 = if message == FIZZLE { 1218 } else { 12478 };
        packet.extend(other.to_le_bytes());
        packet.extend_from_slice(&c.name);
        packet.push(0);
        self.entity.queue_close_clients(
            id,
            true,
            self.rules.i("Range:SongMessages") as f32,
            OP_InterruptCast,
            &packet,
        );
        self.send_spell_mana(id, spell_id, slot as i32, false);
    }

    pub(crate) fn interrupt_active_spell(&mut self, id: u16) {
        if let Some(cast) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.casting.active.take())
        {
            self.send_cast_interrupt(id, cast.spell.id, cast.slot, INTERRUPTED);
        }
    }

    pub(crate) fn send_spell_mana(&mut self, id: u16, spell: u16, slot: i32, keep_casting: bool) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut packet = (c.vitals.mana as u32).to_le_bytes().to_vec();
        packet.extend((c.vitals.endurance as u32).to_le_bytes());
        packet.extend(u32::from(spell).to_le_bytes());
        packet.extend([u8::from(keep_casting), 0, 0, 0]);
        packet.extend(slot.to_le_bytes());
        c.queue(OP_ManaChange, packet);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_and_taking_hits_reduce_concentration() {
        assert_eq!(interrupt_chance([0.0; 4], [0.0; 4], 200, 0), None);
        assert_eq!(
            interrupt_chance([0.0; 4], [1.0, 0.0, 0.0, 0.0], 200, 2),
            Some(51.0)
        );
        assert_eq!(
            interrupt_chance([0.0; 4], [5.0, 0.0, 0.0, 0.0], 200, 0),
            Some(0.0)
        );
        assert_eq!(
            interrupt_chance([-2.0, 0.0, 0.0, 0.0], [2.0, 0.0, 0.0, 0.0], 200, 0),
            Some(80.0)
        );
    }
}
