//! The melee of `Bot::AI_Process` (zone/bot.cpp:2443-2470) and `Bot::DoAttackRounds` (bot.cpp:2850): the class
//! attacks, then the primary hand's procs and rounds on its timer, the double melee round effect, then the off
//! hand's procs and rounds when its dual wield check passes. A round is a swing, a second one with
//! `Bot::CheckBotDoubleAttack`, the extra attack chances, and from the main hand the triple attack and flurry.

use crate::Server;
use crate::combat::FormulaRandom;
use crate::combat::extra_attacks;
use crate::item_instance::{ItemInstance, Serials};
use eq_formulas::mob::{Mob, class, skill};
use eq_formulas::rng::EqRandom;

const SLOT_PRIMARY: i32 = 13;
const SLOT_SECONDARY: i32 = 14;
const NPC_FLURRY: u32 = 1045;
const CHAT_NPC_FLURRY: u32 = 305;

impl Server {
    /// The bot's worn item as an instance (`GetBotItem(slot)`), for the proc code that reads one.
    fn bot_worn_instance(&self, id: u16, slot: i32) -> Option<ItemInstance> {
        let w = self
            .entity
            .npcs
            .get(&id)?
            .bot
            .as_deref()?
            .worn
            .iter()
            .find(|w| i32::from(w.slot) == slot)?;
        let mut i = ItemInstance::new(w.item.clone(), w.charges, &mut Serials::default());
        i.charges = w.charges;
        Some(i)
    }

    /// `TryCombatProcs(item, tar, hand)` of the bot's hand, then (`defensive`) `TriggerDefensiveProcs`.
    async fn bot_hand_procs(&mut self, id: u16, target: u16, hand: i32, defensive: bool) {
        let inst = self.bot_worn_instance(id, hand);
        Box::pin(self.try_combat_procs(id, target, hand, inst)).await;
        if defensive {
            Box::pin(self.trigger_defensive_procs(id, target, hand)).await;
        }
    }

    /// `HasTwoHanderEquipped`: a two hander in the primary hand.
    fn bot_two_hander(&self, id: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .and_then(|n| n.equipment.get(SLOT_PRIMARY as usize))
            .and_then(|e| e.as_ref())
            .is_some_and(|i| matches!(i.ItemType, 1 | 4 | 35))
    }

