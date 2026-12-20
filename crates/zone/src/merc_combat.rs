//! A merc's fighting on its own path (zone/merc.cpp): the swings of `Merc::AI_Process` (the main hand round with the
//! double, triple and quad attacks, flurry, the extra attack chance and the off hand), `Merc::DoClassAttacks`,
//! `Merc::TryHide`, and `Merc::Death`. `Merc::Attack` is `NPC::Attack` after a null target test (a target here is
//! always a mob), `Merc::Damage` is `NPC::Damage` (which already turns spell 0 into `SPELL_UNKNOWN`, and a dead
//! mob takes no damage), `Merc::SetTarget` is `NPC::SetTarget`.

use eq_formulas::combat::{DMG_INVULNERABLE, SLOT_PRIMARY, SLOT_SECONDARY};
use eq_formulas::mob::{class, skill};

use crate::Server;
use crate::combat::{delay_ms, hundred_hands_delay};
use crate::merc_ai::{CASTERDPS, HEALER, MELEEDPS};
use crate::special_attacks::{
    ANIM_KICK, ANIM_TAIL_RAKE, BACKSTAB_REUSE, BASH_REUSE, KICK_REUSE, TAUNT_REUSE, sk, spec,
};

impl Server {
    /// Who `NPC::Death` pays for a kill of `id`'s: a pet's or merc's kill is its owner's (`GetUltimateOwner`), a merc's
    /// only when it is in a group or raid with that owner (`give_exp->IsInGroupOrRaid(ultimate_owner)`), else nobody's.
    pub(crate) fn exp_credit_of(&self, id: u16) -> u16 {
        // a bot (`Bot::HasOwner`: it has an owner client) or the pet of one: the owner client gets the kill when the
        // bot is in its group or raid (`IsInGroupOrRaid`), nobody when not (NPC::Death, attack.cpp:2603)
        let bot_of = |id: u16| {
            let n = self.entity.npcs.get(&id)?;
            if n.bot.is_some() {
                return Some(id);
            }
            n.pet
                .as_ref()
                .filter(|p| p.owner_bot)
                .map(|p| p.owner)
                .filter(|b| self.entity.npcs.get(b).is_some_and(|b| b.bot.is_some()))
        };
        if let Some(bot) = bot_of(id) {
            let owner = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .and_then(|b| b.owner)
                .filter(|o| self.entity.clients.contains_key(o));
            return match owner {
                Some(o) if self.mob_in_group_or_raid(bot, o, false) => o,
                _ => 0,
            };
        }
        let owner = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.merc.as_deref())
            .map(|m| m.owner)
            .filter(|o| self.entity.clients.contains_key(o));
        match owner {
            Some(o) if self.mob_in_group_or_raid(id, o, false) => o,
            Some(_) => 0,
            None => self.ultimate_owner(id),
        }
    }

    /// `IsMerc()` of an entity id
    pub(crate) fn is_merc_entity(&self, id: u16) -> bool {
        self.entity.npcs.get(&id).is_some_and(|n| n.merc.is_some())
    }

    /// The mob `t` is still the merc's target and has not died (`GetTarget()` after a swing that may have killed it; the swings of
    /// merc.cpp:1217-1240).
    fn merc_still_targets(&self, id: u16, t: u16) -> bool {
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.combat.target == Some(t))
            && !self.has_died(t)
    }

    /// The swings of `Merc::AI_Process` (zone/merc.cpp:1215-1330) at combat range, after the positioning. True
    /// when upstream returns from `AI_Process` there (an enraged target the merc is not behind).
    pub(crate) async fn merc_attack_rounds(&mut self, id: u16, t: u16) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let (c, dead) = (n.class_, n.appearance == crate::npc::EA_DEAD);
        // `!IsMercCaster() && GetTarget() && !IsStunned() && !IsMezzed() && (GetAppearance() != eaDead)`
        if c == HEALER
            || c == CASTERDPS
            || dead
            || n.combat.stun.active()
            || n.buffs.mezzed
            || n.combat.target != Some(t)
        {
            return false;
        }
        // stop attacking if the target is enraged
        let enraged = self.entity.npcs.get(&t).is_some_and(|tn| tn.combat.enraged);
        if enraged && !self.merc_behind_pub(id, t) {
            return true;
        }
        // first, the special attack of the class (kick, backstab, ...)
        self.merc_do_class_attacks(id, t).await;
        let Some(m) = self.fighter(id) else {
            return false;
        };
        // NPC::SetAttackTimer: the type's delay, hasted, with Hundred Hands (the timers start at once)
        let haste = self.rules.f().haste(&m, &self.rules.formula, None);
        let hh = m.itembonuses.hundred_hands + m.spellbonuses.hundred_hands;
        let revamp = self.rules.b("Spells:Jun182014HundredHandsRevamp");
        let min_delay = self.rules.i("Combat:MinHastedDelay").max(1) as u32;
        let units = self
            .entity
            .npcs
            .get(&id)
            .map_or(0, |n| n.npc_type.combat.attack_delay as i32);
        let delay =
            hundred_hands_delay(units, delay_ms(units, haste, 1), hh, revamp).max(min_delay);
        // CanThisClassDualWield (the DualWield ability, or a secondary weapon), and NPC::SetAttackTimer disables the
        // off hand timer while a two hander is held (unless the merc has the quadruple attack)
        let dual = self.entity.npcs.get(&id).is_some_and(|n| {
            let two_hander = n
                .equipment
                .get(SLOT_PRIMARY as usize)
                .and_then(|w| w.as_ref())
                .is_some_and(|w| matches!(w.ItemType, 1 | 4 | 35));
            // the DualWield ability (special ability 8)
            (m.special[8] != 0
                || n.equipment
                    .get(SLOT_SECONDARY as usize)
                    .is_some_and(Option::is_some))
                && !(two_hander && m.special[spec::QUADRUPLE_ATTACK] == 0)
        });
        let primary = {
            let Some(n) = self.entity.npcs.get_mut(&id) else {
                return false;
            };
            if !n.combat.timers.primary.enabled() {
                n.combat.timers.primary.start(delay);
                n.combat.timers.primary.trigger();
            }
            if dual && !n.combat.timers.secondary.enabled() {
                n.combat.timers.secondary.start(delay);
                n.combat.timers.secondary.trigger();
            }
            n.combat.timers.primary.check()
        };
        let doubles = self.rules.f().can_this_class_double_attack(&m);
        let owner_here = |s: &Self| {
            s.entity
                .npcs
                .get(&id)
                .and_then(|n| n.merc.as_deref())
                .is_some_and(|ms| s.entity.mob_ref(ms.owner).is_some())
        };
        // try main hand first
        if primary {
            self.npc_engaged_start(id);
            Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, false)).await;
            if owner_here(self) && self.merc_still_targets(id, t) && doubles {
                if owner_here(self) {
                    Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, true)).await;
                }
                if owner_here(self)
                    && self.merc_still_targets(id, t)
                    && m.special[spec::TRIPLE_ATTACK] != 0
                {
                    Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, true)).await;
                }
                // quad attack, does this belong here??
                if owner_here(self)
                    && self.merc_still_targets(id, t)
                    && m.special[spec::QUADRUPLE_ATTACK] != 0
                {
                    Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, true)).await;
                }
            }
            // Live AA - Flurry, Rapid Strikes ect (Flurry does not require Triple Attack)
            let flurry = m.aabonuses.flurry_chance
                + m.spellbonuses.flurry_chance
                + m.itembonuses.flurry_chance;
            // (`MessageString(Chat::NPCFlurry, YOU_FLURRY)` reaches no one: a merc is no client)
            if self.merc_still_targets(id, t) && flurry != 0 && self.merc_roll(flurry) {
                Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, false)).await;
                Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, false)).await;
            }
            let extra = m.spellbonuses.extra_attack_chance[0]
                + m.itembonuses.extra_attack_chance[0]
                + m.aabonuses.extra_attack_chance[0];
            if self.merc_still_targets(id, t) && extra != 0 && self.merc_roll(extra) {
                Box::pin(self.melee_swing_ex(id, t, SLOT_PRIMARY, false)).await;
            }
        }
        // now off hand
        if self.merc_still_targets(id, t)
            && dual
            && self
                .entity
                .npcs
                .get_mut(&id)
                .is_some_and(|n| n.combat.timers.secondary.check())
        {
            let mut p = (m.get_skill(skill::DUAL_WIELD)
                + i32::from(m.level)
                + m.aabonuses.ambidexterity
                + m.spellbonuses.ambidexterity
                + m.itembonuses.ambidexterity) as f32
                / 400.0;
            let bonus = m.spellbonuses.dual_wield_chance + m.itembonuses.dual_wield_chance;
            p += p * bonus as f32 / 100.0;
            // `Roll(double)`: Real(0, 1) <= required (max 78% of DW)
            let hit = self
                .zone
                .as_mut()
                .is_some_and(|z| z.spawns.random.real(0.0, 1.0) <= f64::from(p));
            if hit {
                Box::pin(self.melee_swing_ex(id, t, SLOT_SECONDARY, false)).await;
                if doubles && self.merc_still_targets(id, t) && self.fighter_hp(t) > -10 {
                    Box::pin(self.melee_swing_ex(id, t, SLOT_SECONDARY, false)).await;
                }
            }
        }
        false
    }

    /// `Mob::BehindMob(target, GetX(), GetY())`
    fn merc_behind_pub(&self, id: u16, t: u16) -> bool {
        let (Some(me), Some(tp)) = (self.mob_pos(id), self.mob_pos(t)) else {
            return true;
        };
        id == t || crate::ops_skills::mob_angle(tp, me[0], me[1]) > 90.0
    }

    /// `Merc::DoClassAttacks(target)` (zone/merc.cpp:3977): a rogue backstabs from level 10, a warrior kicks (three
    /// times in four) or bashes from `Combat:NPCBashKickLevel`; the timer takes the reuse of the attack, or the
    /// taunt's five seconds when it did nothing.
    pub(crate) async fn merc_do_class_attacks(&mut self, id: u16, t: u16) {
        let due = self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.combat.classattack.check_reset(false));
        // only check attack allowed if we are going to do something
        if !due || !self.attack_allowed(id, t) {
            return;
        }
        let Some(m) = self.fighter(id) else { return };
        let haste_mod = self.rules.f().haste(&m, &self.rules.formula, None) as f32 * 0.01;
        let level = i32::from(m.level);
        let mut reuse = TAUNT_REUSE * 1000;
        match m.class {
            class::ROGUE if level >= 10 => {
                reuse = BACKSTAB_REUSE * 1000;
                Box::pin(self.try_backstab(id, t, reuse)).await;
            }
            class::WARRIOR if level >= self.rules.i("Combat:NPCBashKickLevel") => {
                // tested on live, warrior mobs both kick and bash, kick about 75% of the time
                let kick = self.roll_int(0, 100) > 25;
                let (anim, s, r) = if kick {
                    (ANIM_KICK, sk::KICK, KICK_REUSE)
                } else {
                    (ANIM_TAIL_RAKE, sk::BASH, BASH_REUSE)
                };
                self.do_anim(id, anim);
                let mut dmg = self.base_skill_damage_of(id, s);
                if self.slot_weapon_damage(id, t, None) <= 0 {
                    dmg = DMG_INVULNERABLE;
                }
                reuse = r * 1000;
                Box::pin(self.do_special_attack_damage(id, t, s, dmg, 1, -1, reuse)).await;
            }
            _ => {}
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat
                .classattack
                .start((reuse as f32 / haste_mod.max(0.0001)) as u32);
        }
    }

    /// `Merc::TryHide` (zone/merc.cpp:3757): a rogue merc that is not hidden hides: the clients are told.
    #[allow(dead_code)] // upstream defines it and never calls it
    pub(crate) fn merc_try_hide(&mut self, id: u16) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        if n.class_ != MELEEDPS {
            return false;
        }
        let Some(m) = n.merc.as_deref_mut() else {
            return false;
        };
        // don't hide if already hidden
        if m.ai.hidden {
            return false;
        }
        m.ai.hidden = true;
        // OP_SpawnAppearance: spawn id, type 3 (invisible), parameter 1
        let mut b = [0u8; 8];
        b[..2].copy_from_slice(&id.to_le_bytes());
        b[2..4].copy_from_slice(&3u16.to_le_bytes());
        b[4..].copy_from_slice(&1u32.to_le_bytes());
        self.entity
            .queue_clients(None, false, eq_rof2::ops::OP_SpawnAppearance, &b);
        true
    }

    /// `Mob::AddToHateList` when `other` is a merc (attack.cpp:3217): its owner joins `target`'s hate list at no hate,
    /// or, a feigning owner, its feign memory.
    pub(crate) fn merc_owner_joins_hate(&mut self, merc: u16, target: u16) {
        let Some(owner) = self
            .entity
            .npcs
            .get(&merc)
            .and_then(|n| n.merc.as_deref())
            .map(|m| m.owner)
            .filter(|o| self.entity.clients.contains_key(o))
        else {
            return;
        };
        let feigned = self.entity.clients[&owner].combat.feigned;
        let Some(t) = self.entity.npcs.get_mut(&target) else {
            return;
        };
        if feigned {
            t.combat.add_feign_memory(owner);
        } else if !t.combat.hate.contains(owner) {
            t.combat.hate.add(owner, 0, 0);
        }
    }

    /// `Merc::Death` after `NPC::Death` (zone/merc.cpp:4090): the merc is saved, then suspended; with no owner in the
    /// zone to suspend it for, it goes.
    pub(crate) async fn merc_death(&mut self, id: u16) {
        self.merc_save(id).await;
        if !self.merc_suspend(id).await {
            self.merc_depop(id).await;
        }
    }
}
