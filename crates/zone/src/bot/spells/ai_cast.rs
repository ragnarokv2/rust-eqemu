//! `Bot::AICastSpell` (botspellsai.cpp:24) and `Bot::SetBotSpellRecastTimer` (bot.cpp:10621): the spell AI casts a spell
//! type at a target.
//
// The per-type selectors are in `bot_ai_cast_selector` (heals: `selectors.rs`, the pet: `bot/pets.rs`).

use super::types as t;
use crate::Server;

/// `SpellEffect::DivineAura`
const SE_DIVINE_AURA: i32 = 40;

impl Server {
    /// `GetCleanName()` of a mob in the zone ("myself" is the caller's to pick).
    pub(crate) fn bot_clean_name(&self, id: u16) -> String {
        self.entity
            .mob_ref(id)
            .map(|m| eq_db_repos::latin1_decode(&m.name))
            .unwrap_or_default()
    }

    /// `GetSpellName(id)`
    pub(crate) fn bot_spell_name(&self, id: u16) -> String {
        self.spells
            .get(id)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }

    /// The "Casting {spell} [{type}] on {target}." line of `AICastSpell` and its pickers (`RaidGroupSay`).
    pub(crate) fn bot_say_casting(&mut self, bot: u16, spell_id: u16, spell_type: u16, tar: u16) {
        let who = if tar == bot {
            "myself".to_string()
        } else {
            self.bot_clean_name(tar)
        };
        let text = format!(
            "Casting {} [{}] on {}.",
            self.bot_spell_name(spell_id),
            super::names::spell_type_name(spell_type),
            who
        );
        self.bot_raid_group_say(bot, &text);
    }

