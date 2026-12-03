//! `MobQuery` (the script calls that read the live zone for one mob): `Mob:CombatRange`, `FindType`,
//! `GetHateDamageTop`.

use eq_quest_lua::MobQuery;

use crate::Server;
use crate::combat::Body;

/// The formulas draw no random number for the buff values `FindType` compares.
struct NoRandom;
impl eq_formulas::EqRandom for NoRandom {
    fn int_range(&mut self, low: i32, _high: i32) -> i32 {
        low
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

impl Server {
    fn body_of(&self, id: u16) -> Option<Body> {
        if let Some(c) = self.entity.clients.get(&id) {
            Some(c.into())
        } else {
            self.entity.npcs.get(&id).map(Into::into)
        }
    }

    pub(crate) fn quest_mob_query(&self, id: u16, q: MobQuery) -> i64 {
        match q {
            MobQuery::CombatRange(other) => {
                // shortcut: the plain reach test of `CombatRange`; the NPCChaseDistance branch and a fleeing
                // target's wider box are not part of it
                let (Some(a), Some(b)) = (
                    self.body_of(id),
                    u16::try_from(other).ok().and_then(|o| self.body_of(o)),
                ) else {
                    return 0;
                };
                i64::from(crate::combat::in_range(
                    a,
                    b,
                    self.rules.r("Combat:HitBoxMod"),
                    true,
                ))
            }
            MobQuery::FindType {
                kind,
                offensive,
                threshold,
            } => {
                let Some(m) = self.spell_mob(id) else {
                    return 0;
                };
                let Some(buffs) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
                    return 0;
                };
                let f = self.rules.f();
                let found = buffs.slots.iter().flatten().any(|b| {
                    let Some(entry) = self.spells.get(b.row.spell_id) else {
                        return false;
                    };
                    (0..entry.formula.effect_id.len())
                        .filter(|&j| entry.formula.effect_id[j] == i32::from(kind))
                        .any(|j| {
                            !offensive
                                || crate::buffs::value(f, &m, &entry.formula, j, b, &mut NoRandom)
                                    < i64::from(threshold)
                        })
                });
                i64::from(found)
            }
            MobQuery::HateDamageTop => self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.combat.hate.damage_top())
                .map_or(0, i64::from),
        }
    }
}

/// `EQ::skills::SkillEagleStrike`: the skill of `EntityList::DamageArea`
const SKILL_EAGLE_STRIKE: i32 = 23;

impl Server {
    /// `Mob::Damage(from, damage, spell_id, skill)` of a script (`SPELL_UNKNOWN` 0xFFFF and 0 are no spell).
    pub(crate) async fn quest_damage(
        &mut self,
        from: u16,
        to: u16,
        damage: i64,
        spell_id: i32,
        skill: i32,
    ) {
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: damage,
            skill: usize::try_from(skill).unwrap_or(0),
            ..Default::default()
        };
        let spell = u16::try_from(spell_id)
            .ok()
            .filter(|&s| s != 0 && s != 0xFFFF)
            .map(|s| (s, false));
        Box::pin(self.apply_damage(from, to, &hit, spell, false)).await;
    }

    /// `EntityList::DamageArea`: every client / NPC other than the sender, within `distance` (0 = all of the zone;
    /// no height test), takes the damage (a percent of its own maximum for `percent`).
    pub(crate) async fn quest_damage_area(
        &mut self,
        sender: u16,
        damage: i64,
        distance: u32,
        filter: u8,
        percent: bool,
    ) {
        if damage <= 0 {
            return;
        }
        let Some(me) = self.entity.mob_ref(sender).map(|m| m.position) else {
            return;
        };
        let near = |p: [f32; 4]| {
            let d = f64::from(distance);
            distance == 0 || f64::from((p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2)) <= d * d
        };
        let mut targets: Vec<u16> = Vec::new();
        if filter != 2 {
            targets.extend(
                self.entity
                    .clients
                    .iter()
                    .filter(|(i, c)| **i != sender && near(c.position))
                    .map(|(&i, _)| i),
            );
        }
        if filter != 1 {
            targets.extend(
                self.entity
                    .npcs
                    .iter()
                    .filter(|(i, n)| **i != sender && near(n.position))
                    .map(|(&i, _)| i),
            );
        }
        for t in targets {
            let amount = if percent {
                // (max / 100) * clamp(damage, 1, 100)
                self.mob_hp(t)
                    .map_or(0, |(_, max)| (max / 100) * damage.clamp(1, 100))
            } else {
                damage
            };
            Box::pin(self.quest_damage(sender, t, amount, 0xFFFF, SKILL_EAGLE_STRIKE)).await;
        }
    }

    /// `OP_AddNimbusEffect` / `OP_RemoveNimbusEffect` to every client in range (the sender too).
    pub(crate) fn send_nimbus(&mut self, id: u16, effect: u32, add: bool) {
        let mut b = u32::from(id).to_le_bytes().to_vec();
        b.extend_from_slice(&effect.to_le_bytes());
        let op = if add {
            eq_rof2::ops::OP_AddNimbusEffect
        } else {
            eq_rof2::ops::OP_RemoveNimbusEffect
        };
        self.entity.queue_clients(Some(id), false, op, &b);
    }
}
