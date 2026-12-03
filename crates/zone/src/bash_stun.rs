//! The bash and kick stun of `Mob::CommonDamage` (attack.cpp): a bashed (or, for a warrior, kicked) mob
//! that takes damage may be stunned, unless it resists (SPA 293 FrontalStunResist, SPA 195 StunResist),
//! is immune to frontal stuns or to stuns; a failed stun may interrupt its spell.

use crate::Server;
use crate::item_data::{player_class_bit, player_race_bit};
use crate::npc::is_player_race;

const CHAT_STUN: u32 = 340;
const AVOID_STUNNING_BLOW: u32 = 5753;
const SHAKE_OFF_STUN: u32 = 9077;
const SKILL_BASH: usize = 10;
const SKILL_KICK: usize = 30;
const CLASS_WARRIOR: u8 = 1;
const RACE_OGGOK: u16 = 489;
/// `Range:StunMessages`
const STUN_MESSAGE_RANGE: f32 = 200.0;

impl Server {
    /// The `can_stun` / `stunbash_chance` part: `Some(bonus)` when the skill can stun the defender.
    fn bash_can_stun(&mut self, source: u16, target: u16, skill: usize) -> Option<i32> {
        let (a, d) = (self.fighter(source)?, self.fighter(target)?);
        let mut bonus = 0;
        let mut can_stun = false;
        if skill == SKILL_BASH {
            can_stun = true;
            if a.is_of_client_bot_merc() {
                bonus = i32::from(a.spellbonuses.more.stun_bash_chance)
                    + i32::from(a.itembonuses.more.stun_bash_chance)
                    + i32::from(a.aabonuses.more.stun_bash_chance);
            }
        } else if skill == SKILL_KICK && a.class == CLASS_WARRIOR {
            let rule = if a.is_client {
                "Combat:PCKickStunLevel"
            } else {
                "Combat:NPCKickStunLevel"
            };
            can_stun = i32::from(a.level) >= self.rules.i(rule);
        }
        // a class or race the frontal stun does not work on, hit from the front
        let race = self.entity.mob_ref(target).map_or(0, |m| m.race);
        let class_bit = || {
            is_player_class(d.class)
                && self.rules.i("Combat:FrontalStunImmunityClasses")
                    & i32::from(player_class_bit(u16::from(d.class)))
                    != 0
        };
        let race_bit = || {
            (is_player_race(race)
                && self.rules.i("Combat:FrontalStunImmunityRaces")
                    & i32::from(player_race_bit(race))
                    != 0)
                || race == RACE_OGGOK
        };
        let immune = if d.is_of_client_bot_merc() {
            class_bit() || race_bit()
        } else if d.is_npc {
            (self.rules.b("Combat:NPCsUseFrontalStunImmunityClasses") && class_bit())
                || (self.rules.b("Combat:NPCsUseFrontalStunImmunityRaces") && race_bit())
        } else {
            false
        };
        if immune
            && let (Some(from), Some(to)) = (self.combat_body(source), self.combat_body(target))
            && !crate::combat::behind(from, to)
        {
            can_stun = false;
        }
        if d.special_ability(15) != 0 {
            can_stun = false;
        }
        can_stun.then_some(bonus)
    }

