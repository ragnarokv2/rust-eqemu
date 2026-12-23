//! The bot's casting checks (`Bot::TargetValidation`, `BotHasEnoughMana`, `GetHPRatioForSpellType`, `DoResistCheck`,
//! `DoResistCheckBySpellType`, `HasOrMayGetAggro`, `CastChecks` and the pieces it calls), on the `Server`. `bot`
//! and `tar` are entity ids.

use super::types as t;
use crate::Server;
use crate::spell_data::SpellData;

impl Server {
    /// Whether the mob is dead as the bot code reads it: `GetAppearance() == eaDead || GetHP() < 0`.
    fn bot_mob_is_dead(&self, id: u16) -> bool {
        if let Some(c) = self.entity.clients.get(&id) {
            return c.combat.dead
                || c.combat.appearance == crate::npc::EA_DEAD
                || c.combat_hp() < 0;
        }
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == crate::npc::EA_DEAD || n.current_hp < 0)
    }

    /// `Mob::GetHPRatio` as the float it is (`current_hp * 100 / max_hp`).
    pub(crate) fn bot_hp_ratio_f32(&self, id: u16) -> f32 {
        // the combat `Mob` carries the ratio for a client and an NPC alike
        self.spell_mob(id).map_or(0.0, |m| m.hp_ratio)
    }

    /// The ratio as `uint8` (what `GetHPRatioForSpellType` returns).
    pub(super) fn bot_hp_ratio(&self, id: u16) -> u8 {
        self.bot_hp_ratio_f32(id).max(0.0) as u8
    }

    /// `Bot::TargetValidation` (bot.cpp:3249): neither the bot nor the other is dead.
    pub fn bot_target_validation(&self, bot: u16, other: Option<u16>) -> bool {
        if self.bot_mob_is_dead(bot) {
            return false;
        }
        other.is_some_and(|o| !self.bot_mob_is_dead(o))
    }

    /// `Bot::BotHasEnoughMana` (bot.cpp:10111): the spell's own mana cost.
    pub fn bot_has_enough_mana(&self, bot: u16, spell_id: u16) -> bool {
        let Some(spell) = self.spells.get(spell_id) else {
            return false;
        };
        let mana = self.entity.mob_ref(bot).map_or(0, |m| m.mana);
        mana >= i64::from(spell.formula.mana)
    }

    /// `Bot::GetHPRatioForSpellType` (bot.cpp:12860): the bot's own for the self-directed types, else the target's.
    pub fn bot_hp_ratio_for_spell_type(&self, bot: u16, spell_type: u16, tar: u16) -> u8 {
        match spell_type {
            t::ESCAPE
            | t::HATE_REDUX
            | t::IN_COMBAT_BUFF
            | t::IN_COMBAT_BUFF_SONG
            | t::AE_LIFETAP
            | t::LIFETAP
            | t::OUT_OF_COMBAT_BUFF_SONG
            | t::PET
            | t::PRE_COMBAT_BUFF
            | t::PRE_COMBAT_BUFF_SONG => self.bot_hp_ratio(bot),
            _ => self.bot_hp_ratio(tar),
        }
    }

    /// `Bot::DoResistCheck` (bot.cpp:10156): false when the target's resist, with the level difference and the
    /// spell's resist difficulty, is over the limit.
    pub fn bot_do_resist_check(
        &self,
        bot: u16,
        tar: u16,
        spell_id: u16,
        resist_limit: i32,
    ) -> bool {
        if spell_id == 0 {
            return false;
        }
        let (Some(spell), Some(target), Some(me)) = (
            self.spells.get(spell_id),
            self.spell_mob(tar),
            self.spell_mob(bot),
        ) else {
            return false;
        };
        let resist_difficulty = -i32::from(spell.formula.resist_difficulty);
        let diff = i32::from(target.level) - i32::from(me.level);
        let mut level_mod = diff * diff / 2;
        if diff < 0 {
            level_mod = -level_mod;
        }
        // RESIST_NONE 0, MAGIC 1, FIRE 2, COLD 3, POISON 4, DISEASE 5, CORRUPTION 6
        let target_resist = match spell.formula.resist_type {
            1 => target.mr,
            3 => target.cr,
            2 => target.fr,
            4 => target.pr,
            5 => target.dr,
            6 => target.corrup,
            _ => return true,
        };
        target_resist + level_mod - resist_difficulty <= resist_limit
    }

    /// `Bot::DoResistCheckBySpellType` (bot.cpp:10203): a type with no resist limit always passes.
    pub fn bot_do_resist_check_by_spell_type(
        &self,
        bot: u16,
        tar: u16,
        spell_id: u16,
        spell_type: u16,
    ) -> bool {
        if self.spells.get(spell_id).is_none() {
            return false;
        }
        let limit = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.type_setting(spell_type))
            .map_or(0, |s| s.resist_limit);
        if limit == 0 {
            return true;
        }
        self.bot_do_resist_check(bot, tar, spell_id, i32::from(limit))
    }

    /// `Bot::HasOrMayGetAggro` (botspellsai.cpp:7901 of bot.cpp): whether the bot has, or with this spell would get, the
    /// aggro of its target.
    pub fn bot_has_or_may_get_aggro(&mut self, bot: u16, sit_aggro: bool, spell_id: u16) -> bool {
        let Some(target) = self.entity.npcs.get(&bot).and_then(|n| n.combat.target) else {
            return false;
        };
        let (top, my_hate, top_hate) = {
            let Some(h) = self.entity.mob_ref(target).map(|m| &m.combat.hate) else {
                return false;
            };
            let Some(top) = h.target() else {
                return false;
            };
            (top, h.hate_of(bot), h.hate_of(top))
        };
        if top == bot {
            return true;
        }
        let mut my_hate = my_hate as u64;
        let top_hate = top_hate as u64;
        if sit_aggro && spell_id == 0 {
            // `my_hate *= (1 + (SittingAggroMod / 100))`: the integer division of the rule makes it 1 under 100
            my_hate *= 1 + (self.rules.i("Aggro:SittingAggroMod") as u64 / 100);
        }
        if spell_id != 0
            && let Some(spell) = self.spells.get(spell_id).cloned()
        {
            my_hate += self.check_aggro_amount(bot, &spell, target, false).max(0) as u64;
        }
        top_hate < 1
            || (my_hate > 0
                && my_hate * 100 / top_hate > self.rules.i("Bots:HasOrMayGetAggroThreshold") as u64)
    }
}

