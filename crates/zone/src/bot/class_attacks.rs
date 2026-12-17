//! `Bot::DoClassAttacks` (zone/bot.cpp:5306): the taunt, the monk's tiger claw timer and the class attack
//! (bash, kick, frenzy, the monk specials, backstab) of a bot, on its own timers and skill rules.
//!
//! Not yet: the Master Wu message to the owner
//! (`booMonkWuMessage`, an owner option the port does not keep yet: it is off by default).

use crate::Server;
use crate::special_attacks::{ANIM_2H_SLASHING, ANIM_KICK, ANIM_TAIL_RAKE, sk};
use eq_formulas::combat::DMG_INVULNERABLE;
use eq_formulas::mob::class;

const TAUNT_REUSE: i32 = 5;
const BACKSTAB_REUSE: i32 = 9;
const FRENZY_REUSE: i32 = 10;
const SLOT_SHOULDERS: i16 = 7;
const SLOT_FEET: i16 = 19;
const SLOT_SECONDARY: usize = 14;
const SLOT_PRIMARY: usize = 13;
const SLOT_FEET_I: usize = 19;

impl Server {
    /// `Bot::DoClassAttacks(target, IsRiposte)`
    pub(crate) async fn bot_class_attacks(&mut self, id: u16, target: u16, riposte: bool) {
        if !self.attack_allowed(id, target) {
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.bot.is_none()
            || n.appearance == 3
            || n.mob.casting.is_casting()
            || n.ai.currently_fleeing
            || n.combat.stun.active()
            || n.buffs.mezzed
            || n.buffs.divine_aura
            || n.current_hp < 0
        {
            return;
        }
        let ca_time = n.combat.classattack.check_reset(false);
        let b = n.bot.as_deref_mut().expect("checked");
        let taunt_time = b.process.taunt.check();
        let ma_time = b.process.monk_attack.check_reset(false);
        let Some(m) = self.fighter(id) else { return };
        let haste_mod =
            (self.rules.f().haste(&m, &self.rules.formula, None) as f32 * 0.01).max(0.0001);
        let skill = |s: usize| m.get_skill(s) > 0;
        if taunt_time && !skill(sk::TAUNT) {
            // a bot without the skill stops asking (CalcBotStats starts it again)
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.process.taunt.disable();
            }
            return;
        }
        let taunting = self.entity.npcs.get(&id).is_some_and(|n| n.taunting);
        let npc_target = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|t| t.bot.is_none());
        if taunting && npc_target && taunt_time {
            let top = self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.combat.target)
                .and_then(|t| self.entity.npcs.get(&t))
                .and_then(|t| t.combat.hate.target());
            if top.is_some_and(|t| t != id) {
                let text = format!("Taunting {}.", self.bot_clean_name(target));
                self.bot_raid_group_say(id, &text);
                self.taunt(id, target, false, 0, false, 0).await;
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.process.taunt.start(TAUNT_REUSE as u32 * 1000);
                }
            }
        }
        if ma_time && m.class == class::MONK {
            if !skill(sk::TIGER_CLAW) {
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.process.monk_attack.disable();
                }
                return;
            }
            let reuse = Box::pin(self.monk_special_attack(id, target, sk::TIGER_CLAW)).await - 1;
            self.bot_master_wu(id, sk::TIGER_CLAW).await;
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.process
                    .monk_attack
                    .start((reuse as f32 * 1000.0 / haste_mod) as u32);
            }
        }
        if !ca_time {
            return;
        }
        let level = i32::from(m.level);
        let mut reuse = TAUNT_REUSE * 1000;
        let base_race = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.base_race);
        let skill_to_use = match m.class {
            class::WARRIOR | class::CLERIC | class::SHADOW_KNIGHT | class::PALADIN => {
                // Ogre, Troll, Barbarian
                let large = matches!(base_race, 128 | 9 | 2);
                let shield = self
                    .bot_item_view(id, SLOT_SECONDARY)
                    .is_some_and(|i| i.item_type == 8);
                let two_hander_aa = self
                    .bot_item_view(id, SLOT_PRIMARY)
                    .is_some_and(|i| matches!(i.item_type, 1 | 4 | 35))
                    && self.bot_get_aa(id, crate::bot::aas::AA_2H_BASH) >= 1;
                (large || (skill(sk::BASH) && (shield || two_hander_aa))).then_some(sk::BASH)
            }
            class::RANGER | class::BEASTLORD => skill(sk::KICK).then_some(sk::KICK),
            class::BERSERKER => skill(sk::FRENZY).then_some(sk::FRENZY),
            class::MONK => [
                sk::FLYING_KICK,
                sk::DRAGON_PUNCH,
                sk::EAGLE_STRIKE,
                sk::ROUND_KICK,
                sk::KICK,
            ]
            .into_iter()
            .find(|&s| skill(s)),
            class::ROGUE => skill(sk::BACKSTAB).then_some(sk::BACKSTAB),
            _ => None,
        };
        let _ = level;
        let cur_target = self.entity.npcs.get(&id).and_then(|n| n.combat.target);
        let dmg = skill_to_use.map_or(0, |s| {
            // bot.cpp:5441 GetBaseSkillDamage(skill, GetTarget()): not the riposte's attacker
            self.bot_base_skill_damage(id, s, cur_target.unwrap_or(0))
        });
        match skill_to_use {
            Some(sk::BASH) if target != id => {
                self.do_anim(id, ANIM_TAIL_RAKE);
                let weak = self.slot_weapon_damage(id, target, Some(SLOT_SECONDARY as i16)) <= 0
                    && self.slot_weapon_damage(id, target, Some(SLOT_SHOULDERS)) <= 0;
                let dmg = if weak { DMG_INVULNERABLE } else { dmg };
                Box::pin(self.do_bot_special_attack_damage(
                    id,
                    target,
                    sk::BASH,
                    dmg,
                    0,
                    -1,
                    reuse,
                ))
                .await;
            }
            Some(sk::FRENZY) => {
                let mut rounds = 1;
                let frenzy_mod = ((FRENZY_REUSE - 1) as f32 / haste_mod) as i32;
                reuse = FRENZY_REUSE * 1000;
                self.do_anim(id, ANIM_2H_SLASHING);
                // bards can riposte frenzy; only a berserker's own frenzy rolls extra rounds
                if !riposte && m.class == class::BERSERKER {
                    let chance = level * 2 + m.get_skill(sk::FRENZY);
                    for _ in 0..2 {
                        if self.roll_int(0, 450) < chance {
                            rounds += 1;
                        }
                    }
                }
                for _ in 0..rounds {
                    if let Some(t) = cur_target.filter(|&t| t != id && self.attack_allowed(id, t)) {
                        Box::pin(self.do_bot_special_attack_damage(
                            id,
                            t,
                            sk::FRENZY,
                            dmg,
                            0,
                            dmg,
                            frenzy_mod,
                        ))
                        .await;
                    }
                }
                if riposte {
                    reuse = 0;
                }
            }
            Some(sk::KICK) if target != id => {
                self.do_anim(id, ANIM_KICK);
                let dmg = if self.slot_weapon_damage(id, target, Some(SLOT_FEET)) <= 0 {
                    DMG_INVULNERABLE
                } else {
                    dmg
                };
                Box::pin(self.do_bot_special_attack_damage(
                    id,
                    target,
                    sk::KICK,
                    dmg,
                    0,
                    -1,
                    reuse,
                ))
                .await;
            }
            Some(s @ (sk::FLYING_KICK | sk::DRAGON_PUNCH | sk::EAGLE_STRIKE | sk::ROUND_KICK)) => {
                reuse = Box::pin(self.monk_special_attack(id, target, s)).await - 1;
                self.bot_master_wu(id, s).await;
                reuse *= 1000;
            }
            Some(sk::BACKSTAB) => {
                reuse = if riposte { 0 } else { BACKSTAB_REUSE * 1000 };
                Box::pin(self.try_backstab(id, target, reuse)).await;
            }
            _ => {}
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat
                .classattack
                .start((reuse as f32 / haste_mod) as u32);
        }
    }

    /// `Bot::GetBaseSkillDamage(skill, target)` (bot.cpp:5160): the bot's worn boots, primary and shield count. A kick
    /// has no skill steps and a capped boot bonus, a bash needs no shield or two hander to count, a round kick is 0.
    pub(crate) fn bot_base_skill_damage(&mut self, id: u16, s: usize, target: u16) -> i64 {
        use crate::special_attacks::{
            DamageSource, ElemResists, base_skill_damage, resist_elemental_weapon_dmg,
        };
        let Some(m) = self.fighter(id) else { return 0 };
        let sl = m.get_skill(s);
        let level = m.level;
        let primary = self.bot_item_view(id, SLOT_PRIMARY);
        let feet_ac = self.bot_item_view(id, SLOT_FEET_I).map_or(0, |i| i.ac);
        let rules = &self.rules;
        let mut d = DamageSource {
            level,
            skill_level: sl,
            is_client: true,
            primary: primary.is_some(),
            feet_ac,
            ..Default::default()
        };
        match s {
            sk::KICK => {
                let skill_bonus = sl as f32 / 10.0;
                let ac_bonus = (feet_ac as f32 / 25.0).min(skill_bonus);
                i64::from(rules.i("Combat:KickBaseDamage"))
                    + i64::from((ac_bonus + skill_bonus) as i32)
            }
            sk::BASH => {
                let skill_bonus = sl as f32 / 10.0;
                let shield = self
                    .bot_item_view(id, SLOT_SECONDARY)
                    .filter(|i| i.item_type == 8);
                let two = primary.filter(|p| matches!(p.item_type, 1 | 4 | 35));
                let ac = shield.or(two).map_or(0, |i| i.ac);
                let ac_bonus = (ac as f32 / 25.0).min(skill_bonus);
                i64::from(rules.i("Combat:BashBaseDamage"))
                    + i64::from((ac_bonus + skill_bonus) as i32)
            }
            sk::ROUND_KICK => 0,
            sk::BACKSTAB => {
                if let Some(w) = primary.filter(|p| p.item_type == 2) {
                    let mut base = if w.backstab != 0 {
                        w.backstab
                    } else {
                        w.damage
                    };
                    if let Some(t) = self.fighter(target) {
                        if w.elem.iter().any(|&e| e != 0) {
                            let r = ElemResists {
                                mr: t.mr,
                                fr: t.fr,
                                cr: t.cr,
                                pr: t.pr,
                                dr: t.dr,
                                corrup: t.corrup,
                                phr: t.phr,
                            };
                            base += i64::from(resist_elemental_weapon_dmg(w.elem, r, &mut || {
                                self.roll_int(0, 200)
                            }));
                        }
                        base += Self::bane_damage(&w, &t);
                    }
                    d.backstab_base = Some(base);
                }
                base_skill_damage(&self.rules, s, &d)
            }
            _ => base_skill_damage(rules, s, &d),
        }
    }

    /// Technique of Master Wu (SE 283): each success, at a quarter of the chance every time, is one more monk
    /// special attack on the bot's target (`Combat:ClassicMasterWu` picks a random one).
    async fn bot_master_wu(&mut self, id: u16, skill: usize) {
        let mut wu = self.bonus_sum_limit(id, 283, None);
        if wu == 0 {
            return;
        }
        let mut extra = 0;
        while wu > 0 && self.roll(wu) {
            extra += 1;
            wu /= 4;
        }
        let classic = self.rules.b("Combat:ClassicMasterWu");
        while extra > 0 {
            let Some(t) = self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.combat.target)
                .filter(|&t| self.attack_allowed(id, t))
            else {
                break;
            };
            let s = if classic {
                [
                    sk::FLYING_KICK,
                    sk::DRAGON_PUNCH,
                    sk::EAGLE_STRIKE,
                    sk::TIGER_CLAW,
                    sk::ROUND_KICK,
                ][self.roll_int(0, 4) as usize]
            } else {
                skill
            };
            Box::pin(self.monk_special_attack(id, t, s)).await;
            extra -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spawn::bot_from_data;
    use crate::npc_types::NpcType;
    use crate::special_attacks::sk;
    use eq_db_repos::tables::bot_data::BotData;
    use std::sync::Arc;

    /// bot.cpp:5306: an Ogre warrior bashes (a large race needs no shield), and the class attack timer then waits
    /// out the reuse time; a bot with no class attack at all (a wizard) still restarts the timer.
    #[tokio::test]
    async fn a_large_race_warrior_bashes_and_waits_for_the_timer() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Ogrebot".into(),
            race: 128,
            class_: 1,
            level: 30,
            hp: 500,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        bot.position = [1.0, 2.0, 3.0, 0.0];
        let id = s.add_bot(bot);
        let t = NpcType {
            level: 30,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(crate::npc::Npc::new(
            Arc::new(t),
            0,
            [1.5, 2.0, 3.0, 0.0],
            None,
        ));
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(1);
        crate::timer::set_for_test(3000);
        // the first call finds no taunt skill (an empty skill table here) and disables the taunt timer, as bot.cpp:5328
        s.bot_class_attacks(id, npc, false).await;
        s.bot_class_attacks(id, npc, false).await;
        let n = s.entity.npcs.get_mut(&id).unwrap();
        assert!(
            n.combat.classattack.remaining() > 0,
            "the class attack timer restarted with the bash's reuse"
        );
        let first = n.combat.classattack.remaining();
        s.bot_class_attacks(id, npc, false).await;
        assert_eq!(
            s.entity.npcs[&id].combat.classattack.remaining(),
            first,
            "not ready: nothing done"
        );
    }

    /// bot.cpp:5160: a bot's kick is the rule's base plus a tenth of its skill (the boots add up to as much again);
    /// a round kick is 0.
    #[tokio::test]
    async fn a_bots_kick_and_round_kick_damage() {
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
            name: "Kicker".into(),
            race: 1,
            class_: 5,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((5, 20, 30), 100);
        let base = i64::from(s.rules.i("Combat:KickBaseDamage"));
        assert_eq!(s.bot_base_skill_damage(id, sk::KICK, 99), base + 10);
        assert_eq!(s.bot_base_skill_damage(id, sk::ROUND_KICK, 99), 0);
    }
}