    /// `Bot::SetBotSpellRecastTimer(spell_type, tar, precast)` (bot.cpp:10621): starts the recast timer of the type on
    /// whoever's settings the cast used (a pet's owner, the target for the types with target settings, else the bot).
    /// A client has no timer in the port, so only a bot's is set.
    pub fn bot_set_spell_recast_timer(
        &mut self,
        bot: u16,
        spell_type: u16,
        tar: u16,
        precast: bool,
    ) {
        if !precast && t::uses_target_settings(spell_type) {
            return;
        }
        let added = match spell_type {
            t::MEZ => self.rules.i("Bots:MezSuccessDelay"),
            t::AE_MEZ => self.rules.i("Bots:AEMezSuccessDelay"),
            _ => 0,
        };
        let ms = (i64::from(self.bot_ultimate_delay(bot, spell_type, Some(tar))) + i64::from(added))
            .max(0) as u32;
        let is_bot = |s: &Self, id: u16| s.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        let (holder, ty) = match self.pet_owner_of(tar) {
            Some(o) if is_bot(self, o) || self.entity.clients.contains_key(&o) => (o, spell_type),
            _ if t::uses_target_settings(spell_type) => (tar, spell_type),
            _ => (bot, spell_type),
        };
        let now = crate::timer::current_time64();
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&holder)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.set_spell_type_recast_timer(ty, ms, now);
        }
    }

    /// `Bot::AICastSpell(tar, chance, spell_type, sub_target_type, sub_type)`: true when a cast started.
    pub fn bot_ai_cast_spell(
        &mut self,
        bot: u16,
        tar: u16,
        chance: u8,
        spell_type: u16,
        sub_target_type: u16,
        sub_type: u16,
    ) -> bool {
        let Some((has_spells, commanded, class, level, stop_melee, engaged)) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref().map(|b| (n, b)))
            .map(|(n, b)| {
                (
                    b.spell_ai.has_spells(),
                    b.spell_ai.commanded_spell,
                    n.mob.class_,
                    n.mob.level,
                    b.base_settings.stop_melee_level,
                    n.is_engaged(),
                )
            })
        else {
            return false;
        };
        let Some(target) = self.mob_ref_or_corpse(tar) else {
            return false;
        };
        let owner = self.pet_owner_of(tar);
        let is_pet = owner.is_some();
        let pet_type = tar_pet_type(self, tar);
        let is_bot = |s: &Self, id: u16| s.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        let of_client_bot = |s: &Self, id: u16| s.entity.clients.contains_key(&id) || is_bot(s, id);
        let charmed = is_pet && pet_type == Some(crate::pets::pet_type::CHARMED);
        let familiar = is_pet && pet_type == Some(crate::pets::pet_type::FAMILIAR);
        if !has_spells
            || (spell_type == t::PET && tar != bot)
            || (t::is_pet(spell_type) && !is_pet)
            || (!t::is_pet(spell_type) && is_pet)
            || (!self.rules.b("Bots:AllowBuffingHealingFamiliars") && familiar)
            || (charmed && spell_type == t::PET_BUFFS && !self.rules.b("Bots:AllowCharmedPetBuffs"))
            || (charmed && spell_type == t::PET_CURES && !self.rules.b("Bots:AllowCharmedPetCures"))
            || (charmed && t::is_heal(spell_type) && !self.rules.b("Bots:AllowCharmedPetHeals"))
        {
            return false;
        }
        if !commanded {
            let roll = self
                .zone
                .as_mut()
                .map_or(0, |z| z.spawns.random.int(0, 100));
            if roll > i32::from(chance) {
                return false;
            }
        }
        if !matches!(spell_type, t::RESURRECT | t::SUMMON_CORPSE) && target.dead {
            let feigned = self
                .entity
                .clients
                .get(&tar)
                .is_some_and(|c| c.combat.feigned);
            if !(feigned || is_bot(self, tar)) {
                return false;
            }
        }
        // SetCastedSpellType(UINT16_MAX), SetTempSpellType(spell_type), SetHasLoS
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.casted_spell_type = u16::MAX;
            b.spell_ai.temp_spell_type = spell_type;
            if !t::requires_los(spell_type) || tar == bot {
                b.spell_ai.has_los = true;
            }
        }
        let ability = |s: &Self, a: usize| s.has_ability(tar, a);
        const SLOW_IMMUNITY: usize = 12;
        const CHARM_IMMUNITY: usize = 14;
        const SNARE_IMMUNITY: usize = 16;
        const FEAR_IMMUNITY: usize = 17;
        const DISPEL_IMMUNITY: usize = 18;
        const PACIFY_IMMUNITY: usize = 31;
        let is_npc = self.entity.npcs.get(&tar).is_some_and(|n| n.bot.is_none());
        match spell_type {
            t::SLOW if ability(self, SLOW_IMMUNITY) => return false,
            t::SNARE if ability(self, SNARE_IMMUNITY) => return false,
            t::AE_LULL | t::LULL if ability(self, PACIFY_IMMUNITY) => return false,
            t::FEAR => {
                if ability(self, FEAR_IMMUNITY) {
                    return false;
                }
                if !commanded && (target.rooted || target.snared == -1) {
                    return false;
                }
            }
            t::DISPEL => {
                if ability(self, DISPEL_IMMUNITY) {
                    return false;
                }
                if !commanded && target.dispellable <= 0 {
                    return false;
                }
            }
            t::HATE_REDUX => {
                if !commanded && !self.bot_needs_hate_redux(bot, tar) {
                    return false;
                }
            }
            t::IN_COMBAT_BUFF => {
                // IsCasterClass: Cleric, Druid, Shaman, Necromancer, Wizard, Magician, Enchanter, Beastlord
                let caster = matches!(class, 2 | 6 | 10..=14 | 15);
                if !commanded && class != 10 && caster && level >= stop_melee {
                    return false;
                }
            }
            t::HATE_LINE if !is_npc => return false,
            t::IN_COMBAT_BUFF_SONG
            | t::BUFF
            | t::PET_BUFFS
            | t::PRE_COMBAT_BUFF
            | t::DAMAGE_SHIELDS
            | t::PET_DAMAGE_SHIELDS
            | t::RESIST_BUFFS
            | t::PET_RESIST_BUFFS
            | t::TELEPORT
            | t::SUCCOR
            | t::BIND_AFFINITY
            | t::IDENTIFY
            | t::LEVITATE
            | t::RUNE
            | t::WATER_BREATHING
            | t::SIZE
            | t::INVISIBILITY
            | t::MOVEMENT_SPEED
            | t::SEND_HOME => {
                if !of_client_bot(self, tar) && !owner.is_some_and(|o| of_client_bot(self, o)) {
                    return false;
                }
            }
            t::PRE_COMBAT_BUFF_SONG | t::OUT_OF_COMBAT_BUFF_SONG => {
                // out-of-combat songs can not be cast in combat
                if !commanded
                    && (engaged || self.entity.npcs.get(&tar).is_some_and(|n| n.is_engaged()))
                {
                    return false;
                }
            }
            t::REGULAR_HEAL
            | t::GROUP_COMPLETE_HEALS
            | t::COMPLETE_HEAL
            | t::FAST_HEALS
            | t::VERY_FAST_HEALS
            | t::GROUP_HEALS
            | t::GROUP_HOT_HEALS
            | t::HOT_HEALS
            | t::PET_REGULAR_HEALS
            | t::PET_COMPLETE_HEALS
            | t::PET_FAST_HEALS
            | t::PET_VERY_FAST_HEALS
            | t::PET_HOT_HEALS
            | t::GROUP_CURES
            | t::CURE
            | t::PET_CURES => {
                if !of_client_bot(self, tar) && !owner.is_some_and(|o| of_client_bot(self, o)) {
                    return false;
                }
            }
            t::RESURRECT => {
                if !self
                    .entity
                    .corpses
                    .get(&tar)
                    .is_some_and(|c| c.player.is_some())
                {
                    return false;
                }
            }
            t::PET => {
                let charmer = self
                    .entity
                    .npcs
                    .get(&bot)
                    .and_then(|n| n.bot.as_deref())
                    .is_some_and(|b| b.orders.charmer);
                if self.pet_of(bot).is_some() || charmer {
                    return false;
                }
            }
            t::CHARM => {
                let has_pet = self.pet_of(bot).is_some();
                if has_pet || charmed || !is_npc || ability(self, CHARM_IMMUNITY) {
                    return false;
                }
            }
            _ => {}
        }
        if let Some(r) = self.bot_ai_cast_selector(bot, tar, class, spell_type) {
            return r;
        }
        let ae = t::is_ae(spell_type) || sub_target_type == super::prioritized::sub_type::AE_TARGET;
        let list = self.bot_prioritized_spells_by_type(
            bot,
            spell_type,
            Some(tar),
            ae,
            sub_target_type,
            sub_type,
        );
        let mut tar = tar;
        for s in list {
            let Some(spell) = self.spells.get(s.spell_id).cloned() else {
                continue;
            };
            let has_los = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .is_some_and(|b| b.spell_ai.has_los);
            if self.bot_requires_los_to_cast(spell_type, &spell) && !has_los {
                continue;
            }
            if spell.formula.effect_id.contains(&SE_DIVINE_AURA) {
                tar = bot; // target self for invul type spells
            }
            let casting = self
                .entity
                .npcs
                .get(&bot)
                .is_some_and(|n| n.mob.casting.is_casting());
            if commanded && casting {
                let current = self
                    .entity
                    .npcs
                    .get(&bot)
                    .and_then(|n| n.mob.casting.active.as_ref())
                    .map(|c| c.spell.name.clone())
                    .unwrap_or_else(|| "my spell".to_string());
                let text = format!(
                    "Interrupting {current}. I have been commanded to try to cast a [{}] spell, {} on {}.",
                    super::names::spell_type_name(spell_type),
                    spell.name,
                    self.bot_clean_name(tar)
                );
                self.bot_raid_group_say(bot, &text);
                self.bot_interrupt_spell(bot);
            }
            if self
                .bot_ai_do_spell_cast(bot, s.spell_index as usize, tar, i32::from(s.mana_cost))
                .is_some()
            {
                let casted = if t::uses_target_settings(spell_type) {
                    if !commanded {
                        self.bot_set_spell_recast_timer(bot, spell_type, tar, true);
                    }
                    u16::MAX
                } else {
                    spell_type
                };
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.spell_ai.casted_spell_type = casted;
                }
                self.bot_say_casting(bot, s.spell_id, spell_type, tar);
                return true;
            }
        }
        false
    }

    /// The per-type selectors of `AICastSpell` (BotCastMez, BotCastNuke, BotCastHeal, BotCastCure, BotCastPet):
    /// `Some(result)` for a type that has one. Not ported yet: such a type casts nothing (see the module comment).
    fn bot_ai_cast_selector(
        &mut self,
        bot: u16,
        tar: u16,
        class: u8,
        spell_type: u16,
    ) -> Option<bool> {
        match spell_type {
            t::AE_MEZ | t::MEZ => Some(self.bot_cast_mez(bot, tar, spell_type)),
            t::AE_NUKES | t::AE_RAINS | t::PBAE_NUKE | t::NUKE | t::AE_STUN | t::STUN => {
                Some(self.bot_cast_nuke(bot, tar, class, spell_type))
            }
            t::REGULAR_HEAL
            | t::GROUP_COMPLETE_HEALS
            | t::COMPLETE_HEAL
            | t::FAST_HEALS
            | t::VERY_FAST_HEALS
            | t::GROUP_HEALS
            | t::GROUP_HOT_HEALS
            | t::HOT_HEALS
            | t::PET_REGULAR_HEALS
            | t::PET_COMPLETE_HEALS
            | t::PET_FAST_HEALS
            | t::PET_VERY_FAST_HEALS
            | t::PET_HOT_HEALS => Some(self.bot_cast_heal(bot, tar, class, spell_type)),
            t::GROUP_CURES | t::CURE | t::PET_CURES => {
                Some(self.bot_cast_cure(bot, tar, spell_type))
            }
            t::PET => Some(self.bot_cast_pet(bot, tar, class, spell_type)),
            _ => None,
        }
    }

    /// `Bot::BotCastHeal` (botspellsai.cpp:495): the heal of the type that suits the target, and the recast timers.
    fn bot_cast_heal(&mut self, bot: u16, tar: u16, class: u8, spell_type: u16) -> bool {
        if !self.bot_target_validation(bot, Some(tar)) {
            return false;
        }
        let pick = self.bot_spell_by_heal_type(bot, spell_type, tar);
        if pick.spell_id == 0 {
            return false;
        }
        if self
            .bot_ai_do_spell_cast(
                bot,
                pick.spell_index as usize,
                tar,
                i32::from(pick.mana_cost),
            )
            .is_none()
        {
            return false;
        }
        let commanded = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .is_some_and(|b| b.spell_ai.commanded_spell);
        let group = self
            .spells
            .get(pick.spell_id)
            .is_some_and(|s| crate::quest_spell_preds::is_group(s));
        // Class::Bard
        if class != 8 && !commanded {
            let targets = if group {
                self.bot_gather_spell_targets(bot, false, Some(tar), false, false)
            } else {
                vec![tar]
            };
            for m in targets {
                self.bot_set_spell_recast_timer(bot, spell_type, m, true);
            }
        }
        let spell = self.bot_spell_name(pick.spell_id);
        let kind = super::names::spell_type_name(spell_type);
        let text = if group {
            format!("Healing the group with {spell} [{kind}].")
        } else {
            let who = if tar == bot {
                "myself".to_string()
            } else {
                self.bot_clean_name(tar)
            };
            format!("Healing {who} with {spell} [{kind}].")
        };
        self.bot_raid_group_say(bot, &text);
        true
    }

    /// `Bot::GetNeedsHateRedux(tar)` (bot.cpp:7883): only a bot target that is engaged, targets an NPC and is not
    /// taunting, with its HP between the type's thresholds.
    pub fn bot_needs_hate_redux(&self, bot: u16, tar: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&tar) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        let target_is_npc = n
            .combat
            .target
            .and_then(|x| self.entity.npcs.get(&x))
            .is_some_and(|x| x.bot.is_none());
        // `HasTargetReflection`: the mob the bot fights has the bot as its own target
        let reflected = n
            .combat
            .target
            .and_then(|x| self.entity.npcs.get(&x))
            .is_some_and(|x| x.combat.target == Some(tar));
        if !n.is_engaged() || !reflected || !target_is_npc || n.taunting {
            return false;
        }
        let _ = b;
        let hp = self.bot_hp_ratio_f32(tar);
        hp > f32::from(self.bot_ultimate_min_threshold(bot, t::HATE_REDUX, Some(tar)))
            && hp < f32::from(self.bot_ultimate_max_threshold(bot, t::HATE_REDUX, Some(tar)))
    }
}

