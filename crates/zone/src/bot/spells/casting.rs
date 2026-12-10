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
            return c.combat.dead || c.combat_hp() < 0;
        }
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == crate::npc::EA_DEAD || n.current_hp < 0)
    }

    /// `Mob::GetHPRatio`: whole percent of the maximum, 0 for a mob without maximum or below 0 hit points.
    fn bot_hp_ratio(&self, id: u16) -> u8 {
        self.spell_mob(id).map_or(0, |m| {
            if m.max_hp == 0 || m.current_hp < 0 {
                0
            } else {
                (m.current_hp as f32 * 100.0 / m.max_hp as f32) as u8
            }
        })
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
            .filter(|&i| !crate::quest_spell_preds::is_blank(&spell, i))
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
                        && (has(&spell, se::ATTACK_SPEED) || has(&spell, se::REVERSE_DS)))
                        || (count == 1 && (has(&spell, se::ATK) || has(&spell, se::STR)))
                }
                Archetype::Melee => [
                    se::INCREASE_SPELL_HASTE,
                    se::MANA_POOL,
                    se::CASTING_LEVEL,
                    se::MANA_REGEN_V2,
                    se::CURRENT_MANA,
                ]
                .iter()
                .any(|&e| has(&spell, e)),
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
                    && (has(&spell, se::TELEPORT) || has(&spell, se::SUCCOR))
                {
                    return false;
                }
                if is_pet
                    && !self.rules.b("Bots:CanCastIllusionsOnPets")
                    && has(&spell, se::ILLUSION)
                {
                    return false;
                }
                if matches!(f.target_type, ST_PET | ST_SUMMONED_PET)
                    && (!is_pet
                        || (owner != Some(bot) && !self.rules.b("Bots:CanCastPetOnlyOnOthersPets")))
                {
                    return false;
                }
                if crate::quest_spell_preds::is_group(&spell) && is_pet {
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
                    && (has(&spell, se::ABSORB_MAGIC_ATT) || has(&spell, se::RUNE))
                    && self.entity.mob_ref(tar).is_some_and(|m| {
                        m.buffs.slots.iter().flatten().any(|bf| {
                            self.spells
                                .get(bf.row.spell_id)
                                .is_some_and(|s| is_lich_spell(&s))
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
                !(crate::spell_hate::is_harmony_spell(&spell)
                    && !self.harmony_level_check(&spell, tar))
            }
            _ => true,
        }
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
            b.mob.max_hp = 100;
        }
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 80;
        n.mob.max_hp = 100;
        assert_eq!(
            s.bot_hp_ratio_for_spell_type(bot, t::LIFETAP, npc),
            s.bot_hp_ratio(bot)
        );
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
}