    /// The bash/kick stun of `CommonDamage` for a melee hit of `skill` that did damage.
    #[inline(never)]
    pub(crate) fn common_damage_bash_stun(&mut self, source: u16, target: u16, skill: usize) {
        if source == 0 || source == target {
            return;
        }
        let Some(bonus) = self.bash_can_stun(source, target, skill) else {
            return;
        };
        let Some(d) = self.fighter(target) else {
            return;
        };
        let roll = self.roll_int(0, 100);
        if roll > 98 || roll > 55 - bonus {
            let frontal = i32::from(d.spellbonuses.more.frontal_stun_resist)
                + i32::from(d.itembonuses.more.frontal_stun_resist)
                + i32::from(d.aabonuses.more.frontal_stun_resist);
            if self.roll_int(1, 100) > frontal {
                let resist = d.spellbonuses.more.stun_resist
                    + d.itembonuses.more.stun_resist
                    + d.aabonuses.more.stun_resist;
                if self.roll_int(0, 100) >= resist {
                    self.stun_mob(target, self.rules.i("Combat:StunDuration"));
                    if self.rules.b("Combat:ClientStunMessage")
                        && self.entity.clients.contains_key(&source)
                        && let Some(body) = self.combat_body(target)
                    {
                        let (t, s) = (self.clean_name(target), self.clean_name(source));
                        let text = format!(
                            "{} is stunned after being bashed by {}.",
                            String::from_utf8_lossy(&t),
                            String::from_utf8_lossy(&s)
                        );
                        for c in self.entity.clients.values_mut() {
                            if c.id != target
                                && crate::combat::dist_squared((&*c).into(), body)
                                    <= STUN_MESSAGE_RANGE * STUN_MESSAGE_RANGE
                            {
                                c.message(CHAT_STUN, &text);
                            }
                        }
                    }
                } else if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message_string(CHAT_STUN, SHAKE_OFF_STUN);
                }
            } else if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_STUN, AVOID_STUNNING_BLOW);
            }
        } else {
            // the main stun failed: an extra roll to interrupt the cast (the spells 859..=1023 are excluded)
            let casting = self.entity.mob_ref(target).and_then(|_| {
                self.entity.clients.get(&target).map_or_else(
                    || {
                        self.entity
                            .npcs
                            .get(&target)
                            .and_then(|n| n.mob.casting.casting_spell_id())
                    },
                    |c| c.casting.casting_spell_id(),
                )
            });
            if let Some(spell) = casting
                && !(859..=1023).contains(&spell)
                && self.roll_int(0, 9) > 1
            {
                self.interrupt_active_spell(target);
            }
        }
    }

    /// The stun of `Mob::DoAttack` for an NPC hit on a moving client from behind (`Combat:StunChance`): the
    /// frontal stun resist and the stun resist (SPA 293, 195) save the client with a message, else 3 seconds.
    pub(crate) fn npc_behind_stun(&mut self, target: u16, d: &eq_formulas::mob::Mob) {
        if !self.roll(self.rules.i("Combat:StunChance")) {
            return;
        }
        let frontal = i32::from(d.spellbonuses.more.frontal_stun_resist)
            + i32::from(d.itembonuses.more.frontal_stun_resist)
            + i32::from(d.aabonuses.more.frontal_stun_resist);
        let resist = d.spellbonuses.more.stun_resist
            + d.itembonuses.more.stun_resist
            + d.aabonuses.more.stun_resist;
        if self.roll(frontal) {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_STUN, AVOID_STUNNING_BLOW);
            }
        } else if self.roll(resist) {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_STUN, SHAKE_OFF_STUN);
            }
        } else {
            self.stun_mob(target, 3000);
        }
    }

    /// `Mob::Stun(duration)`: a shorter stun does not replace a longer one.
    pub(crate) fn stun_mob(&mut self, id: u16, duration: i32) {
        let longer = self
            .mob_ref(id)
            .is_some_and(|m| m.combat.stun.remaining() > duration as u32);
        if !longer {
            self.spell_stun(id, i64::from(duration), i32::MAX, false);
        }
    }
}

fn is_player_class(c: u8) -> bool {
    (1..=16).contains(&c)
}

#[cfg(test)]
mod tests {
    use crate::spell_effects::tests::zone_fixture;

    #[tokio::test]
    async fn an_npc_hit_from_behind_stuns_a_client_unless_it_resists() {
        let (mut s, c, _) = zone_fixture();
        s.rules.set("Combat:StunChance", "100");
        let mut d = s.spell_mob(c).unwrap();
        s.npc_behind_stun(c, &d);
        assert!(
            s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .stun
                .is_active()
        );
        // the frontal stun resist saves the client (and says so)
        s.entity.clients.get_mut(&c).unwrap().combat.stun = Default::default();
        d.aabonuses.more.frontal_stun_resist = 100;
        s.npc_behind_stun(c, &d);
        assert!(
            !s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .stun
                .is_active()
        );
        // the plain stun resist as well
        d.aabonuses.more.frontal_stun_resist = 0;
        d.aabonuses.more.stun_resist = 100;
        s.npc_behind_stun(c, &d);
        assert!(
            !s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .stun
                .is_active()
        );
        // a 0 percent StunChance never stuns
        d.aabonuses.more.stun_resist = 0;
        s.rules.set("Combat:StunChance", "0");
        s.npc_behind_stun(c, &d);
        assert!(
            !s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .stun
                .is_active()
        );
    }
}
