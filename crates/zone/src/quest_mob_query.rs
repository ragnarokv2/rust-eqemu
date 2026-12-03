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