/// `Mob::GetArchetype` (the class switch; a GM class counts as its player class).
fn archetype(class: u8) -> Archetype {
    match if class >= 20 { class - 19 } else { class } {
        2 | 6 | 10..=14 => Archetype::Caster,
        1 | 7 | 9 | 16 => Archetype::Melee,
        _ => Archetype::Hybrid,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Archetype {
    Caster,
    Melee,
    Hybrid,
}

mod se {
    pub const CURRENT_HP: i32 = 0;
    pub const ATK: i32 = 2;
    pub const STR: i32 = 4;
    pub const ATTACK_SPEED: i32 = 11;
    pub const CURRENT_MANA: i32 = 15;
    pub const RUNE: i32 = 55;
    pub const ILLUSION: i32 = 58;
    pub const ABSORB_MAGIC_ATT: i32 = 78;
    pub const TELEPORT: i32 = 83;
    pub const SUCCOR: i32 = 88;
    pub const MANA_POOL: i32 = 97;
    pub const CASTING_LEVEL: i32 = 112;
    pub const REVERSE_DS: i32 = 121;
    pub const INCREASE_SPELL_HASTE: i32 = 127;
    pub const MANA_REGEN_V2: i32 = 417;
}
const ST_SELF: i32 = 6;
const ST_PET: i32 = 14;
const ST_SUMMONED_PET: i32 = 38;
const ST_TARGETS_TARGET: i32 = 46;

fn has(s: &SpellData, e: i32) -> bool {
    s.id >= 2 && s.formula.effect_id.contains(&e)
}

/// `IsLichSpell` (spdat.cpp:2792).
fn is_lich_spell(s: &SpellData) -> bool {
    let f = &s.formula;
    let at = |e| f.effect_id.iter().position(|&x| x == e);
    s.id >= 2
        && f.target_type == ST_SELF
        && matches!((at(se::CURRENT_MANA), at(se::CURRENT_HP)), (Some(m), Some(h))
            if f.base_value[m] > 0 && f.base_value[h] < 0)
        && f.buff_duration > 0
}

impl Server {
    /// `Bot::CanCastSpellType` (bot.cpp:9895): the spell-type specific vetoes of a spell on a target.
    pub fn bot_can_cast_spell_type(
        &self,
        bot: u16,
        spell_type: u16,
        spell_id: u16,
        tar: u16,
    ) -> bool {
        let Some(spell) = self.spells.get(spell_id).filter(|_| spell_id != 0) else {
            return false;
        };
        // a resurrection is cast at a corpse, which is no client and no NPC here: the switch has no case for it
        if matches!(spell_type, t::RESURRECT | t::SUMMON_CORPSE)
            && self.entity.corpses.contains_key(&tar)
        {
            return true;
        }
        let (Some(target), Some(b)) = (
            self.entity
                .npcs
                .get(&tar)
                .map(|n| (n.bot.as_deref(), n.pet.is_some()))
                .or_else(|| {
                    self.entity
                        .clients
                        .contains_key(&tar)
                        .then_some((None, false))
                }),
            self.entity.npcs.get(&bot),
        ) else {
            return false;
        };
        let Some(tm) = self.spell_mob(tar) else {
            return false;
        };
        let commanded = b.bot.as_deref().is_some_and(|x| x.spell_ai.commanded_spell);
        let f = &spell.formula;
        let owner = self.pet_owner_of(tar);
        let is_pet = owner.is_some();
        let count = (0..f.effect_id.len())
            .filter(|&i| !crate::quest_spell_preds::is_blank(spell, i))
            .count();
        // the archetype veto shared by the buff and the song types
        let archetype_veto = || {
            if commanded {
                return false;
            }
            match archetype(tm.class) {
                Archetype::Caster => {
                    (target
                        .0
                        .is_some_and(|tb| tm.level >= tb.base_settings.stop_melee_level)
                        && (has(spell, se::ATTACK_SPEED) || has(spell, se::REVERSE_DS)))
                        || (count == 1 && (has(spell, se::ATK) || has(spell, se::STR)))
                }
                Archetype::Melee => [
                    se::INCREASE_SPELL_HASTE,
                    se::MANA_POOL,
                    se::CASTING_LEVEL,
                    se::MANA_REGEN_V2,
                    se::CURRENT_MANA,
                ]
                .iter()
                .any(|&e| has(spell, e)),
                Archetype::Hybrid => false,
            }
        };
        match spell_type {
            t::BUFF
            | t::PET_BUFFS
            | t::PRE_COMBAT_BUFF
            | t::IN_COMBAT_BUFF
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
                if tar == bot && f.target_type == ST_TARGETS_TARGET {
                    return false;
                }
                if spell_type != t::TELEPORT
                    && spell_type != t::SUCCOR
                    && (has(spell, se::TELEPORT) || has(spell, se::SUCCOR))
                {
                    return false;
                }
                if is_pet
                    && !self.rules.b("Bots:CanCastIllusionsOnPets")
                    && has(spell, se::ILLUSION)
                {
                    return false;
                }
                if matches!(f.target_type, ST_PET | ST_SUMMONED_PET)
                    && (!is_pet
                        || (owner != Some(bot) && !self.rules.b("Bots:CanCastPetOnlyOnOthersPets")))
                {
                    return false;
                }
                if crate::quest_spell_preds::is_group(spell) && is_pet {
                    let affinity = |o: u16| {
                        self.spell_mob(o).is_some_and(|m| {
                            m.aabonuses.more.give_pet_group_target
                                || m.spellbonuses.more.give_pet_group_target
                                || m.itembonuses.more.give_pet_group_target
                        })
                    };
                    if owner.is_none_or(|o| self.rules.b("Bots:RequirePetAffinity") && !affinity(o))
                    {
                        return false;
                    }
                }
                if archetype_veto() {
                    return false;
                }
                if spell_type != t::IN_COMBAT_BUFF
                    && (has(spell, se::ABSORB_MAGIC_ATT) || has(spell, se::RUNE))
                    && self.entity.mob_ref(tar).is_some_and(|m| {
                        m.buffs.slots.iter().flatten().any(|bf| {
                            self.spells
                                .get(bf.row.spell_id)
                                .is_some_and(|s| is_lich_spell(s))
                        })
                    })
                {
                    return false;
                }
                true
            }
            t::PRE_COMBAT_BUFF_SONG | t::IN_COMBAT_BUFF_SONG | t::OUT_OF_COMBAT_BUFF_SONG => {
                !archetype_veto()
            }
            t::AE_LULL | t::LULL => {
                !(crate::spell_hate::is_harmony_spell(spell)
                    && !self.harmony_level_check(spell, tar))
            }
            _ => true,
        }
    }
}

/// `Bot::IsValidTargetType` (bot.cpp:10215): the body types a target type wants (any other target type takes all).
pub(crate) fn valid_target_type(target_type: i32, body: u8) -> bool {
    const ST_ANIMAL: i32 = 9;
    const ST_UNDEAD: i32 = 10;
    const ST_SUMMONED: i32 = 11;
    const ST_PLANT: i32 = 16;
    const ST_GIANT: i32 = 17;
    const ST_DRAGON: i32 = 18;
    match target_type {
        ST_UNDEAD => matches!(body, 3 | 8 | 12),
        ST_SUMMONED => matches!(body, 24 | 27 | 28),
        ST_ANIMAL => body == 21,
        ST_PLANT => body == 25,
        ST_GIANT => matches!(body, 4 | 9),
        ST_DRAGON => matches!(body, 26 | 30),
        _ => true,
    }
}

impl Server {
    /// `Bot::CastChecks` (bot.cpp:9576): every check a bot's spell passes before it is cast. `tar` may be swapped for
    /// the bot itself (a self spell) when `prechecks`.
    pub fn bot_cast_checks(
        &mut self,
        bot: u16,
        spell_id: u16,
        tar: Option<u16>,
        spell_type: u16,
        prechecks: bool,
        ae_check: bool,
    ) -> bool {
        const ST_SELF: i32 = 6;
        const SE_SUMMON_CORPSE: i32 = 91;
        const SE_LEVITATE: i32 = 57;
        const SE_SACRIFICE: i32 = 95;
        const MAGIC_IMMUNITY: usize = 20;
        const CASTING_FROM_RANGE_IMMUNITY: usize = 26;
        let mut tar = tar;
        if prechecks {
            let Some(t) = tar.filter(|&t| !self.bot_mob_is_dead(t)) else {
                return false;
            };
            tar = Some(t);
            if let Some(spell) = self.spells.get(spell_id)
                && spell.formula.target_type == ST_SELF
                && t != bot
                && (!has(spell, SE_SUMMON_CORPSE)
                    || !self.rules.b("Bots:AllowCommandedSummonCorpse"))
            {
                tar = Some(bot);
            }
            if !self.bot_precast_checks(bot, tar.unwrap_or(bot), spell_type) {
                return false;
            }
        }
        let Some(spell) = self.spells.get(spell_id).cloned() else {
            return false;
        };
        let now = crate::timer::current_time64();
        let (incapacitated, stunned, mezzed, aura, engaged, taunting, pos) = {
            let Some(n) = self.entity.npcs.get(&bot) else {
                return false;
            };
            let b = &n.mob.buffs;
            (
                b.feared || n.ai.is_feared() || b.silenced || b.amnesiac,
                n.combat.stun.is_active(),
                b.mezzed,
                b.divine_aura,
                n.is_engaged(),
                n.taunting,
                n.position,
            )
        };
        if incapacitated {
            return false;
        }
        if (stunned || mezzed || aura) && !spell.cast_not_standing {
            return false;
        }
        let beneficial = spell.is_beneficial();
        let Some(z) = self.zone.as_ref() else {
            return false;
        };
        if !beneficial && !z.can_combat {
            return false;
        }
        let timer_id = spell.extra.ints.endur_timer_index as u32;
        if !self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| {
                b.spell_ai
                    .timers
                    .check_spell_recast_timer(spell_id, timer_id, now)
            })
        {
            return false;
        }
        let mana_exempt = self.rules.b("Bots:FinishBuffing") && !engaged && t::is_buff(spell_type);
        if !self.bot_has_enough_mana(bot, spell_id) && !mana_exempt {
            return false;
        }
        let Some(z) = self.zone.as_ref() else {
            return false;
        };
        if crate::blocked_spells::is_spell_blocked(
            &z.blocked_spells,
            u32::from(spell_id),
            [pos[0], pos[1], pos[2]],
        ) {
            return false;
        }
        if spell.caster_requirement != 0
            && !self.pass_cast_restriction(bot, spell.caster_requirement)
        {
            return false;
        }
        // `can_cast_in_combat` is the column `InCombat`, `can_cast_out_of_combat` is `OutofCombat`
        let (in_combat, out_of_combat) = (
            spell.extra.ints.in_combat != 0,
            spell.extra.ints.out_of_combat != 0,
        );
        if !in_combat && out_of_combat {
            if beneficial && engaged {
                return false;
            }
        } else if in_combat && !out_of_combat && beneficial && !engaged {
            return false;
        }
        if !self.rules.f().is_discipline(spell.id, &spell.formula) {
            let chance = self.focus_effect(bot, crate::spell_mods::FocusKind::Mute, &spell);
            if chance != 0 && self.roll_percent(i64::from(chance)) {
                return false;
            }
        }
        let Some(z) = self.zone.as_ref() else {
            return false;
        };
        if !z.can_levitate && has(&spell, SE_LEVITATE) {
            return false;
        }
        let hour = z
            .zone_time
            .get_current_eq_time_of_day(crate::unix_now())
            .map_or(0, |t| u32::from(t.hour));
        // EQTime::IsDayTime is `hour >= 5 || hour < 19`: true at every hour, so a day only spell is never refused
        // (kept); IsNightTime is `hour >= 19 || hour < 5`
        if spell.extra.ints.time_of_day == 2 && (5..19).contains(&hour) {
            return false;
        }
        if spell.extra.ints.zone_type == 1 && !z.can_castoutdoor {
            return false;
        }
        if t::requires_target(spell_type) && !self.bot_target_validation(bot, tar) {
            return false;
        }
        let Some(tar) = tar else {
            return false;
        };
        if spell.formula.target_type == ST_SELF
            && tar != bot
            && !(spell_type == t::SUMMON_CORPSE && self.rules.b("Bots:AllowCommandedSummonCorpse"))
        {
            return false;
        }
        if tar == bot && has(&spell, SE_SACRIFICE) {
            return false;
        }
        if self.has_ability(tar, MAGIC_IMMUNITY) {
            return false;
        }
        if self.has_ability(tar, CASTING_FROM_RANGE_IMMUNITY) && !self.in_combat_range_of(bot, tar)
        {
            return false;
        }
        if self.bot_is_immune_to_bot_spell(tar, spell_id, bot) {
            return false;
        }
        if !self.check_spell_level_restriction(tar, bot, &spell) {
            return false;
        }
        if beneficial && self.is_blocked_buff(tar, spell_id) {
            return false;
        }
        if !self.bot_can_cast_spell_type(bot, spell_type, spell_id, tar) {
            return false;
        }
        let body = self.entity.mob_ref(tar).map_or(0, |m| m.bodytype);
        if !valid_target_type(spell.formula.target_type, body) {
            return false;
        }
        let (me, other) = (self.spell_mob(bot), self.spell_mob(tar));
        let duration = match (&me, &other) {
            (Some(c), Some(x)) => self.rules.f().calc_buff_duration(
                &self.rules.formula,
                spell.id,
                &spell.formula,
                c,
                x,
                0,
            ),
            _ => 0,
        };
        let level = me.as_ref().map_or(0, |m| m.level);
        if (t::requires_stack_check(spell_type) || duration != 0)
            && !self.can_buff_stack(tar, &spell, level, true)
        {
            return false;
        }
        if beneficial
            && duration != 0
            && other.as_ref().is_some_and(|m| {
                self.entity.mob_ref(tar).is_some_and(|x| {
                    // GetCurrentBuffSlots: NPC's (bots, mercs and pets too) is the rule, only a client's is computed
                    let full = if m.is_npc || m.is_bot {
                        crate::buffs::NpcSlots::of(&self.rules).buff
                    } else {
                        crate::buffs::current_buff_slots(m)
                    };
                    x.buffs.slots.iter().flatten().count() >= full
                })
            })
        {
            return false;
        }
        if !ae_check && !self.bot_is_valid_spell_range(bot, spell_id, tar) {
            return false;
        }
        let (commanded, aggro_check) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or((false, false), |b| {
                (
                    b.spell_ai.commanded_spell,
                    b.spell_ai
                        .type_setting(spell_type)
                        .is_some_and(|s| s.aggro_check),
                )
            });
        if commanded || spell_type == u16::MAX {
            return true;
        }
        let sitting = self
            .entity
            .npcs
            .get(&bot)
            .is_some_and(|n| n.appearance == 1);
        let fleeing = self.is_feared(tar);
        if !taunting
            && aggro_check
            && self.bot_has_or_may_get_aggro(bot, sitting, spell_id)
            && !fleeing
        {
            return false;
        }
        if !self.bot_do_resist_check_by_spell_type(bot, tar, spell_id, spell_type) {
            return false;
        }
        let (any_heal, cure, hot, group_hot) = self.with_spell_ctx(|c| {
            use crate::quest_spell_preds::spell_pred;
            let p = |n: &str| {
                matches!(
                    spell_pred(&spell, c, n, 0),
                    Some(eq_quest_lua::ItemVal::Bool(true))
                )
            };
            (
                crate::bot::spells::spdat::is_any_heal(&spell, c),
                p("is_cure_spell"),
                p("is_heal_over_time_spell"),
                p("is_group_heal_over_time_spell"),
            )
        });
        !(spell.formula.target_type != ST_SELF
            && beneficial
            && !any_heal
            && !cure
            && !hot
            && !group_hot
            && self.bot_is_target_already_receiving_spell(bot, tar, spell_id))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::spell_effects::tests::spell;

    /// A zone with a client, an NPC and a bot (a level 20 warrior at the client's position) for the bot spell tests:
    /// (server, bot entity id, npc entity id).
    pub(crate) async fn world() -> (Server, u16, u16, u16) {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 42,
            spells_id: 3001,
            name: "Warbot".into(),
            class_: 1,
            race: 2,
            level: 20,
            hp: 500,
            mana: 100,
            ..Default::default()
        };
        let n = crate::bot::spawn::bot_from_data(&row, None);
        let bot = s.bot_spawn(n, owner).await.unwrap();
        (s, bot, npc, owner)
    }

    /// bot.cpp:3249, 10111: a dead or missing target fails validation; the spell's mana cost is checked.
    #[tokio::test]
    async fn target_validation_and_mana() {
        let (mut s, bot, npc, _) = world().await;
        assert!(s.bot_target_validation(bot, Some(npc)));
        assert!(!s.bot_target_validation(bot, None));
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = -1;
        assert!(!s.bot_target_validation(bot, Some(npc)));
        let mut sp = spell(900, 0, -20, 0, true);
        sp.formula.mana = 50;
        s.spells.insert_for_test(sp);
        s.entity.mob_mut(bot).unwrap().mana = 49;
        assert!(!s.bot_has_enough_mana(bot, 900));
        s.entity.mob_mut(bot).unwrap().mana = 50;
        assert!(s.bot_has_enough_mana(bot, 900));
        assert!(!s.bot_has_enough_mana(bot, 901), "not a spell");
    }

    /// bot.cpp:12860: escape, buff and lifetap types read the bot's own hit points, others the target's.
    #[tokio::test]
    async fn hp_ratio_by_spell_type() {
        let (mut s, bot, npc, _) = world().await;
        {
            let b = s.entity.npcs.get_mut(&bot).unwrap();
            b.current_hp = 25;
            b.max_hp = 100;
        }
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 80;
        n.max_hp = 100;
        assert_eq!(s.bot_hp_ratio(bot), 25);
        assert_eq!(s.bot_hp_ratio(npc), 80);
        assert_eq!(s.bot_hp_ratio_for_spell_type(bot, t::LIFETAP, npc), 25);
        assert_eq!(
            s.bot_hp_ratio_for_spell_type(bot, t::NUKE, npc),
            s.bot_hp_ratio(npc)
        );
    }

    /// bot.cpp:10156-10210: the target's resist plus the level difference and the spell's difficulty against the
    /// limit; a type with no limit passes; no resist type passes.
    #[tokio::test]
    async fn resist_checks() {
        let (mut s, bot, npc, _) = world().await;
        let mut sp = spell(902, 0, -20, 0, true);
        sp.formula.resist_type = 1; // magic
        sp.formula.resist_difficulty = 0;
        s.spells.insert_for_test(sp);
        s.entity.npcs.get_mut(&npc).unwrap().mob.buffs.stats.mr = 170;
        // the fixture's NPC is level 10 against the bot's 20: a level mod of -(10 * 10 / 2) = -50 on mr 170, so 120
        // with difficulty 0: over a limit of 100, under 150
        assert!(!s.bot_do_resist_check(bot, npc, 902, 100));
        assert!(s.bot_do_resist_check(bot, npc, 902, 150));
        // the type's limit (the default for a nuke is Bots:SpellResistLimit), and 0 means no check
        let limit = s.rules.i("Bots:SpellResistLimit");
        assert_eq!(
            s.bot_do_resist_check_by_spell_type(bot, npc, 902, t::NUKE),
            120 <= limit
        );
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .spell_ai
            .set_type_setting(
                crate::bot::spells::settings::category::SPELL_TYPE_RESIST_LIMIT,
                t::NUKE,
                0,
            );
        assert!(s.bot_do_resist_check_by_spell_type(bot, npc, 902, t::NUKE));
    }

    /// bot.cpp:9895-10090: a melee target gets no mana buff unless the cast is commanded; a teleport spell is only
    /// for the teleport types.
    #[tokio::test]
    async fn can_cast_spell_type() {
        let (mut s, bot, npc, _) = world().await;
        let mut mana = spell(910, 0, -20, 0, true);
        mana.formula.effect_id[0] = se::CURRENT_MANA;
        mana.formula.base_value[0] = 10;
        s.spells.insert_for_test(mana);
        let mut tele = spell(911, 0, -20, 0, true);
        tele.formula.effect_id[0] = se::TELEPORT;
        tele.formula.base_value[0] = 10;
        s.spells.insert_for_test(tele);
        assert!(!s.bot_can_cast_spell_type(bot, t::BUFF, 910, bot));
        assert!(s.bot_can_cast_spell_type(bot, t::NUKE, 910, npc));
        assert!(!s.bot_can_cast_spell_type(bot, t::BUFF, 911, bot));
        assert!(s.bot_can_cast_spell_type(bot, t::TELEPORT, 911, bot));
        assert!(!s.bot_can_cast_spell_type(bot, t::BUFF, 0, bot));
        let b = s
            .entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap();
        b.spell_ai.commanded_spell = true;
        assert!(s.bot_can_cast_spell_type(bot, t::BUFF, 910, bot));
    }

    /// bot.cpp:9576-9893: a nuke at an NPC passes; no mana, a silenced bot, a dead target and a target out of range
    /// each stop it.
    #[tokio::test]
    async fn cast_checks() {
        let (mut s, bot, npc, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        let mut sp = spell(931, 0, -20, 0, true);
        sp.range = 1000.0;
        sp.formula.mana = 10;
        s.spells.insert_for_test(sp.clone());
        assert!(s.bot_cast_checks(bot, 931, Some(npc), t::NUKE, false, false));
        assert!(s.bot_cast_checks(bot, 931, Some(npc), u16::MAX, false, true));
        assert!(!s.bot_cast_checks(bot, 931, None, t::NUKE, false, false));
        sp.id = 932;
        sp.formula.mana = 1000;
        s.spells.insert_for_test(sp);
        assert!(!s.bot_cast_checks(bot, 932, Some(npc), t::NUKE, false, false));
        s.entity.npcs.get_mut(&bot).unwrap().mob.buffs.silenced = true;
        assert!(!s.bot_cast_checks(bot, 931, Some(npc), t::NUKE, false, false));
        s.entity.npcs.get_mut(&bot).unwrap().mob.buffs.silenced = false;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = -1;
        assert!(!s.bot_cast_checks(bot, 931, Some(npc), t::NUKE, true, false));
    }

    /// bot.h:326: a bot is not an NPC for the formulas (`IsNPC()` false, `IsBot()` true), and its buffs use
    /// `Bot::GetMaxTotalSlots` (all of `TOTAL_BUFFS`), so a first buff finds room on a bot with no buffs yet.
    #[tokio::test]
    async fn a_bot_is_not_an_npc_and_has_room_for_buffs() {
        let (mut s, bot, npc, _) = world().await;
        let m = s.spell_mob(bot).unwrap();
        assert!(m.is_bot && !m.is_npc);
        assert!(s.spell_mob(npc).unwrap().is_npc);
        s.entity.npcs.get_mut(&bot).unwrap().mob.buffs.slots.clear();
        let sp = spell(8001, 0, 1, 10, false);
        assert!(s.can_buff_stack(bot, &sp, 10, true));
    }

    /// bot.cpp:9847: a bot target is full at `NPC::GetCurrentBuffSlots` (`Spells:MaxBuffSlotsNPC`, 60), not at the
    /// client formula. Before, a bot with 15 buffs got no more beneficial spells from bots.
    #[tokio::test]
    async fn a_bot_target_has_the_npc_buff_slots() {
        let (mut s, bot, _, _) = world().await;
        s.zone.as_mut().unwrap().can_combat = true;
        crate::timer::set_for_test(11_000);
        s.entity.mob_mut(bot).unwrap().mana = 100;
        let mut sp = spell(933, 0, 10, 10, false);
        sp.range = 1000.0;
        sp.formula.target_type = 6;
        sp.formula.good_effect = 1;
        s.spells.insert_for_test(sp);
        let other = crate::buffs::Buff {
            row: Default::default(),
            caster: bot,
        };
        let slots = &mut s.entity.npcs.get_mut(&bot).unwrap().mob.buffs.slots;
        *slots = vec![Some(other.clone()); 20];
        assert!(s.bot_cast_checks(bot, 933, Some(bot), u16::MAX, false, true));
        let slots = &mut s.entity.npcs.get_mut(&bot).unwrap().mob.buffs.slots;
        *slots = vec![Some(other); 60];
        assert!(!s.bot_cast_checks(bot, 933, Some(bot), u16::MAX, false, true));
    }
}