fn tar_pet_type(s: &Server, tar: u16) -> Option<u8> {
    s.entity.npcs.get(&tar)?.pet.as_ref().map(|p| p.pet_type)
}

/// What `AICastSpell` reads of its target, whether it is a mob or a corpse.
struct TargetView {
    dead: bool,
    rooted: bool,
    /// `GetSnaredAmount`: the worst snare as a positive number, -1 for none
    snared: i64,
    /// `CountDispellableBuffs`
    dispellable: i32,
}

impl Server {
    fn mob_ref_or_corpse(&self, id: u16) -> Option<TargetView> {
        if self.entity.corpses.contains_key(&id) {
            return Some(TargetView {
                dead: true,
                rooted: false,
                snared: -1,
                dispellable: 0,
            });
        }
        let m = self.entity.mob_ref(id)?;
        let dead = if let Some(c) = self.entity.clients.get(&id) {
            c.combat.dead || c.combat.appearance == crate::npc::EA_DEAD
        } else {
            self.entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.appearance == crate::npc::EA_DEAD)
        };
        let mut snared = -1i64;
        let mut dispellable = 0;
        for b in m.buffs.slots.iter().flatten() {
            let Some(sp) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            let f = &sp.formula;
            for j in 0..f.effect_id.len() {
                if f.effect_id[j] == 3 {
                    let mut rng = crate::combat::FormulaRandom(&mut crate::npc_spells::Lowest);
                    let Some(me) = self.spell_mob(id) else {
                        continue;
                    };
                    let v = self
                        .rules
                        .f()
                        .calc_spell_effect_value_formula(
                            &me,
                            f.formula[j],
                            i64::from(f.base_value[j]),
                            i64::from(f.max_value[j]),
                            i32::from(b.row.caster_level),
                            f,
                            0,
                            &mut rng,
                        )
                        .value;
                    if v < 0 && v.abs() > snared {
                        snared = v.abs();
                    }
                }
            }
            // CountDispellableBuffs: no counters, not detrimental, not permanent (DF_Permanent 50)
            if b.row.counters == 0 && sp.is_beneficial() && f.buff_duration_formula != 50 {
                dispellable += 1;
            }
        }
        Some(TargetView {
            dead,
            rooted: m.is_rooted(),
            snared,
            dispellable,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;
    use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
    use crate::spell_effects::tests::spell;

    /// botspellsai.cpp:24-330: no spell list casts nothing; a pet type at a non-pet, a dead non-corpse target are
    /// refused; a Slow in the list is cast at an NPC (the cast starts, the type is remembered) and the type's recast
    /// timer is set from its delay.
    #[tokio::test]
    async fn the_ai_casts_a_listed_spell_and_sets_the_type_timer() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        assert!(!s.bot_ai_cast_spell(bot, npc, 100, t::SLOW, u16::MAX, u16::MAX));
        let mut slow = spell(960, 11, -30, 0, true);
        slow.range = 1000.0;
        slow.formula.mana = 10;
        slow.formula.target_type = 5;
        s.spells.insert_for_test(slow);
        let entry = BotSpell {
            spellid: 960,
            r#type: u32::from(t::SLOW),
            manacost: -1,
            priority: 1,
            recast_delay: -1,
            minlevel: 1,
            maxlevel: 255,
            min_hp: 0,
            max_hp: 0,
            ..Default::default()
        };
        let lists = BotSpellLists {
            spells: vec![entry],
            ..Default::default()
        };
        {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
            b.spell_ai.lists = Some(lists);
            b.spell_ai.has_los = true;
        }
        // a pet type at a mob that is no pet
        assert!(!s.bot_ai_cast_spell(bot, npc, 100, t::PET_BUFFS, u16::MAX, u16::MAX));
        assert!(s.bot_ai_cast_spell(bot, npc, 100, t::SLOW, u16::MAX, u16::MAX));
        let c = s.entity.npcs[&bot].mob.casting.active.as_ref().unwrap();
        assert_eq!(
            (c.spell.id, c.slot),
            (960, crate::bot::spells::cast::AI_SLOT)
        );
        let ai = &s.entity.npcs[&bot].bot.as_deref().unwrap().spell_ai;
        // Slow has no target settings: the cast remembers the type for the recast timer
        assert_eq!(ai.casted_spell_type, t::SLOW);
        assert_eq!(ai.casting_index, Some(0));
    }

    /// bot.cpp:10621-10660: the recast timer of a type is the type's delay (plus the Mez delay); a type with target
    /// settings is not set by a cast that is not a precast.
    #[tokio::test]
    async fn the_type_recast_timer_is_the_delay_plus_the_mez_delay() {
        let (mut s, bot, npc, _) = world().await;
        crate::timer::set_for_test(5_000);
        use crate::bot::spells::settings::category as c;
        let b = s
            .entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap();
        b.spell_ai.set_type_setting(c::SPELL_DELAY, t::MEZ, 3000);
        s.bot_set_spell_recast_timer(bot, t::MEZ, npc, false);
        let ai = &s.entity.npcs[&bot].bot.as_deref().unwrap().spell_ai;
        let delay = 3000 + s.rules.i("Bots:MezSuccessDelay") as u32;
        assert!(!ai.spell_type_recast_check(t::MEZ, u64::from(5_000 + delay - 1)));
        assert!(ai.spell_type_recast_check(t::MEZ, u64::from(5_000 + delay)));
    }

    /// botspellsai.cpp:495 and bot.cpp:10663: a wounded bot heals itself with the regular heal of its list; the type's
    /// recast timer is set; a full group heal is not asked for here.
    #[tokio::test]
    async fn a_bot_heals_with_its_regular_heal() {
        let (mut s, bot, _npc, _) = world().await;
        crate::timer::set_for_test(11_000);
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.max_hp = 500;
            n.current_hp = 250;
            n.mob.mana = 100;
        }
        let mut heal = spell(961, 0, 400, 0, false);
        heal.range = 100.0;
        heal.formula.mana = 10;
        heal.formula.target_type = 5;
        heal.formula.cast_time = 3000;
        heal.formula.good_effect = 1;
        s.spells.insert_for_test(heal);
        let entry = BotSpell {
            spellid: 961,
            r#type: u32::from(t::REGULAR_HEAL),
            manacost: -1,
            priority: 1,
            recast_delay: -1,
            minlevel: 1,
            maxlevel: 255,
            ..Default::default()
        };
        let lists = BotSpellLists {
            spells: vec![entry],
            ..Default::default()
        };
        {
            use crate::bot::spells::settings::category as c;
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
            b.spell_ai.lists = Some(lists);
            // the fixture bot's stance holds every type by default
            b.spell_ai
                .set_type_setting(c::SPELL_HOLD, t::REGULAR_HEAL, 0);
            b.spell_ai
                .set_type_setting(c::SPELL_MIN_THRESHOLD, t::REGULAR_HEAL, 0);
            b.spell_ai
                .set_type_setting(c::SPELL_MAX_THRESHOLD, t::REGULAR_HEAL, 100);
            b.spell_ai
                .set_type_setting(c::SPELL_TYPE_MIN_HP_PCT, t::REGULAR_HEAL, 0);
            b.spell_ai
                .set_type_setting(c::SPELL_TYPE_MAX_HP_PCT, t::REGULAR_HEAL, 100);
            b.spell_ai
                .set_type_setting(c::SPELL_TYPE_MIN_MANA_PCT, t::REGULAR_HEAL, 0);
            b.spell_ai
                .set_type_setting(c::SPELL_TYPE_MAX_MANA_PCT, t::REGULAR_HEAL, 100);
        }
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .spell_ai
            .has_los = true;
        let pick = s.bot_spell_by_heal_type(bot, t::REGULAR_HEAL, bot);
        assert_eq!(pick.spell_id, 961);
        assert!(s.bot_ai_cast_spell(bot, bot, 100, t::REGULAR_HEAL, u16::MAX, u16::MAX));
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(961)
        );
        let ai = &s.entity.npcs[&bot].bot.as_deref().unwrap().spell_ai;
        let delay = u32::from(ai.type_setting(t::REGULAR_HEAL).unwrap().delay);
        let now = crate::timer::current_time();
        assert!(!ai.spell_type_recast_check(t::REGULAR_HEAL, u64::from(now + delay - 1)));
        assert!(ai.spell_type_recast_check(t::REGULAR_HEAL, u64::from(now + delay)));
    }

    /// botspellsai.cpp:296-330: the types without a picker of their own (buff, snare, DoT, ...) cast the first spell of
    /// their prioritized list at their target.
    #[tokio::test]
    async fn the_generic_types_cast_from_the_prioritized_list() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        for name in ["Snare", "DOT", "Buff"] {
            assert!(
                s.rules
                    .set(&format!("Bots:PercentChanceToCast{name}"), "100")
            );
        }
        // (id, spell type, effect, value, duration, detrimental, target type, at)
        let cases = [
            (971u16, t::SNARE, 3, -30, 0u32, true, 5, 0u8),
            (972, t::DOT, 0, -10, 20, true, 5, 0),
            (973, t::BUFF, 55, 100, 20, false, 6, 1),
        ];
        for (id, ty, effect, value, duration, detrimental, target_type, at_self) in cases {
            s.entity.npcs.get_mut(&bot).unwrap().mob.casting.active = None;
            s.entity.mob_mut(bot).unwrap().mana = 100;
            let mut sp = spell(id, effect, value, duration, detrimental);
            sp.range = 1000.0;
            sp.formula.mana = 10;
            sp.formula.target_type = target_type;
            sp.formula.good_effect = i8::from(!detrimental);
            s.spells.insert_for_test(sp);
            let lists = BotSpellLists {
                spells: vec![BotSpell {
                    spellid: id,
                    r#type: u32::from(ty),
                    manacost: -1,
                    priority: 1,
                    recast_delay: -1,
                    minlevel: 1,
                    maxlevel: 255,
                    ..Default::default()
                }],
                ..Default::default()
            };
            {
                use crate::bot::spells::settings::category as c;
                let b = s
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .unwrap()
                    .bot
                    .as_deref_mut()
                    .unwrap();
                b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
                b.spell_ai.lists = Some(lists);
                b.spell_ai.has_los = true;
                for (cat, v) in [
                    (c::SPELL_HOLD, 0),
                    (c::SPELL_MIN_THRESHOLD, 0),
                    (c::SPELL_MAX_THRESHOLD, 100),
                    (c::SPELL_TYPE_MIN_HP_PCT, 0),
                    (c::SPELL_TYPE_MAX_HP_PCT, 100),
                    (c::SPELL_TYPE_MIN_MANA_PCT, 0),
                    (c::SPELL_TYPE_MAX_MANA_PCT, 100),
                    (c::SPELL_TYPE_AGGRO_CHECK, 0),
                ] {
                    b.spell_ai.set_type_setting(cat, ty, v);
                }
            }
            let tar = if at_self == 1 { bot } else { npc };
            assert!(
                s.bot_ai_cast_spell(bot, tar, 100, ty, u16::MAX, u16::MAX),
                "type {ty}"
            );
            assert_eq!(
                s.entity.npcs[&bot]
                    .mob
                    .casting
                    .active
                    .as_ref()
                    .map(|c| c.spell.id),
                Some(id)
            );
        }
    }
}