    /// `Bot::CheckBotDoubleAttack` (bot.cpp:2008)
    fn bot_check_double_attack(&mut self, m: &Mob, two_hander: bool) -> bool {
        let give = m
            .aabonuses
            .give_double_attack
            .wrapping_add(m.spellbonuses.give_double_attack)
            .wrapping_add(m.itembonuses.give_double_attack);
        let s = m.get_skill(skill::DOUBLE_ATTACK);
        if s == 0 && give == 0 {
            return false;
        }
        let bonus = if matches!(m.class, class::PALADIN | class::SHADOW_KNIGHT) && !two_hander {
            0
        } else {
            m.aabonuses.double_attack_chance
                + m.spellbonuses.double_attack_chance
                + m.itembonuses.double_attack_chance
        };
        let chance = if s != 0 {
            ((s + i32::from(m.level)) as f32 * ((100.0 + bonus as f32 + give as f32) / 100.0))
                / 500.0
        } else {
            (give.wrapping_add(bonus as u32)) as f32 / 100.0
        };
        FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()).roll_f(f64::from(chance))
    }

    /// `Mob::CanThisClassTripleAttack` and `Bot::CheckTripleAttack` (bot.cpp:2046)
    fn bot_triple_attack(&mut self, m: &Mob) -> Option<bool> {
        let classic = self.rules.b("Combat:ClassicTripleAttack");
        let can = if classic {
            m.level >= 60
                && matches!(
                    m.class,
                    class::WARRIOR | class::RANGER | class::MONK | class::BERSERKER
                )
        } else {
            m.get_skill(skill::TRIPLE_ATTACK) > 0
        };
        if !can {
            return None;
        }
        let mut chance = if classic {
            match m.class {
                class::WARRIOR => self.rules.i("Combat:ClassicTripleAttackChanceWarrior"),
                class::RANGER => self.rules.i("Combat:ClassicTripleAttackChanceRanger"),
                class::MONK => self.rules.i("Combat:ClassicTripleAttackChanceMonk"),
                _ => self.rules.i("Combat:ClassicTripleAttackChanceBerserker"),
            }
        } else {
            m.get_skill(skill::TRIPLE_ATTACK)
        };
        if chance < 1 {
            return Some(false);
        }
        let inc = m.aabonuses.triple_attack_chance
            + m.spellbonuses.triple_attack_chance
            + m.itembonuses.triple_attack_chance;
        chance = (chance as f32 * (1.0 + inc as f32 / 100.0)) as i32;
        chance = (chance * 100) / (chance + 800);
        Some(self.roll_int(1, 100) <= chance)
    }

    /// `Bot::DoAttackRounds(target, hand)` (bot.cpp:2850)
    pub(crate) async fn bot_attack_rounds(&mut self, id: u16, target: u16, hand: i32) {
        if !self.fighter_alive(target) {
            return;
        }
        Box::pin(self.melee_swing(id, target, hand)).await;
        let Some(m) = self.fighter(id) else { return };
        let give = m
            .aabonuses
            .give_double_attack
            .wrapping_add(m.spellbonuses.give_double_attack)
            .wrapping_add(m.itembonuses.give_double_attack);
        // Mob::CanThisClassDoubleAttack (not a client): the skill
        let mut can_double = m.get_skill(skill::DOUBLE_ATTACK) > 0;
        // an off hand doubles only with skill 150 or more, or any GiveDoubleAttack
        if can_double && hand == SLOT_SECONDARY {
            can_double = m.get_skill(skill::DOUBLE_ATTACK) > 149 || give > 0;
        }
        let two = self.bot_two_hander(id);
        if !can_double || !self.bot_check_double_attack(&m, two) {
            return;
        }
        Box::pin(self.melee_swing(id, target, hand)).await;
        if hand == SLOT_PRIMARY {
            let (chance, atks) = extra_attacks(&m, if two { 0 } else { 1 });
            if chance != 0 && self.roll(chance) {
                for _ in 0..atks {
                    Box::pin(self.melee_swing(id, target, hand)).await;
                }
            }
        }
        if hand == SLOT_SECONDARY {
            let (chance, atks) = extra_attacks(&m, 2);
            if chance != 0 && self.roll(chance) {
                for _ in 0..atks {
                    Box::pin(self.melee_swing(id, target, hand)).await;
                }
            }
        }
        // only the main hand triples
        if hand == SLOT_PRIMARY && self.bot_triple_attack(&m) == Some(true) {
            Box::pin(self.melee_swing(id, target, hand)).await;
            let flurry = m.aabonuses.flurry_chance
                + m.spellbonuses.flurry_chance
                + m.itembonuses.flurry_chance;
            if flurry != 0 && self.roll(flurry) {
                Box::pin(self.melee_swing(id, target, hand)).await;
                if self.roll(flurry) {
                    Box::pin(self.melee_swing(id, target, hand)).await;
                }
                let (bot, tname) = (self.clean_name(id), self.clean_name(target));
                let owner = self
                    .entity
                    .npcs
                    .get(&id)
                    .and_then(|n| n.bot.as_deref())
                    .and_then(|b| b.owner);
                if let Some(c) = owner.and_then(|o| self.entity.clients.get_mut(&o)) {
                    c.message_string_args(CHAT_NPC_FLURRY, NPC_FLURRY, &[&bot, &tname]);
                }
            }
        }
    }

    /// `Mob::TryDoubleMeleeRoundEffect` (mob.cpp:6870): a chance of a second round, with its damage bonus.
    fn bot_try_double_melee_round(&mut self, id: u16, m: &Mob) -> bool {
        let chance = m.aabonuses.more.double_melee_round[0]
            + m.itembonuses.more.double_melee_round[0]
            + m.spellbonuses.more.double_melee_round[0];
        let twice = chance != 0 && self.roll(chance);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.double_melee_round = twice;
        }
        twice
    }

    /// The swings of `Bot::AI_Process` (bot.cpp:2443-2470) for a bot that its AI step allowed to fight: the class
    /// attacks, then the primary hand (its procs, the defensive procs, the rounds and a second round by chance),
    /// then the off hand when its dual wield check passes.
    pub(crate) async fn bot_melee(
        &mut self,
        id: u16,
        target: u16,
        dual: bool,
        class_attacks: bool,
    ) {
        self.npc_engaged_start(id);
        if class_attacks {
            Box::pin(self.bot_class_attacks(id, target, false)).await;
        }
        // TargetValidation
        if !self.fighter_alive(id) || !self.fighter_alive(target) {
            return;
        }
        let primary = self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.combat.timers.primary.check());
        if primary {
            Box::pin(self.bot_hand_procs(id, target, SLOT_PRIMARY, true)).await;
            Box::pin(self.bot_attack_rounds(id, target, SLOT_PRIMARY)).await;
            let Some(m) = self.fighter(id) else { return };
            if self.bot_try_double_melee_round(id, &m) {
                Box::pin(self.bot_attack_rounds(id, target, SLOT_PRIMARY)).await;
            }
        }
        if !self.fighter_alive(id) || !self.fighter_alive(target) {
            return;
        }
        let secondary = dual
            && self
                .entity
                .npcs
                .get_mut(&id)
                .is_some_and(|n| n.combat.timers.secondary.check());
        if secondary && let Some(m) = self.fighter(id) {
            let pass = self.rules.f().check_dual_wield(
                &m,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            );
            if pass {
                Box::pin(self.bot_hand_procs(id, target, SLOT_SECONDARY, false)).await;
                Box::pin(self.bot_attack_rounds(id, target, SLOT_SECONDARY)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spawn::bot_from_data;
    use eq_db_repos::tables::bot_data::BotData;

    /// bot.cpp:2008-2070: the double attack needs the skill (or GiveDoubleAttack) and rolls
    /// `(skill + level) / 500`; the triple attack needs its skill; a knight without a two hander has no bonus.
    #[tokio::test]
    async fn a_bot_doubles_and_triples_by_its_skills() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        let m = s.fighter(id).unwrap();
        assert!(!s.bot_check_double_attack(&m, false), "no skill");
        assert_eq!(s.bot_triple_attack(&m), None, "no triple attack skill");
        let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
        use eq_formulas::mob::skill;
        caps.insert((1, 20, skill::DOUBLE_ATTACK as u8), 1000);
        caps.insert((1, 20, skill::TRIPLE_ATTACK as u8), 1000);
        let m = s.fighter(id).unwrap();
        assert!(
            s.bot_check_double_attack(&m, false),
            "(1000 + 20) / 500 is more than certain"
        );
        assert!(s.bot_triple_attack(&m).is_some());
    }
}
