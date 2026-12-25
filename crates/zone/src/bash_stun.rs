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
        let race = self.base_race_of(target); // GetBaseRace(): an illusion gives no immunity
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
                    {
                        let (t, s) = (self.clean_name(target), self.clean_name(source));
                        let text = format!(
                            "{} is stunned after being bashed by {}.",
                            String::from_utf8_lossy(&t),
                            String::from_utf8_lossy(&s)
                        );
                        let range = self.rules.i("Range:StunMessages") as f32;
                        self.filtered_message_close(
                            target,
                            true,
                            range,
                            CHAT_STUN,
                            crate::filtered_msgs::F_STUNS,
                            &text,
                        );
                    }
                } else {
                    self.stun_filtered(target, SHAKE_OFF_STUN);
                }
            } else {
                self.stun_filtered(target, AVOID_STUNNING_BLOW);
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
            self.stun_filtered(target, AVOID_STUNNING_BLOW);
        } else if self.roll(resist) {
            self.stun_filtered(target, SHAKE_OFF_STUN);
        } else {
            self.stun_mob(target, 3000);
        }
    }

    /// `FilteredMessageString(this, Chat::Stun, FilterStuns, id)` for a client
    fn stun_filtered(&mut self, target: u16, string_id: u32) {
        self.filtered_message_string(
            target,
            Some(target),
            CHAT_STUN,
            crate::filtered_msgs::F_STUNS,
            string_id,
            &[],
        );
    }

    /// `Mob::Stun` sends PlayerState::Stunned to every client when a stun starts (spells.cpp:5788) and `Mob::UnStun` removes it
    /// when it runs out (:5796). Here the stun is a timer, so each pass of a mob compares it with the state it announced.
    pub(crate) fn sync_stun_state(&mut self, id: u16) {
        let (active, state) = if let Some(c) = self.entity.clients.get_mut(&id) {
            (c.mob.combat.stun.is_active(), &mut c.player_state)
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            (n.mob.combat.stun.is_active(), &mut n.player_state)
        } else {
            return;
        };
        if active == (*state & STUNNED != 0) {
            return;
        }
        let op = if active {
            *state |= STUNNED;
            eq_rof2::ops::OP_PlayerStateAdd
        } else {
            *state &= !STUNNED;
            eq_rof2::ops::OP_PlayerStateRemove
        };
        let mut b = u32::from(id).to_le_bytes().to_vec();
        b.extend(STUNNED.to_le_bytes());
        self.entity.queue_clients(None, false, op, &b);
    }

    /// `Stun(duration)` of a skill or a script: no immunity to check
    pub(crate) fn stun_mob(&mut self, id: u16, duration: i32) {
        self.spell_stun(id, i64::from(duration), i32::MAX, false);
    }
}

/// PlayerState::Stunned (zone/common.h)
pub(crate) const STUNNED: u32 = 32;

fn is_player_class(c: u8) -> bool {
    (1..=16).contains(&c)
}

#[cfg(test)]
mod tests {
    use crate::spell_effects::tests::zone_fixture;

    /// attack.cpp:4325-4380: who a warrior's kick can stun, and the races and classes a bash from the
    /// front cannot stun, by the Combat: rules.
    #[tokio::test]
    async fn kick_and_bash_stuns_follow_their_rules() {
        const BASH: usize = 10;
        const KICK: usize = 30;
        const OGRE: u16 = 10;
        let cases: [(bool, usize, &str, &str, bool); 9] = [
            // the client is a level 50 warrior
            (true, KICK, "Combat:PCKickStunLevel", "56", false),
            (true, KICK, "Combat:PCKickStunLevel", "50", true),
            // the NPC is a level 10 warrior
            (false, KICK, "Combat:NPCKickStunLevel", "1", true),
            (false, KICK, "Combat:NPCKickStunLevel", "20", false),
            // the NPC is an ogre, bashed from the front
            (
                true,
                BASH,
                "Combat:NPCsUseFrontalStunImmunityRaces",
                "true",
                false,
            ),
            (
                true,
                BASH,
                "Combat:NPCsUseFrontalStunImmunityRaces",
                "false",
                true,
            ),
            (true, BASH, "Combat:FrontalStunImmunityRaces", "0", true),
            // an ogre illusion on a human: the base race counts
            (true, BASH, "illusion", "", true),
            (
                true,
                BASH,
                "Combat:NPCsUseFrontalStunImmunityClasses",
                "true",
                false,
            ),
        ];
        for (by_client, skill, rule, value, stuns) in cases {
            let (mut s, c, npc) = zone_fixture();
            s.rules.set(rule, value);
            // every class is immune, when NPCs use the class rule
            if rule == "Combat:NPCsUseFrontalStunImmunityClasses" {
                s.rules.set("Combat:FrontalStunImmunityClasses", "65535");
                s.rules
                    .set("Combat:NPCsUseFrontalStunImmunityRaces", "false");
            }
            let client = s.entity.clients.get_mut(&c).unwrap();
            (client.level, client.class_) = (50, 1);
            (client.position, client.mob.moving) = ([0.0, 10.0, 0.0, 256.0], false);
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            (n.level, n.class_) = (10, 1);
            n.position = [0.0; 4];
            if skill == BASH {
                n.race = OGRE;
                let mut t = (*n.npc_type).clone();
                t.race = if rule == "illusion" { 1 } else { OGRE };
                n.npc_type = std::sync::Arc::new(t);
            }
            let (from, to) = if by_client { (c, npc) } else { (npc, c) };
            let got = s.bash_can_stun(from, to, skill).is_some();
            assert_eq!(got, stuns, "{rule}={value}");
        }
    }

    /// A stun announces PlayerState::Stunned to the clients and its end takes it back (`Mob::Stun`, `Mob::UnStun`); found by the
    /// `spfx` scenario (Color Shift, Whirl till you hurl stunning the Dummy).
    #[tokio::test]
    async fn a_stun_is_announced_as_a_player_state_and_so_is_its_end() {
        let (mut s, c, npc) = zone_fixture();
        let count = |s: &mut crate::Server, op| {
            let n = s
                .entity
                .clients
                .get_mut(&c)
                .unwrap()
                .outbox
                .iter()
                .filter(|(o, b)| {
                    *o == op && b[0..2] == npc.to_le_bytes() && b[4..8] == 32u32.to_le_bytes()
                })
                .count();
            s.entity.clients.get_mut(&c).unwrap().outbox.clear();
            n
        };
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.mob_mut(npc).unwrap().combat.stun.start(3000);
        s.sync_stun_state(npc);
        s.sync_stun_state(npc);
        assert_eq!(count(&mut s, eq_rof2::ops::OP_PlayerStateAdd), 1);
        s.mob_mut(npc).unwrap().combat.stun.stop();
        s.sync_stun_state(npc);
        assert_eq!(count(&mut s, eq_rof2::ops::OP_PlayerStateRemove), 1);
        // the AI pass of an idle NPC takes its short way, which still announces both
        s.mob_mut(npc).unwrap().combat.stun.start(3000);
        s.ai_events();
        assert_eq!(count(&mut s, eq_rof2::ops::OP_PlayerStateAdd), 1);
        s.mob_mut(npc).unwrap().combat.stun.stop();
        s.ai_events();
        assert_eq!(count(&mut s, eq_rof2::ops::OP_PlayerStateRemove), 1);
    }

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
