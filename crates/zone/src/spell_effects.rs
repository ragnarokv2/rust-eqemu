//! Ordinary spell application, buff bonuses, and six-second spell ticks.

/// DISC_UNHOLY_AURA and the Improved Lay on Hands AA (aaImprovedLayOnHands)
const DISC_UNHOLY_AURA: u16 = 4520;
const AA_IMPROVED_LAY_ON_HANDS: i32 = 189;

use eq_db_repos::tables::character_buffs::CharacterBuffs;
use eq_formulas::{
    Mob, StatBonuses,
    rng::EqRandom,
    spells::{EffectArgs, ResistOptions, se},
};
use eq_rof2::{
    ops::*,
    pod,
    structs::emu::{Action_Struct, Stun_Struct},
};

use crate::Server;

const SPELL_MANA_BURN: u16 = 2751;
const SPELL_LIFE_BURN: u16 = 2755;
const SE_TOTAL_HP: i32 = 69;
const SE_MAX_HP_CHANGE: i32 = 214;
const SE_CURRENT_HP_ONCE: i32 = 79;
use crate::buffs::Buff;
use crate::combat::{FormulaRandom, mob_health};
use crate::spell_data::SpellData;

/// The effect ids with a `case` in `Mob::SpellEffect` (spell_effects.cpp:44-3421, taken from the 1d9cb5c source): any
/// other effect falls to its `default`, which tells the target "Unknown spell effect N in spell X (id Y)" (:3427).
const SPELL_EFFECT_CASES: [i32; 430] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
    28, 29, 30, 31, 32, 33, 35, 36, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 52, 53, 54, 55,
    56, 57, 58, 59, 61, 63, 64, 65, 66, 67, 68, 69, 71, 73, 74, 75, 76, 77, 78, 79, 81, 82, 83, 84,
    85, 86, 87, 88, 89, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 108,
    109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127,
    128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 145, 147,
    148, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 166,
    168, 169, 170, 171, 172, 173, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186,
    187, 188, 189, 190, 191, 192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205,
    206, 207, 209, 210, 211, 212, 213, 214, 215, 216, 217, 218, 219, 220, 222, 223, 224, 225, 227,
    231, 232, 233, 235, 237, 242, 243, 244, 249, 250, 251, 252, 253, 258, 259, 260, 261, 262, 265,
    266, 269, 270, 271, 272, 273, 274, 275, 276, 277, 278, 279, 280, 282, 283, 286, 287, 289, 290,
    291, 292, 293, 294, 296, 297, 298, 299, 300, 301, 302, 303, 305, 306, 309, 310, 311, 312, 313,
    314, 315, 316, 319, 320, 321, 322, 323, 324, 328, 329, 330, 331, 332, 333, 334, 335, 337, 338,
    339, 340, 342, 343, 344, 345, 346, 347, 348, 349, 350, 351, 357, 358, 360, 361, 364, 365, 367,
    369, 370, 371, 373, 374, 375, 377, 378, 379, 380, 382, 383, 384, 385, 386, 387, 388, 389, 390,
    391, 392, 393, 394, 395, 396, 397, 398, 399, 400, 401, 402, 403, 406, 407, 408, 409, 410, 411,
    412, 413, 414, 415, 416, 417, 418, 419, 420, 421, 423, 424, 427, 428, 429, 434, 435, 439, 440,
    441, 442, 443, 446, 447, 448, 449, 450, 451, 452, 455, 458, 459, 461, 462, 463, 467, 468, 469,
    470, 471, 472, 473, 474, 475, 476, 477, 478, 479, 480, 481, 482, 483, 484, 485, 486, 489, 490,
    491, 492, 493, 494, 495, 496, 498, 499, 500, 501, 502, 503, 504, 505, 506, 507, 508, 509, 510,
    511, 512, 515, 516, 518, 521, 522, 523, 524, 525, 526,
];

const ROOT: i32 = 99;
const STUN: i32 = 21;
const INTERRUPT_CASTING: i32 = 343;
const PET_SHIELD: i32 = 210;
const HEAL_OVER_TIME: i32 = 100;
/// `SpecialAbility::SlowImmunity`
const SLOW_IMMUNITY: usize = 12;

impl Server {
    /// `IsHarmTouchSpell(spell_id) && caster->IsClient() && caster->FindBuff(DISC_UNHOLY_AURA)` of ResistSpell
    /// (the formula tests the client part): whether the caster mob carries the aura
    pub(crate) fn has_unholy_aura(&self, caster: u16, spell_id: u16) -> bool {
        crate::spell_crit::is_harm_touch(spell_id)
            && self.entity.mob_ref(caster).is_some_and(|m| {
                m.buffs
                    .slots
                    .iter()
                    .flatten()
                    .any(|b| b.row.spell_id == DISC_UNHOLY_AURA)
            })
    }

    pub(crate) fn recalculate_buffs(&mut self, id: u16) {
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let Some(buffs) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
            return;
        };
        let mut bonus = StatBonuses::default();
        let bonus_mob = {
            let n = self.entity.npcs.get(&id);
            crate::spell_bonuses::BonusMob {
                slow_mitigation: n.map_or(0, |n| n.npc_type.combat.slow_mitigation),
                slow_immune: n.is_some_and(|n| {
                    crate::combat_data::ability(&n.npc_type.special_abilities, SLOW_IMMUNITY).0 != 0
                }),
                level: i32::from(mob.level),
            }
        };
        let mut mana_regen = 0i64;
        let mut rooted = false;
        // Mob::IsAffectedByBuffByGlobalGroup(GlobalGroup::Lich)
        let mut lich = false;
        let mut flags = [false; 6];
        // spellbonuses.movementspeed: SE 3 of every buff adds up (a slow of -35 and a +48 run buff leave +13);
        // with Spells:SnareOverridesSpeedBonuses a negative SE 272 (CastingLevel2) replaces what the buffs
        // before it added
        let mut speed = 0i32;
        // SE_AlterNPCLevel: the NPC's new level (and the bonus that won), see the walk below
        let mut alter_level: Option<u8> = None;
        let mut alter_bonus = 0i32;
        let (npc_level, npc_orig_level) = self
            .entity
            .npcs
            .get(&id)
            .map_or((0, 0), |n| (n.level, n.npc_type.level));
        let snare_overrides = self.rules.b("Spells:SnareOverridesSpeedBonuses");
        // Combat:AllowRaidTargetBlind: a raid target takes no IsBlind bonus (the blind effect itself still lands)
        let blinds = self.rules.b("Combat:AllowRaidTargetBlind")
            || !self
                .entity
                .npcs
                .get(&id)
                .is_some_and(|n| n.npc_type.raid_target);
        let casters = self.buff_casters(id);
        if let Some(z) = self.zone.as_mut() {
            let mut rng = FormulaRandom(z.spawns.random.as_mut());
            for (slot, buff) in buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, b)| b.as_ref().map(|b| (i, b)))
            {
                let Some(entry) = self.spells.get(buff.row.spell_id) else {
                    continue;
                };
                lich |= entry.spell_category == 46;
                // Mesmerize(), Silence(true), Amnesia(true), SetInvul(true) of Divine Aura
                for &effect in &entry.formula.effect_id {
                    match effect {
                        31 => flags[0] = true,
                        96 => flags[1] = true,
                        191 => flags[2] = true,
                        40 => flags[3] = true,
                        23 => flags[4] = true,
                        20 => {
                            flags[5] = true;
                            bonus.more.is_blind |= blinds;
                        }
                        _ => {}
                    }
                }
                for (i, &effect) in entry.formula.effect_id.iter().enumerate() {
                    if !matches!(effect, ROOT | 3 | 15 | 417 | 272 | 107)
                        && !crate::spell_bonuses::handles(effect)
                    {
                        continue;
                    }
                    let amount = crate::buffs::bonus_value(
                        self.rules.f(),
                        &self.rules.formula,
                        &mob,
                        entry.id,
                        &entry.formula,
                        i,
                        buff,
                        None,
                        &casters,
                        &mut rng,
                    );
                    match effect {
                        ROOT => rooted = true,
                        3 => {
                            speed = speed.wrapping_add(
                                amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                            );
                        }
                        107 => {
                            let v = amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                            let better = alter_bonus == 0
                                || (v < 0 && alter_bonus > v)
                                || (v > 0 && alter_bonus < v);
                            if npc_orig_level != 0 && better {
                                let level = (i32::from(npc_orig_level) + v).clamp(1, 255) as u8;
                                if alter_level.unwrap_or(npc_level) != level {
                                    alter_bonus = v;
                                    alter_level = Some(level);
                                }
                            }
                        }
                        272 => {
                            bonus.more.effective_casting_level =
                                bonus.more.effective_casting_level.saturating_add(
                                    amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                                );
                            if snare_overrides && amount < 0 {
                                speed = amount.max(i64::from(i32::MIN)) as i32;
                            }
                        }
                        15 | 417 => mana_regen = mana_regen.saturating_add(amount),
                        _ => crate::spell_bonuses::apply_spell_bonus(
                            &mut bonus,
                            &bonus_mob,
                            &crate::spell_bonuses::Fx {
                                id: effect,
                                value: amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                                    as i32,
                                limit: entry.limit_value[i],
                                base: entry.formula.base_value[i],
                                max: entry.formula.max_value[i],
                                spell: entry.id,
                                slot: slot as i32,
                                additive: false,
                            },
                        ),
                    }
                }
            }
        }
        // NPC::ApplyAISpellEffects: Mob::ApplySpellsBonuses leaves its loop before the switch for an
        // `npc_spells_effects` row, so only SE_FcSpellVulnerability (limit: resist type, 255 all) takes hold
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            for &(effect, base, limit, _) in &n.spell_effects {
                let resist = match limit as u8 {
                    r @ 0..=9 => usize::from(r),
                    255 => 10,
                    _ => continue,
                };
                if effect == 296 {
                    n.mob.vulnerability_mod[resist] = base as i16;
                }
            }
        }
        // SE_NegateSpellEffect: a buff clears what the carried effect it names put into the spell bonuses
        if bonus.negate_effects
            && let Some(m) = self.entity.mob_ref(id)
        {
            let negations: Vec<(i32, i32)> = m
                .buffs
                .slots
                .iter()
                .flatten()
                .filter_map(|b| self.spells.get(b.row.spell_id))
                .flat_map(|e| {
                    (0..e.formula.effect_id.len())
                        .filter(|&i| e.formula.effect_id[i] == 382)
                        .map(|i| (e.formula.base_value[i], e.limit_value[i]))
                        .collect::<Vec<_>>()
                })
                .collect();
            for (kind, spa) in negations {
                if !crate::spell_bonuses::negates_spell_bonuses(kind) {
                    continue;
                }
                crate::spell_bonuses::negate_spell_bonus(&mut bonus, spa);
                match spa {
                    15 | 417 => mana_regen = 0,
                    3 => speed = 0,
                    20 => {
                        flags[5] = false;
                        bonus.more.is_blind = false;
                    }
                    23 => flags[4] = false,
                    40 => flags[3] = false,
                    _ => {}
                }
            }
        }
        let Some(buffs) = self.buffs_mut(id) else {
            return;
        };
        let was_mezzed = buffs.mezzed;
        buffs.stats = bonus;
        // CalcBonuses -> CalcMaxMana
        self.npc_refresh_max_mana(id);
        let Some(buffs) = self.buffs_mut(id) else {
            return;
        };
        buffs.mana_regen = mana_regen;
        buffs.rooted = rooted;
        buffs.lich = lich;
        [
            buffs.mezzed,
            buffs.silenced,
            buffs.amnesiac,
            buffs.divine_aura,
            buffs.feared,
            buffs.blind,
        ] = flags;
        buffs.speed = speed;
        let woke = was_mezzed && !buffs.mezzed;
        if let Some(level) = alter_level
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.level = level;
        }
        if rooted && let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
        if self.entity.npcs.get(&id).is_some_and(|n| n.merc.is_some()) {
            // Mob::CalcBonuses of a merc: Merc::CalcBonuses and its CalcMaxHP / CalcMaxMana / CalcMaxEndurance
            self.merc_calc_vitals(id);
        } else if self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some()) {
            // Mob::CalcBonuses of a bot: Bot::CalcBonuses and its CalcMaxHP / CalcMaxMana / CalcMaxEndurance
            self.bot_calc_vitals(id);
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            npc_calc_max_hp(n);
            self.refresh_npc_attack_timers(id);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.mob.buffs.fill_profile(&mut c.pp);
            // Mob::CalcBonuses on a buff change: the stats and the maximums follow at once (not at the next tic),
            // and the items are summed again (eaten food leaves its bonus here)
            c.calc_bonuses(&self.combat_data, &self.rules);
            // ... and so does `SetAttackTimer`: haste or a slow landing or fading changes the swing time
            self.refresh_client_attack_timers(id);
        }
        self.calc_invisible_levels(id);
        // BuffFadeBySlot SE_Mez: the Standing animation unfreezes the mob
        if woke {
            self.send_appearance(id, 14, 100, true);
        }
    }

    /// `Mob::SpellOnTarget`: `spell` lands on exactly `target` (no target list, no mana, no cast
    /// time); false when the spell, caster or target is unknown.
    pub async fn spell_on_target(&mut self, caster: u16, target: u16, spell: u16) -> bool {
        let Some(entry) = self.spells.get(spell).cloned() else {
            return false;
        };
        let Some(m) = self.spell_mob_for(caster, &entry) else {
            return false;
        };
        if self.entity.mob_ref(target).is_none() {
            return false;
        }
        self.land_spell(caster, target, &m, &entry).await;
        true
    }

    pub(crate) async fn land_spell(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
    ) -> bool {
        Box::pin(self.land_spell_with(caster, target, m, entry, None)).await
    }

    /// SpellOnTarget's "prevent double invising": not for the pulse of the caster's own bard song; the target hears
    /// ALREADY_INVIS (423) with the caster's name.
    pub(crate) fn double_invis_refused(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
    ) -> bool {
        let song = self
            .entity
            .clients
            .get(&caster)
            .and_then(|c| c.casting.song.as_ref())
            // Mob::IsActiveBardSong: the caster's pulsing song is this spell
            .is_some_and(|s| s.spell.id == entry.id);
        if song {
            return false;
        }
        let ids = &entry.formula.effect_id;
        let Some(m) = self.entity.mob_ref(target) else {
            return false;
        };
        // SE_Invisibility 12, SE_InvisVsUndead 28, SE_InvisVsAnimals 29
        let already = (ids.contains(&12) && m.invisible != 0)
            || (ids.contains(&28) && m.invisible_undead != 0)
            || (ids.contains(&29) && m.invisible_animals != 0);
        if already {
            let name = self.clean_name(caster);
            if let Some(c) = self.entity.clients.get_mut(&target) {
                // Chat::SpellFailure (289), ALREADY_INVIS
                c.message_string_args(289, 423, &[&name]);
            }
        }
        already
    }

    /// SpellOnTarget's "actual cast action" (zone/spells.cpp:3957-4021): "we do this first, that way we get the
    /// particles even if the spell doesn't land": the caster, the target and those near the target get the action
    /// (effect_flag 0) before the checks that can end the landing (the target's level for a buff, a blocked buff,
    /// invulnerability, double invisibility, resists...).
    pub(crate) fn send_spell_action(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        imod: u32,
    ) {
        let Some(from) = self.combat_body(caster) else {
            return;
        };
        let mut action: Action_Struct = pod::zeroed();
        action.target = target;
        action.source = caster;
        action.level = u16::from(m.level);
        action.instrument_mod = imod as _;
        action.hit_heading = from.pos[3];
        action.force = entry.push_back;
        action.hit_pitch = entry.push_up;
        action.r#type = 0xe7;
        action.spell = entry.id;
        action.spell_level = m.level;
        action.effect_flag = 0; // the success flag goes out with the second action
        // the clients near the target (spells.cpp:4013 `QueueCloseClients(spelltar, ...)`): a corpse has no list of
        // close mobs (only clients, NPCs and bots are scanned, entity.cpp:2902), so nobody but the caster sees the
        // action of a spell cast at one
        let area = self.combat_body(target).unwrap_or(from);
        let near_target = !self.entity.corpses.contains_key(&target);
        let squared_range = (self.rules.i("Range:SpellMessages") as f32).powi(2);
        let packet = pod::bytes(&action);
        for c in self.entity.clients.values_mut() {
            let distance: f32 = c.position[..3]
                .iter()
                .zip(area.pos[..3].iter())
                .map(|(x, y)| (x - y).powi(2))
                .sum();
            if c.id == caster || c.id == target || (near_target && distance < squared_range) {
                c.queue_connected(OP_Action, packet.to_vec());
            }
        }
    }

    /// SpellOnTarget with the resist adjustment an NPC spell list entry carries: its result, false for a spell that did not land
    /// (an immunity, a refusal, a resist, a buff that did not stack), true for one that did and for a blocked buff.
    pub(crate) async fn land_spell_with(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        resist_adjust: Option<i32>,
    ) -> bool {
        // (the future of `land_spell_full` is some 140 KiB: built in `heap`'s frame, not in this poll frame, which is on the stack
        // of every spell)
        crate::client_packet::heap(|| {
            self.land_spell_full(caster, target, m, entry, resist_adjust, 0)
        })
        .await
    }

    /// `SpellOnTarget` with its `reflect_effectiveness`: not 0 for a spell the target of a first landing
    /// sent back (the damage is then the reflected damage and the spell cannot be reflected again).
    pub(crate) async fn land_spell_full(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        resist_adjust: Option<i32>,
        reflect_effectiveness: i32,
    ) -> bool {
        if self.bot_spell_on_target_refused(caster, target, entry) {
            return false;
        }
        if self.entity.corpses.contains_key(&target) {
            // SpellOnTarget (spells.cpp:3916-3923): a detrimental spell the caster may not cast at a corpse (`IsAttackAllowed` is false
            // for one) says SPELL_NO_HOLD, but for a resurrection effects spell, BindSight or a GM caster
            let gm = self
                .entity
                .clients
                .get(&caster)
                .is_some_and(|c| c.pp.gm != 0);
            if entry.formula.detrimental
                && !gm
                && !entry.formula.effect_id.contains(&73)
                && !self.is_resurrection_effects(entry.id)
            {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message_string(289, 263); // Chat::SpellFailure, SPELL_NO_HOLD
                }
                return false;
            }
            // a revive spell on a player corpse: SpellOnTarget sends the cast action (spells.cpp:4013), the effects make the offer
            // (`Corpse::CastRezz`) and the success action follows (4673), as for any target
            let imod = self.instrument_mod(caster, entry);
            self.send_spell_action(caster, target, m, entry, imod);
            Box::pin(self.corpse_land(caster, target, entry)).await;
            self.send_spell_success_action(caster, target, m, entry, imod);
            return true;
        }
        // SpellOnTarget (spells.cpp:3915-3924, before the cast action and the pcnpc check): a detrimental spell on a target the
        // caster may not attack (`IsAttackAllowed`: no combat zone, the PVP flags or a duel, the damage immunities, a mount,
        // "can't damage own pet", bots) says SPELL_NO_HOLD (Chat::SpellFailure) to its caster and ends; a GM caster passes
        // ("GMs can cast on anything"). A beneficial spell between players that may not help each other says the same, below.
        let bind_sight = entry.formula.effect_id.contains(&73);
        let gm_caster = self
            .entity
            .clients
            .get(&caster)
            .is_some_and(|c| c.pp.gm != 0);
        // (a zone that does no combat is asked before "you can attack yourself", aggro.cpp:730, :739)
        if entry.formula.detrimental
            && !gm_caster
            && !bind_sight
            && !self.is_resurrection_effects(entry.id)
            && if caster == target {
                self.zone.as_ref().is_some_and(|z| !z.can_combat)
            } else {
                !self.attack_allowed_rules(caster, target)
            }
        {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(289, 263); // Chat::SpellFailure, SPELL_NO_HOLD
            }
            return false;
        }
        // SpellOnTarget: pcnpc_only_flag
        if self.pcnpc_refusal(target, entry).is_some() {
            return false;
        }
        let imod = self.instrument_mod(caster, entry);
        self.send_spell_action(caster, target, m, entry, imod);
        // SpellOnTarget "check for AE_Undead": an undead area spell touches undead, summoned undead and vampires only
        // (zone/spells.cpp:4297; after the cast action, without a word)
        if self.spell_data_target_type(entry) == crate::spell_targets::st::UNDEAD_AE
            && !self
                .entity
                .mob_ref(target)
                .is_some_and(|t| matches!(t.bodytype, 3 | 8 | 12))
        {
            return false;
        }
        // SpellOnTarget: DoCastingChecksOnTarget again, "to account for AE checks" (spells.cpp:4038)
        // (all of `DoCastingChecksOnTarget(false)`, spells.cpp:786-890: the cast restriction, the combat state, the level restriction,
        // shield, life tap and sacrifice on oneself, Harmony and charm restrictions)
        if self.landing_restriction_fails(caster, target, entry) {
            return false;
        }
        // a blocked buff of the target (or of its owner, for a pet) does not land, and says nothing: SpellOnTarget answers true for it
        // right after the casting checks (spells.cpp:4041-4083), before the invulnerable, untargetable and double invisibility ones
        if self.is_blocked_buff(target, entry.id) {
            return true;
        }
        // "invuln mobs can't be affected by any spells, good or bad, except if caster is casting a spell with 'cast_not_standing' on
        // self" (spells.cpp:4086-4113): a GM's or script's invulnerability, and a Divine Aura on anyone but the caster's own
        // cast_not_standing spell. A client caster is told.
        let invul = |id: u16| {
            self.entity.clients.get(&id).is_some_and(|c| c.gminvul)
                || self.entity.npcs.get(&id).is_some_and(|n| n.invulnerable)
        };
        let aura = |id: u16| self.entity.mob_ref(id).is_some_and(|m| m.buffs.divine_aura);
        if (invul(target) && !aura(target))
            || (target != caster && aura(target))
            || (target == caster && aura(target) && !entry.cast_not_standing)
        {
            if self.entity.clients.contains_key(&caster) {
                // shortcut: C++ makes the spell name a silent #castspell link
                let who = if self.entity.clients.contains_key(&target) {
                    crate::gmcmd_cmds::Tgt::Client(target)
                } else {
                    crate::gmcmd_cmds::Tgt::Npc(target)
                };
                let text = format!(
                    "Your spell {} has failed to land on {} because {} are invulnerable.",
                    entry.name,
                    self.target_desc(caster, who, false),
                    if target == caster { "you" } else { "they" }
                );
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message(0, &text);
                }
            }
            return false;
        }
        // "cannot hurt untargetable mobs"
        if self.untargetable(target) {
            return false;
        }
        let Some(mut defender) = self.spell_mob(target) else {
            return false;
        };
        // SE_Fc_ResistIncoming: the target's focus against the spell
        defender.focus[eq_formulas::spells::focus::FC_RESIST_INCOMING] = i64::from(
            self.focus_effect(target, crate::spell_mods::FocusKind::ResistIncoming, entry),
        );
        // Spells:AllowDoubleInvis off: an invisibility spell on a target that already has that kind refuses, and says so
        if !self.rules.b("Spells:AllowDoubleInvis")
            && self.double_invis_refused(caster, target, entry)
        {
            return false;
        }
        let s = &entry.formula;
        // Mob::IsImmuneToSpell: mesmerize, slow, fear, snare, lifetap and sacrifice immunities
        if caster != 0 && self.is_immune_to_spell(caster, target, entry) {
            return false;
        }
        // SE_Charm: the target restrictions and the charm immunities
        if Self::is_charm_spell(entry) && !self.charm_allowed(caster, target, entry) {
            return false;
        }
        // SE_BlockNextSpellFocus: a buff of the caster swallows its next matching spell
        if self.has_buff_effect(caster, 335)
            && self.focus_effect(caster, crate::spell_mods::FocusKind::BlockNextSpell, entry) != 0
        {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(289, 271); // SpellFailure, SPELL_WOULDNT_HOLD
            }
            return false;
        }
        // a beneficial spell between players whose PVP flags forbid it: after the cast action (spells.cpp:4257)
        if caster != target
            && !gm_caster
            && !bind_sight
            && !entry.formula.detrimental
            && self.pvp_spell_allowed(caster, target, false) == Some(false)
        {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(289, 263); // Chat::SpellFailure, SPELL_NO_HOLD
            }
            return false;
        }
        if caster != target
            && !gm_caster
            && entry.is_beneficial()
            && !crate::spell_hate::is_harmony_spell(entry)
            && self.beneficial_blocked(caster, target, entry)
        {
            // a beneficial AE bard song does not spam the window
            if s.target_type != 40
                && let Some(c) = self.entity.clients.get_mut(&caster)
            {
                c.message_string(289, 263); // Chat::SpellFailure, SPELL_NO_HOLD
            }
            return false;
        }
        // Harmony of a client needs a target within its level (SpellOnTarget)
        if self.harmony_blocks(caster, target, entry) {
            return false;
        }
        // SE_Reflect: the target sends the spell back at the caster, who then resists and takes it as
        // the reflector's spell (its focus effects are not applied)
        if reflect_effectiveness == 0
            && let Some((effectiveness, adjust)) = self.try_reflect(caster, target, entry)
        {
            Box::pin(self.land_spell_full(
                target,
                caster,
                &defender,
                entry,
                resist_adjust.map(|a| a - adjust),
                effectiveness,
            ))
            .await;
            return false;
        }
        // IsResistableSpell: any detrimental spell cast on you drops invisibility, whatever it does
        if s.detrimental {
            self.break_invisible_spells(target);
        }
        let target_owner = self
            .entity
            .npcs
            .get(&target)
            .and_then(|n| n.pet.as_ref())
            .and_then(|p| self.spell_mob(p.owner));
        let r = &self.rules.formula;
        // `caster->CombatRange(this)` of ResistSpell's CastingFromRangeImmunity test
        // (only a target with the ability reads it)
        let range_immune =
            defender.special_ability(eq_formulas::mob::special::CASTING_FROM_RANGE_IMMUNITY) != 0;
        let in_combat_range = range_immune && self.in_combat_range_of(caster, target);
        // ResistSpell switches a Harm Touch of a caster under the Unholy Aura discipline to disease after its first rolls
        // (spells.cpp:5363-5366): the caster mob says it has the aura, the formula makes the switch
        let unholy_aura = self.has_unholy_aura(caster, entry.id);
        let ranged_caster;
        let caster_mob = if range_immune || unholy_aura {
            let mut x = m.clone();
            if range_immune {
                x.in_combat_range = in_combat_range;
            }
            x.unholy_aura = unholy_aura;
            ranged_caster = x;
            &ranged_caster
        } else {
            m
        };
        let mut rng = FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
        let resist_type = s.resist_type;
        // (ResistSpell runs for a resist type NONE too, and for a spell on its own caster: SpellOnTarget has no gate on either)
        let resist = if s.detrimental {
            self.rules.f().resist_spell(
                &defender,
                r,
                resist_type as u8,
                entry.id,
                s,
                Some(caster_mob),
                // GetOwner() of the target: a pet resists with its owner's resists (Spells:July242002PetResists)
                target_owner.as_ref(),
                // SpellOnTarget: IsRoot false on the first landing (the root's break checks pass true); the caster's
                // charisma counts for a charm, mez or fear
                ResistOptions {
                    charisma_check: s.effect_id.iter().any(|e| matches!(*e, 22 | 23 | 31)),
                    use_resist_override: resist_adjust.is_some(),
                    resist_override: resist_adjust.unwrap_or(0),
                    ..Default::default()
                },
                &mut rng,
            )
        } else {
            100.0
        };
        if s.detrimental && self.entity.npcs.contains_key(&target) {
            if resist <= 0.0 {
                self.resisted_spell_aggro(caster, target, entry);
            } else {
                self.spell_aggro(caster, target, entry);
            }
        }
        // SpellOnTarget: a helpful spell puts hate on those who fight the target (not between NPCs)
        else if !s.detrimental
            && entry.is_beneficial()
            && !s.effect_id.contains(&82)
            && !self.npc_on_npc_spell(caster, target)
        {
            // Client::UpdateRestTimer: a client helping another (or another's pet) takes on
            // the longer rest timer
            if caster != target && self.entity.clients.contains_key(&caster) {
                let other = if self.entity.clients.contains_key(&target) {
                    Some(target)
                } else {
                    self.entity
                        .npcs
                        .get(&target)
                        .and_then(|n| n.pet.as_ref())
                        .map(|p| p.owner)
                        .filter(|o| *o != caster)
                };
                if let Some(t) = other
                    .and_then(|o| self.entity.clients.get(&o))
                    .map(|c| c.get_rest_timer())
                    && let Some(c) = self.entity.clients.get_mut(&caster)
                {
                    c.update_rest_timer(&self.rules, t);
                }
            }
            let missing = self.mob_hp(target).map_or(0, |(hp, max)| (max - hp).max(0));
            let hate = self.check_heal_aggro_amount(caster, entry, target, missing);
            self.add_heal_aggro(target, caster, hate);
        }
        // SpellOnTarget: a feedbackable spell is answered by the target's spell damage shield (a resisted one has
        // returned before)
        if entry.feedbackable && caster != target && resist > 0.0 {
            Box::pin(self.damage_shield(target, caster, true, false)).await;
        }
        // BreakFeignDeathWhenCastOn: a hostile spell stands a feigned player up, resisted or not (and on its own caster)
        if s.detrimental {
            self.break_sneak_when_cast_on(target, caster, resist <= 0.0);
            self.break_feign_death_when_cast_on(target, resist <= 0.0);
        }
        if resist <= 0.0 {
            // SpellOnTarget: TARGET_RESISTED (PHYSICAL_RESIST_FAIL for a physical spell) to the caster, YOU_RESIST to
            // the target, both Chat::SpellFailure with the spell's name
            const RESIST_PHYSICAL: i32 = 9;
            let name = entry.name.as_bytes();
            let caster_says = if s.resist_type == RESIST_PHYSICAL {
                5817
            } else {
                425
            };
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(289, caster_says, &[name]);
            }
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string_args(289, 426, &[name]);
            }
            // a bot's resisted (not physical) spell: "<target> resisted <bot>'s spell: <spell>." to its owner
            if s.resist_type != RESIST_PHYSICAL
                && self.rules.b("Bots:ShowResistMessagesToOwner")
                && let Some(owner) = self
                    .entity
                    .npcs
                    .get(&caster)
                    .and_then(|n| n.bot.as_deref())
                    .and_then(|b| b.owner)
            {
                let text = format!(
                    "{} resisted {}'s spell: {}.",
                    String::from_utf8_lossy(&self.clean_name(target)),
                    String::from_utf8_lossy(&self.clean_name(caster)),
                    entry.name
                );
                if let Some(c) = self.entity.clients.get_mut(&owner) {
                    c.message(289, &text);
                }
            }
            self.check_numhits_type(target, crate::spell_mods::NUMHIT_INCOMING_SPELLS);
            self.check_numhits_type(caster, crate::spell_mods::NUMHIT_OUTGOING_SPELLS);
            return false;
        }
        // SpellOnTarget: the target must be high enough level for a buff
        if !self.check_spell_level_restriction(target, caster, entry) {
            return false;
        }
        // Mob::SpellEffect: a click of an item with a click level (`Click.Level`) casts at that level. The action
        // packet keeps the caster's own level: SpellOnTarget's `caster_level` is GetCasterLevel (spells.cpp:3952)
        let action_mob = m;
        let clicked = self.click_level_override(caster, target);
        let overridden;
        let m = match clicked {
            Some(level) => {
                let mut x = m.clone();
                x.level = level.min(255) as u8;
                x.itembonuses.more.effective_casting_level = 0;
                x.aabonuses.more.effective_casting_level = 0;
                x.spellbonuses.more.effective_casting_level = 0;
                overridden = x;
                &overridden
            }
            None => m,
        };
        let applied = Box::pin(self.spell_effect(
            caster,
            target,
            m,
            entry,
            &defender,
            resist,
            imod,
            reflect_effectiveness,
            true,
        ))
        .await;
        // SpellOnTarget: "could not apply its effects ... most likely a buff that can't stack": an AA cast says so
        // (SPELL_NO_HOLD) and nothing more of the landing happens: no recourse, no success action
        if !applied {
            if self
                .entity
                .clients
                .get(&caster)
                .is_some_and(|c| c.casting.finishing_aa != 0)
                && let Some(c) = self.cl(caster)
            {
                c.message_string(289, 263);
            }
            return false;
        }
        self.bot_spell_effect_group_hp(target);
        // SpellOnTarget, after CastSpellOnLand: the caster casts the spell's recourse on itself (no mana, resist
        // adjust from the recourse spell: spell_finished's default)
        let recourse = entry.extra.ints.recourse_link;
        // IsValidSpell: ids 0 and 1 are never spells
        if recourse >= 2
            && recourse != i32::from(entry.id)
            && let Ok(id) = u16::try_from(recourse)
            && let Some(r) = self.spells.get(id).cloned()
        {
            Box::pin(self.spell_finished(caster, caster, &r)).await;
        }
        if entry.formula.detrimental {
            self.check_numhits_type(caster, crate::spell_mods::NUMHIT_OUTGOING_SPELLS);
            self.check_numhits_type(target, crate::spell_mods::NUMHIT_INCOMING_SPELLS);
        }
        self.send_spell_success_action(caster, target, action_mob, entry, imod);
        // spells.cpp:4717: "an HP buff with a heal ... resend the HP update after the buff completed and the action packet resent"
        // (SendHPUpdate(true) of `this`, the caster)
        let has = |e: i32| entry.formula.effect_id.contains(&e);
        if (has(SE_TOTAL_HP) || has(SE_MAX_HP_CHANGE)) && (has(SE_CURRENT_HP_ONCE) || has(0)) {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                let health = c.send_hp_update(true);
                self.send_health_to_targeters(caster, health);
            } else {
                self.npc_hp_update(caster, true);
            }
        }
        true
    }

    /// `Mob::SendHPUpdate` of an NPC, a bot, a merc or a pet (mob.cpp:1522-1600; `force` is `force_update_all`): `last_hp_percent` is set; whoever targets it
    /// or holds it in an extended target slot gets the health (`queue_mob_health`: also the group health AA and EVENT_HP); a bot's
    /// group gets its percents; a pet's owner (a client's, or a bot's owner) gets the health and the owner's group and raid the
    /// percents.
    pub(crate) fn npc_hp_update(&mut self, id: u16, force: bool) {
        let Some((hp, max)) = self.mob_hp(id) else {
            return;
        };
        let pct = (hp.max(0) * 100 / max.max(1)) as i32;
        let mut is_bot = false;
        let mut bot_owner = None;
        let mut owner = None;
        let mut grouped = false;
        let mut merc_owner = None;
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            let ratio = crate::npc::int_hp_ratio(hp, max);
            // `current_hp_percent == last_hp_percent && !force_update_all` (mob.cpp:1553): nothing to say
            if !force && n.bot.is_none() && ratio == n.last_hp_percent {
                return;
            }
            n.last_hp_percent = ratio;
            grouped = n.merc.is_some();
            merc_owner = n.merc.as_deref().map(|m| m.owner);
            // one `last_hp_percent` in the C++: the merc's own copy follows (a later unforced call says nothing)
            if let Some(m) = n.merc.as_deref_mut() {
                m.ai.last_hp_percent = pct;
            }
            if let Some(b) = n.bot.as_deref_mut() {
                b.process.last_hp_percent = pct;
                is_bot = true;
                bot_owner = b.owner;
            }
            owner = n.pet.as_ref().map(|p| p.owner);
        }
        self.queue_mob_health(id, &mob_health(id, hp, max));
        if grouped {
            // a merc's group, and its owner (`Merc::GetOwner()` is the client, merc.cpp:4120): the pet block sends the health
            // and the owner's group and raid the percents
            self.send_hp_packets_from(id);
            if let Some(owner) = merc_owner.filter(|o| self.entity.clients.contains_key(o)) {
                self.send_bot_pet_packets(id, owner);
            }
        }
        if is_bot {
            self.send_hp_packets_from(id);
            // `Bot::GetOwner` is the bot's client: mob.cpp's "Pet" block sends it the health and its group's and raid's packets too
            if let Some(client) = bot_owner {
                self.send_bot_pet_packets(id, client);
            }
        } else if let Some(owner) = owner {
            if self.entity.clients.contains_key(&owner) {
                self.send_bot_pet_packets(id, owner);
            } else if let Some(client) = self
                .entity
                .npcs
                .get_mut(&owner)
                .and_then(|n| n.bot.as_deref_mut())
                .and_then(|b| {
                    b.process.pet_hp_percent = pct;
                    b.owner
                })
            {
                self.send_bot_pet_packets(id, client);
            }
        }
    }

    /// SpellOnTarget's second action (zone/spells.cpp:4647), after the effects landed.
    fn send_spell_success_action(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        imod: u32,
    ) {
        // SpellOnTarget (zone/spells.cpp:4647): "send the action packet again now that the spell is successful":
        // `effect_flag = 0x04`, to the target (a client other than the caster) and to a client caster, not to those
        // around, and not for a bind affinity (that sends its own)
        if !entry.formula.effect_id.contains(&25) // SE_BIND_AFFINITY
            && let Some(from) = self.combat_body(caster)
        {
            let mut action: Action_Struct = pod::zeroed();
            action.target = target;
            action.source = caster;
            action.level = u16::from(m.level);
            action.instrument_mod = imod as _;
            action.hit_heading = from.pos[3];
            action.force = entry.push_back;
            action.hit_pitch = entry.push_up;
            action.r#type = 0xe7;
            action.spell = entry.id;
            action.spell_level = m.level;
            action.effect_flag = 4;
            let packet = pod::bytes(&action).to_vec();
            for id in [Some(target), (caster != target).then_some(caster)]
                .into_iter()
                .flatten()
            {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.queue_connected(OP_Action, packet.clone());
                }
            }
            // "the complete sequence is 2 actions and 1 damage message": an OP_Damage of the spell with no damage
            // goes to everybody near the target (and the target), under the spell filter of the caster's owner, for
            // a spell that is no lifetap, bind affinity or damage spell (those report their own damage)
            let plain = {
                let f = self.rules.f();
                !f.is_lifetap_spell(entry.id, &entry.formula)
                    && !(f.is_pure_nuke_spell(entry.id, &entry.formula) && entry.aoe_range > 0.0)
                    && !f.is_damage_spell(entry.id, &entry.formula)
            };
            // (a corpse has no close mobs, spells.cpp:4698: nobody gets it)
            if plain && !self.entity.corpses.contains_key(&target) {
                let owner = self.pet_owner_of(caster).unwrap_or(caster);
                let filter = if self.entity.clients.contains_key(&owner) {
                    crate::filtered_msgs::F_PC_SPELLS
                } else {
                    crate::filtered_msgs::F_NPC_SPELLS
                };
                let damage = eq_rof2::structs::emu::CombatDamage_Struct {
                    target,
                    source: caster,
                    r#type: action.r#type,
                    spellid: entry.id,
                    damage: 0,
                    force: action.force,
                    hit_heading: action.hit_heading,
                    hit_pitch: action.hit_pitch,
                    special: 0,
                };
                let range = self.rules.i("Range:SpellMessages") as f32;
                self.queue_close_filtered(
                    target,
                    eq_rof2::ops::OP_Damage,
                    eq_rof2::pod::bytes(&damage),
                    false,
                    range,
                    None,
                    filter,
                );
            }
        }
    }

    /// `Mob::SpellEffect` on `target`: the buff (of a timed spell), the spell effect event, the effects with
    /// `resist` (the partial effectiveness) and the cast-on-land spells. `on_target`: called by SpellOnTarget,
    /// which also sends the action packet and raises EVENT_CAST_ON between the buff and the effects.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn spell_effect(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        defender: &Mob,
        resist: f32,
        imod: u32,
        reflect_effectiveness: i32,
        on_target: bool,
    ) -> bool {
        // Mob::SpellEffect: a buff that disallows sitting does not take hold on a client that sits or rides (spell_effects.cpp:58)
        if entry.disallow_sit
            && self.is_buff_spell(entry.id)
            && self
                .entity
                .clients
                .get(&target)
                .is_some_and(|c| c.combat.sitting() || c.horse_id != 0)
        {
            return false;
        }
        // CanMemoryBlurFromMez (:61): read before this spell's own mez is added
        let was_mezzed = self.entity.mob_ref(target).is_some_and(|m| m.buffs.mezzed);
        let s = &entry.formula;
        let r = &self.rules.formula;
        let duration = self
            .rules
            .f()
            .calc_buff_duration(r, entry.id, s, m, defender, 0);
        let duration = if duration > 0 {
            self.rules.f().act_spell_duration(m, entry.id, s, duration)
        } else {
            duration
        };
        let timed = duration != 0;
        // Mob::SpellEffect's buffslot: -2 for a spell that is not a buff
        let mut buff_slot: i32 = -2;
        if timed {
            // caston_x/y/z are written only by SE_DistanceRemoval (441): where the buff was hit; 0 for any other spell
            let [x, y, z, _] = if entry.formula.effect_id.contains(&441) {
                self.combat_body(target).map_or([0.0; 4], |body| body.pos)
            } else {
                [0.0; 4]
            };
            // AddBuff (spells.cpp:3728): `caster->GetCleanName()` unless the caster is an aura (an NPC's too)
            let name = match self.entity.clients.get(&caster) {
                Some(c) => eq_db_repos::latin1_decode(&c.name),
                None if self
                    .entity
                    .npcs
                    .get(&caster)
                    .is_some_and(|n| n.aura.is_none()) =>
                {
                    eq_db_repos::latin1_decode(&self.clean_name(caster))
                }
                None => String::new(),
            };
            let mut buff = Buff {
                row: CharacterBuffs {
                    spell_id: entry.id,
                    caster_level: m.caster_level().clamp(0, 255) as u8,
                    caster_name: name,
                    ticsremaining: duration,
                    // AddBuff: persistant_buff is 0 (only the illusion SPA sets it); death keeps a buff by the spell's persist_death flag
                    persistent: 0,
                    instrument_mod: imod as _,
                    counters: crate::spell_cures::calculate_counters(entry),
                    caston_x: x as i32,
                    caston_y: y as i32,
                    caston_z: z as i32,
                    ..Default::default()
                },
                caster,
            };
            let announced = self.init_buff_runes(&mut buff, entry, defender, caster, m);
            // `AddBuff` sends the window before the SE_NegateAttacks case writes the rune's hit count (spell_effects.cpp:1951):
            // the icon gets its counter with the first hit it takes
            let rune_hits =
                announced.map(|window| std::mem::replace(&mut buff.row.numhits, window));
            // SpellEffect returns false: a buff that cannot be added (it does not stack)
            let holder = self.buff_holder(caster, target, entry);
            let Some(slot) = self.add_spell_buff(holder, entry, buff) else {
                return false;
            };
            if let Some(hits) = rune_hits
                && let Some(b) = self.buffs_mut(holder).and_then(|b| b.slots[slot].as_mut())
            {
                b.row.numhits = hits;
            }
            buff_slot = slot as i32;
            self.start_virus(holder, slot, entry);
            if entry.formula.effect_id.contains(&ROOT) {
                let rb = [&m.aabonuses, &m.itembonuses, &m.spellbonuses]
                    .iter()
                    .map(|b| b.more.root_break_chance)
                    .sum();
                if let Some(b) = self.buffs_mut(target) {
                    b.root_break.retain(|r| r.0 != slot);
                    b.root_break.push((slot, entry.id, rb));
                }
            }
        }

        let from = self.combat_body(caster).filter(|_| on_target);
        if let Some(from) = from {
            // (the first action went out at the top of SpellOnTarget: `send_spell_action`)
            // a pushing spell shoves an NPC (a client moves itself by the action's force)
            if (entry.push_back != 0.0 || entry.push_up != 0.0)
                && self.rules.b("Spells:NPCSpellPush")
                && let Some(n) = self.entity.npcs.get_mut(&target)
                // SpellOnTarget (spells.cpp:4653-4659): a stationary mob (run speed 0) or one standing to shoot is not pushed
                && !n.perma_rooted
                && !n.pseudo_rooted
                && n.forced_movement == 0
            {
                let h = from.pos[3] * std::f32::consts::TAU / 512.0;
                n.forced_delta[0] += entry.push_back * h.sin();
                n.forced_delta[1] += entry.push_back * h.cos();
                n.forced_delta[2] += entry.push_up;
                n.forced_movement = 6;
            }
        }

        // EVENT_CAST_ON (EventMob on the target: a client's player script or an NPC's script)
        if on_target {
            let data = format!("{} {} {} {}", entry.id, caster, m.level, target);
            if self.entity.clients.contains_key(&target) {
                self.quest_event_player_ex(
                    crate::quest::Event::CastOn,
                    target,
                    &data,
                    0,
                    None,
                    Some(eq_quest_lua::EntRef::client(u32::from(target))),
                );
            } else if self.entity.npcs.contains_key(&target) {
                let init = self.entity.clients.contains_key(&caster).then_some(caster);
                let init = init.map_or_else(
                    || eq_quest_lua::EntRef::npc(u32::from(caster)),
                    |c| eq_quest_lua::EntRef::client(u32::from(c)),
                );
                self.quest_event_npc(
                    crate::quest::Event::CastOn,
                    target,
                    Some(init),
                    &data,
                    0,
                    &[eq_quest_lua::EntRef::npc(u32::from(target))],
                );
            }
        }
        // Mob::SpellEffect: EVENT_SPELL_EFFECT_CLIENT / _NPC; a non-zero return from the script
        // recalculates the bonuses and skips the spell's own effects
        let event = if self.entity.clients.contains_key(&target) {
            Some(crate::quest::Event::SpellEffectClient)
        } else {
            // a bot is not IsNPC(): its own event (spell_effects.cpp:189)
            self.entity.npcs.get(&target).map(|n| {
                if n.bot.is_some() {
                    crate::quest::Event::SpellEffectBot
                } else {
                    crate::quest::Event::SpellEffectNpc
                }
            })
        };
        if let Some(event) = event
            && self.quest_spell_has_sub(entry.id, event)
        {
            let caster_alive = self.entity.mob_ref(caster).is_some();
            let tics = usize::try_from(buff_slot)
                .ok()
                .and_then(|slot| self.entity.mob_ref(target)?.buffs.slots.get(slot)?.clone())
                .map_or(0, |b| b.row.ticsremaining);
            let data = format!(
                "{} {} {} {}",
                if caster_alive { caster } else { 0 },
                tics,
                if caster_alive { m.level } else { 0 },
                buff_slot
            );
            if self.quest_event_spell(event, target, entry.id, &data) != 0 {
                self.recalculate_buffs(target);
                return true;
            }
        }
        let summoned = Box::pin(self.land_effects(
            caster,
            target,
            m,
            entry,
            defender,
            resist,
            imod,
            buff_slot,
            timed,
            reflect_effectiveness,
            was_mezzed,
        ))
        .await;
        Box::pin(self.finish_summoned_item(target, summoned)).await;
        Box::pin(self.cast_spell_on_land(target, caster, entry)).await;
        true
    }

    /// The effect loop of `Mob::SpellEffect` for one landing, apart from `land_spell_full`: every temporary of
    /// its arms takes a slot in the debug frame, and the cast path (`#castspell` on a 512 KB stack) has no room
    /// for the sum of them under the checks that come before.
    #[allow(clippy::too_many_arguments)]
    async fn land_effects(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        defender: &Mob,
        resist: f32,
        imod: u32,
        buff_slot: i32,
        timed: bool,
        reflect_effectiveness: i32,
        was_mezzed: bool,
    ) -> Option<crate::item_instance::ItemInstance> {
        let s = &entry.formula;
        let mut trigger_done = false;
        let mut summoned: Option<crate::item_instance::ItemInstance> = None;
        // Mob::SpellEffect: the SpellPowerDistanceMod the cast set (`note_distance_mods`); any other spell clears it
        let distance_mod = if is_distance_modifier_spell(entry) {
            self.entity
                .mob_ref(target)
                .map_or(0, |m| m.spell_power_distance_mod)
        } else {
            if let Some(m) = self.entity.mob_mut(target) {
                m.spell_power_distance_mod = 0;
            }
            0
        };
        for (i, &effect) in s.effect_id.iter().enumerate() {
            // spellbonuses.NegateEffects: a buff of the target that negates this effect keeps it from applying
            if !matches!(effect, 254 | 382) && self.negate_spell_effect(target, entry.id, effect) {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    c.message(13, "Part or all of this spell has lost its effectiveness.");
                }
                continue;
            }
            // an effect that has no case upstream says so to the target (a client; spell_effects.cpp:3427)
            if !crate::quest_spell_preds::is_blank(entry, i)
                && !SPELL_EFFECT_CASES.contains(&effect)
                && let Some(c) = self.entity.clients.get_mut(&target)
            {
                c.message(
                    crate::inventory::chat_color::WHITE,
                    &format!(
                        "Unknown spell effect {effect} in spell {} (id {})",
                        entry.name, entry.id
                    ),
                );
            }
            // SE_Illusion and SE_IllusionCopy (spell_illusion.rs); a client who blocks illusions refuses
            // the ones a client casts
            if matches!(effect, 58 | 156) {
                let blocked = self.entity.clients.contains_key(&caster)
                    && self
                        .entity
                        .clients
                        .get(&target)
                        .is_some_and(|c| c.illusion_block);
                if !blocked {
                    if effect == 58 {
                        self.apply_spell_effect_illusion(
                            entry.id,
                            caster,
                            target,
                            buff_slot,
                            (s.base_value[i], entry.limit_value[i], s.max_value[i]),
                        );
                    } else {
                        self.illusion_copy(caster, target);
                    }
                }
                continue;
            }
            // SE_SummonItem and SE_SummonItemIntoBag (spell_summon_item.rs)
            if matches!(effect, 32 | 109) {
                Box::pin(self.summon_item_effect(caster, target, entry, i, &mut summoned)).await;
                continue;
            }
            // SE_Mez: Mob::Mesmerize ends the cast and stops the walk (the mezzed flag follows the buff)
            if effect == 31 {
                self.mesmerize_interrupts(target);
                continue;
            }
            // SE_SkillAttack: the caster's skill attack on the target, the base value as weapon damage and the limit value the chance
            // to hit bonus. Throwing and archery are the caster's ranged damage (the spell's own damage is done here); any other skill is
            // `DoMeleeSkillAttackDmg` (spell_effects.cpp:2444), which tries no skill proc
            if effect == 193 {
                if self.entity.mob_ref(caster).is_some() {
                    let skill = s.skill.max(0) as usize;
                    let base = i64::from(s.base_value[i]);
                    // Spells:AllowFocusOnSkillDamageSpells: the caster's skill damage modifier (SE 185 and kin) raises a weapon damage
                    // over 0 (DoMeleeSkillAttackDmg's `focus`)
                    let focus = if self.rules.b("Spells:AllowFocusOnSkillDamageSpells") {
                        self.spell_mob(caster).map_or(0, |m| {
                            i64::from(self.rules.f().melee_damage_mod_se(&m, skill))
                        })
                    } else {
                        0
                    };
                    if matches!(
                        skill,
                        crate::special_attacks::sk::THROWING | crate::special_attacks::sk::ARCHERY
                    ) {
                        // DoThrowingAttackDmg / DoArcheryAttackDmg(target, no items, base, limit value, focus, ReuseTime, ..., DisableProcs)
                        let shot = crate::special_attacks::ScriptShot {
                            throwing: skill == crate::special_attacks::sk::THROWING,
                            range_id: 0,
                            ammo_id: 0,
                            weapon_damage: base,
                            chance_mod: entry.limit_value[i],
                            focus,
                            disable_procs: true,
                        };
                        self.quest_ranged_attack_dmg(caster, target, shot).await;
                    } else {
                        Box::pin(self.do_melee_skill_attack_dmg(
                            caster,
                            target,
                            base,
                            skill,
                            entry.limit_value[i],
                            focus,
                            false,
                        ))
                        .await;
                    }
                }
                continue;
            }
            // SE_Fear and SE_Blind (spell_fear.rs)
            if matches!(effect, 20 | 23) {
                self.fear_effect(caster, target, entry, effect, buff_slot);
                continue;
            }
            // SE_ApplyEffect, SE_SpellTrigger and the spell group triggers (spell_triggers.rs)
            if matches!(effect, 340 | 374 | 469 | 470) {
                Box::pin(self.spell_trigger_effect(caster, target, entry, i, &mut trigger_done))
                    .await;
                continue;
            }
            // SE_FeignDeath (not Lifeburn, spell 2755): the spell's own chance
            if effect == 74 && entry.id != 2755 {
                self.feign_death_effect(target, entry, i);
                continue;
            }
            // SE_Sacrifice and SE_Translocate ask the client to accept (player_skills.rs)
            if matches!(effect, 95 | 104) {
                if self.entity.clients.contains_key(&target)
                    && self.entity.mob_ref(caster).is_some()
                {
                    if effect == 104 {
                        self.send_translocate_confirm(target, caster, entry.id);
                    } else {
                        self.sacrifice_confirm(target, caster);
                    }
                }
                continue;
            }
            // SE_SummonPet, SE_SummonBSTPet and SE_Familiar make the target's pet (pets.rs)
            if matches!(effect, 33 | 71 | 106 | 108) {
                Box::pin(self.summon_pet_effect(target, entry)).await;
                continue;
            }
            // SE_TemporaryPets: swarms and wards of the caster (pet_kinds.rs)
            if effect == 152 {
                if self.entity.mob_ref(caster).is_some() {
                    // this makes the necro epic 1.5/2.0 proc work properly
                    let name = (!matches!(entry.id, 6882 | 6884)).then(|| {
                        let mut n = self.clean_name(caster);
                        n.extend_from_slice(b"`s_pet");
                        n
                    });
                    Box::pin(self.temporary_pets(
                        caster,
                        entry.id,
                        Some(target),
                        name,
                        0,
                        true,
                        false,
                    ))
                    .await;
                }
                continue;
            }
            // SE_PersistentEffect: the caster's aura or trap (aura.rs)
            if effect == crate::aura::SE_PERSISTENT_EFFECT {
                self.make_aura(target, entry.id).await;
                continue;
            }
            // SE_Charm (pet_kinds.rs)
            if effect == crate::pet_kinds::SE_CHARM {
                let own_pet = self.pet_of(target);
                self.charm_effect(target, caster, entry, buff_slot, resist);
                // the charmed NPC's own pet dies (`my_pet->Kill()`)
                let charmed = self
                    .entity
                    .npcs
                    .get(&target)
                    .and_then(|n| n.pet.as_ref())
                    .is_some_and(|p| p.owner == caster);
                if let Some(pet) = own_pet.filter(|_| charmed) {
                    let hp = self.mob_hp(pet).map_or(0, |(h, _)| h);
                    Box::pin(self.apply_spell_damage(0, pet, hp.max(0) + 20, 0xFFFF, true)).await;
                }
                continue;
            }
            // SE_SuspendPet (pets.rs)
            if effect == 151 {
                if self.entity.clients.contains_key(&target) {
                    Box::pin(self.suspend_minion(target, s.base_value[i])).await;
                }
                continue;
            }
            // SE_SummonHorse: a client's mount
            if effect == crate::horse::SE_SUMMON_HORSE {
                // spell_effects.cpp:1778: a feigned player does not ride away: SetFeigned(false), Stand()
                if let Some(c) = self.entity.clients.get(&target) {
                    let down = c.combat.feigned || c.combat.appearance != crate::npc::EA_STANDING;
                    self.set_feigned(target, false);
                    if down {
                        self.stand_up(target);
                    }
                    Box::pin(self.summon_horse(target, entry.id)).await;
                }
                continue;
            }
            // SE_AddHatePct: the caster's hate on an NPC target
            if effect == crate::spell_rest::SE_ADD_HATE_PCT {
                self.add_hate_pct(caster, target, s.base_value[i]);
                continue;
            }
            // SE_PetShield: the pet shields its owner (ShieldAbility(owner, 25, base * 12 s, limit or 50, ...)).
            // C++ quirk kept: the shielder's mitigation is limit_value when max_value is set, else 50.
            if effect == PET_SHIELD {
                let owner = self
                    .entity
                    .npcs
                    .get(&target)
                    .and_then(|n| n.pet.as_ref())
                    .map(|p| p.owner);
                if let Some(owner) = owner {
                    let limit = entry.limit_value[i];
                    self.shield_ability(
                        target,
                        u32::from(owner),
                        25,
                        s.base_value[i].wrapping_mul(12_000),
                        if limit != 0 { limit } else { 50 },
                        if s.max_value[i] != 0 { limit } else { 50 },
                        true,
                        false,
                    );
                }
                continue;
            }
            // SE_InterruptCasting: a direct spell may break the target's cast
            if effect == INTERRUPT_CASTING {
                let casting = self
                    .entity
                    .mob_ref(target)
                    .is_some_and(|m| m.casting.is_casting());
                if !timed
                    && casting
                    && !entry.uninterruptible
                    && FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut())
                        .roll(s.base_value[i])
                {
                    self.interrupt_active_spell(target);
                }
                continue;
            }

            // the bind and teleport effects (bind_effects.rs)
            {
                use crate::bind_effects::*;
                match effect {
                    SE_BIND_AFFINITY => {
                        Box::pin(self.bind_affinity_effect(target, caster, entry, i)).await;
                        continue;
                    }
                    SE_GATE => {
                        let value = self.rules.f().calc_spell_effect_value(
                            defender,
                            &self.rules.formula,
                            entry.id,
                            s,
                            i as i32,
                            EffectArgs {
                                caster_level: m.caster_level(),
                                instrument_mod: imod,
                                caster: Some(m),
                                buff_caster: None,
                                ticsremaining: 0,
                            },
                            &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
                        );
                        let value = if distance_mod != 0 {
                            value * i64::from(distance_mod) / 100
                        } else {
                            value
                        };
                        self.gate_effect(target, caster, entry, i, value as i32);
                        continue;
                    }
                    SE_TELEPORT | SE_TELEPORT2 | SE_SUCCOR | SE_GATE_CASTERS_BINDPOINT => {
                        Box::pin(self.teleport_effect(target, caster, entry, i, effect)).await;
                        continue;
                    }
                    SE_GATE_TO_HOME_CITY => {
                        if self.entity.clients.contains_key(&target) {
                            self.go_to_bind_number(target, 4);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if !matches!(
                effect,
                se::CURRENT_HP_ONCE
                    | 334
                    | 358
                    | STUN
                    | 35
                    | 36
                    | 116
                    | 369
                    | 27
                    | 154
                    | 209
                    | 291
                    | 63
                    | 189
                    | 198
                    | 57
                    | 89
                    | 298
                    | crate::spell_rest::SE_SPIN_TARGET
                    | crate::spell_rest::SE_SET_BODY_TYPE
                    | crate::spell_rest::SE_PERCENTAL_HEAL
                    | crate::spell_rest::SE_COMPLETE_HEAL
                    | crate::spell_rest::SE_LEAP
                    | crate::spell_rest::SE_SHADOW_STEP
                    | 199
                    | 206
                    | 401
                    | 402
                    | 350
                    | 400
                    | 153
                    | 187
                    | 41
                    | 84
                    | 103
                    | crate::spell_corpse::SE_LOCATE_CORPSE
                    | crate::spell_corpse::SE_SENSE_DEAD
                    | crate::spell_corpse::SE_SENSE_SUMMONED
                    | crate::spell_corpse::SE_SENSE_ANIMALS
                    | crate::spell_corpse::SE_SENTINEL
                    | crate::spell_corpse::SE_SUMMON_CORPSE
                    | crate::spell_corpse::SE_SUMMON_CORPSE_ZONE
                    | crate::spell_corpse::SE_SUMMON_AND_RES_ALL_CORPSES
                    | crate::spell_melee::SE_FADING_MEMORIES
                    | crate::spell_melee::SE_RAMPAGE
                    | crate::spell_melee::SE_ADD_FACTION
                    | 164
                    | 165
                    | 166
                    | crate::spell_melee::SE_BIND_SIGHT
                    | crate::spell_melee::SE_MASS_GROUP_BUFF
                    | crate::spell_last::SE_SUMMON_PC
                    | crate::spell_last::SE_EYE_OF_ZOMM
                    | crate::spell_last::SE_STOP_RAIN
                    | crate::spell_last::SE_FLESH_TO_BONE
                    | crate::spell_last::SE_GROUP_FEAR_IMMUNITY
                    | crate::spell_pets::SE_WAKE_THE_DEAD
                    | crate::spell_pets::SE_DOPPELGANGER
                    | crate::spell_pets::SE_ARMY_OF_THE_DEAD
                    | crate::spell_melee::SE_AE_MELEE
                    | 68
                    | 389
                    | 390
                    | 202
                    | 475
                    | 476
                    | 477
                    | 478
                    | 509
                    | 522
                    | 523
                    | 11
                    | 98
                    | 119
                    | 171
            ) && !(effect == 192 && !timed)
                // a mana tap takes its mana at the landing, a buff or not (IsManaTapSpell)
                && ((timed && !(effect == se::CURRENT_MANA && is_mana_tap(entry)))
                    || !matches!(effect, se::CURRENT_HP | se::CURRENT_MANA))
            {
                // SE_CurrentHP of a DoT: "so dots with hit counters tic down on initial cast" (the amount is
                // not used)
                if effect == se::CURRENT_HP
                    && s.base_value[i] < 0
                    && self.entity.mob_ref(caster).is_some()
                {
                    self.act_dot_damage_ex(
                        caster,
                        entry,
                        i64::from(s.base_value[i]),
                        target,
                        false,
                    );
                }
                continue;
            }
            let amount = self.rules.f().calc_spell_effect_value(
                defender,
                &self.rules.formula,
                entry.id,
                s,
                i as i32,
                EffectArgs {
                    caster_level: m.caster_level(),
                    instrument_mod: imod,
                    caster: Some(m),
                    buff_caster: None,
                    ticsremaining: 0,
                },
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            );
            let amount = if distance_mod != 0 {
                amount * i64::from(distance_mod) / 100
            } else {
                amount
            };
            match effect {
                se::CURRENT_HP | se::CURRENT_HP_ONCE => {
                    // a restriction in the limit value: nothing happens (and no message) when the target fails it
                    if entry.limit_value[i] != 0
                        && !self.pass_cast_restriction(target, entry.limit_value[i])
                    {
                        continue;
                    }
                    // the hard coded Mana Burn and Life Burn take the caster's mana or hit points
                    if effect == se::CURRENT_HP_ONCE
                        && matches!(entry.id, SPELL_MANA_BURN | SPELL_LIFE_BURN)
                        && self.entity.mob_ref(caster).is_some()
                    {
                        Box::pin(self.burn_effect(caster, target, entry)).await;
                        continue;
                    }
                    // Lay on Hands with the Improved Lay on Hands AA heals the whole of the target
                    let amount = if entry.id == crate::spells::SPELL_LAY_ON_HANDS
                        && self.entity.clients.get(&caster).is_some_and(|c| {
                            c.aa.ranks
                                .get(&AA_IMPROVED_LAY_ON_HANDS)
                                .is_some_and(|r| r.0 > 0)
                        }) {
                        self.mob_hp(target).map_or(amount, |(_, max)| max)
                    } else {
                        amount
                    };
                    let mut hp = if amount < 0 {
                        (amount as f64 * f64::from(resist) * 0.01) as i64
                    } else {
                        amount
                    };
                    // GetActSpellDamage / GetActSpellHealing: focus, item amounts, criticals (a direct cast, and
                    // SE_CurrentHPOnce of a buff, but not a buff's hit point effect: no healing focus on SE_TotalHP)
                    let once = effect == se::CURRENT_HP_ONCE;
                    if !timed || once {
                        if hp < 0 && reflect_effectiveness != 0 {
                            // a reflected spell: the base damage, not the formula's
                            let base = (i64::from(s.base_value[i]) as f64
                                * f64::from(resist)
                                * 0.01) as i64;
                            hp = self.act_reflected_spell_damage(
                                caster,
                                entry,
                                base,
                                reflect_effectiveness,
                            );
                        } else if hp < 0 {
                            hp = self.act_spell_damage(caster, entry, hp, target);
                        } else if hp > 0 && !(once && s.effect_id.contains(&SE_TOTAL_HP)) {
                            hp = self.act_spell_healing(caster, entry, hp, target);
                        }
                    }
                    if hp < 0 && self.entity.mob_ref(caster).is_some() {
                        Box::pin(self.resource_tap(caster, -hp, entry)).await;
                    }
                    Box::pin(self.spell_hit_points(caster, target, hp, entry.id, false)).await;
                }
                // SE_BardAEDot: nothing at a buff's first tick (a buff is calculated at its tics); a target that
                // moves takes nothing, unless Spells:PreNerfBardAEDoT; the spell's amount, partly resisted,
                // damages (or heals) the target
                334 => {
                    let moving = self.entity.mob_ref(target).is_some_and(|m| m.moving);
                    if buff_slot < 0 && (self.rules.b("Spells:PreNerfBardAEDoT") || !moving) {
                        let mut hp = amount;
                        if hp < 0 {
                            hp = (hp as f64 * f64::from(resist) / 100.0) as i64;
                        } else if hp > 0 && self.entity.mob_ref(caster).is_some() {
                            hp = self.act_spell_healing(caster, entry, hp, target);
                        }
                        Box::pin(self.spell_hit_points(caster, target, hp, entry.id, false)).await;
                    }
                }
                se::CURRENT_MANA | 358 => {
                    self.current_mana_effect(caster, target, entry, effect, amount)
                }
                27 | 154 | 209 | 291 => self.dispel_effect(caster, target, entry, i, amount),
                192 => self.hate_effect(caster, target, amount),
                189 | 198 => self.endurance_effect(target, amount),
                57 => self.levitate_effect(target, entry.limit_value[i]),
                89 | 298 => self.model_size_effect(target, effect, amount, entry.limit_value[i]),
                63 => self.wipe_hate_lands(caster, target, entry, amount, was_mezzed),
                68 => self.reclaim_pet_effect(caster, target),
                // SE_IllusionOther: Project Illusion
                202 => {
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.combat.project_illusion = true;
                        c.message(
                            10,
                            "The power of your next illusion spell will flow to your grouped target in your place.",
                        );
                    }
                }
                476 => {
                    if self.entity.clients.contains_key(&target) {
                        Box::pin(self.weapon_stance_effect(target, false)).await;
                    }
                }
                509 => {
                    if self.entity.mob_ref(caster).is_some() {
                        Box::pin(self.health_transfer_effect(
                            caster,
                            target,
                            entry.limit_value[i],
                            entry.id,
                        ))
                        .await;
                    }
                }
                // SE_Trigger_Spell_Non_Item: not while the target (`this` in C++) casts from an item
                475 => {
                    let from_item = self.entity.clients.contains_key(&caster)
                        && self.entity.clients.get(&target).is_some_and(|c| {
                            c.casting.active.as_ref().is_some_and(|a| a.inv_slot() > 0)
                        });
                    if !from_item
                        && self.roll_percent(i64::from(entry.formula.base_value[i]))
                        && let Some(sp) =
                            self.spells.get(entry.limit_value[i].max(0) as u16).cloned()
                        && sp.formula.valid
                    {
                        Box::pin(self.spell_finished(caster, target, &sp)).await;
                    }
                }
                // SE_Hatelist_To_Top_Index / _Tail_Index: the caster moves to the front or the back of the
                // rampage list of the NPCs that hate it
                477 | 478 => {
                    if self.entity.mob_ref(caster).is_some()
                        && self.roll_percent(i64::from(entry.formula.base_value[i]))
                    {
                        self.set_rampage_list(caster, effect == 477);
                    }
                }
                522 | 523 => self.pct_resource_effect(
                    target,
                    effect,
                    entry.formula.base_value[i],
                    entry.formula.max_value[i],
                ),
                35 | 36 | 116 | 369 => {
                    Box::pin(self.cure_counters(caster, target, effect, amount)).await;
                }
                STUN => self.stun_effect(caster, target, entry, i, amount),
                389 | 390 => self.focus_timer_effect(target, entry, effect == 390),
                crate::spell_rest::SE_SPIN_TARGET => {
                    self.spin_target_effect(caster, target, entry, i, amount);
                }
                crate::spell_rest::SE_SET_BODY_TYPE => {
                    self.set_body_type(target, s.base_value[i] as u8, false);
                }
                crate::spell_rest::SE_LEAP => self.leap_effect(caster, target, entry, i),
                // SE_ShadowStep: the client does it; an NPC (Song of Highsun) is sent home
                crate::spell_rest::SE_SHADOW_STEP => {
                    if self.entity.npcs.contains_key(&target) {
                        self.gate(target, 0);
                    } else {
                        self.cheat_set_exempt(
                            target,
                            crate::cheat_manager::Exempt::ShadowStep,
                            true,
                        );
                    }
                }
                199 | 206 | 401 | 402 | 350 | 400 | 153 | 187 | 41 | 84 | 103 => {
                    Box::pin(self.tail_effect(caster, target, entry, i, effect, amount)).await;
                }
                // one boxed arm for this wave's effects: the cast path keeps its small stack frame
                crate::spell_melee::SE_FADING_MEMORIES
                | crate::spell_melee::SE_RAMPAGE
                | crate::spell_melee::SE_AE_MELEE
                | crate::spell_melee::SE_ADD_FACTION
                | crate::spell_melee::SE_BIND_SIGHT
                | crate::spell_melee::SE_MASS_GROUP_BUFF
                | crate::spell_last::SE_SUMMON_PC
                | crate::spell_last::SE_EYE_OF_ZOMM
                | crate::spell_last::SE_STOP_RAIN
                | crate::spell_last::SE_FLESH_TO_BONE
                | crate::spell_last::SE_GROUP_FEAR_IMMUNITY
                | crate::spell_pets::SE_WAKE_THE_DEAD
                | crate::spell_pets::SE_DOPPELGANGER
                | crate::spell_pets::SE_ARMY_OF_THE_DEAD
                | crate::spell_corpse::SE_LOCATE_CORPSE
                | crate::spell_corpse::SE_SENSE_DEAD
                | crate::spell_corpse::SE_SENSE_SUMMONED
                | crate::spell_corpse::SE_SENSE_ANIMALS
                | crate::spell_corpse::SE_SENTINEL
                | crate::spell_corpse::SE_SUMMON_CORPSE
                | crate::spell_corpse::SE_SUMMON_CORPSE_ZONE
                | crate::spell_corpse::SE_SUMMON_AND_RES_ALL_CORPSES
                | 164..=166 => {
                    Box::pin(self.wave_effect(caster, target, entry, i, effect, amount)).await;
                }
                crate::spell_rest::SE_PERCENTAL_HEAL | crate::spell_rest::SE_COMPLETE_HEAL => {
                    Box::pin(self.percental_heal_effect(caster, target, entry, i, amount)).await;
                }
                // SE_AttackSpeed / AttackSpeed2 under 100, AttackSpeed3 under 0, AttackSpeed4: a slow
                11 | 98 if entry.formula.base_value[i] < 100 => {
                    self.slow_mitigation(caster, target)
                }
                119 if entry.formula.base_value[i] < 0 => self.slow_mitigation(caster, target),
                171 => self.slow_mitigation(caster, target),
                _ => {}
            }
        }
        summoned
    }

    /// `Mob::NegateSpellEffect`: another spell's SE_NegateSpellEffect (382) buff on `id` names `effect` (limit)
    /// with a spell bonus kind (base 0, 1, 3 or 5)
    fn negate_spell_effect(&self, id: u16, spell_id: u16, effect: i32) -> bool {
        let Some(m) = self.entity.mob_ref(id) else {
            return false;
        };
        if !m.buffs.stats.negate_effects {
            return false;
        }
        m.buffs.slots.iter().flatten().any(|b| {
            b.row.spell_id != spell_id
                && self.spells.get(b.row.spell_id).is_some_and(|sp| {
                    (0..sp.formula.effect_id.len()).any(|j| {
                        sp.formula.effect_id[j] == 382
                            && sp.limit_value[j] == effect
                            && matches!(sp.formula.base_value[j], 0 | 1 | 3 | 5)
                    })
                })
        })
    }

    /// `Mob::SlowMitigation`: the client caster hears how much of the slow the NPC's `slow_mitigation` let through
    fn slow_mitigation(&mut self, caster: u16, target: u16) {
        let Some(m) = self
            .entity
            .npcs
            .get(&target)
            .map(|n| n.npc_type.combat.slow_mitigation)
        else {
            return;
        };
        let string = match m {
            1..=25 => 9029,   // SLOW_MOSTLY_SUCCESSFUL
            26..=73 => 9030,  // SLOW_PARTIALLY_SUCCESSFUL
            74..=100 => 9031, // SLOW_SLIGHTLY_SUCCESSFUL
            101.. => 9032,    // SPELL_OPPOSITE_EFFECT
            _ => return,
        };
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            // Chat::SpellFailure
            c.message_string(289, string);
        }
    }

    /// `Mob::CastSpellOnLand`: the target casts the spells its 481 buffs name (a helpful one on itself, a harmful one at
    /// its own target unless that is itself). A trigger needs a mob that can cast: not a dead one.
    async fn cast_spell_on_land(&mut self, target: u16, caster: u16, entry: &SpellData) {
        for proc in self.cast_spell_on_land_spells(target, caster, entry) {
            let Some(ps) = self.spells.get(proc).cloned() else {
                continue;
            };
            let Some(pm) = self.spell_mob_for(target, &ps) else {
                continue;
            };
            let to = if ps.is_beneficial() {
                Some(target)
            } else {
                self.mob_target(target).filter(|&t| t != target)
            };
            if let Some(to) = to {
                Box::pin(self.land_spell(target, to, &pm, &ps)).await;
            }
        }
    }

    /// `SpellOnTarget`'s beneficial spell check for a client caster: `IsBeneficialAllowed` (not for an alliance spell) and
    /// a group only spell (good_effect 2) needs the target in the caster's group or raid group, or its pet or its
    /// owner's group. NPC casters are not restricted.
    fn beneficial_blocked(&self, caster: u16, target: u16, spell: &SpellData) -> bool {
        if !self.entity.clients.contains_key(&caster) {
            return false;
        }
        let alliance = spell
            .formula
            .effect_id
            .contains(&crate::spell_melee::SE_ADD_FACTION);
        if !alliance && !self.beneficial_allowed(caster, target) {
            return true;
        }
        if spell.formula.good_effect != 2 {
            return false;
        }
        let pet_of_caster = self
            .entity
            .npcs
            .get(&target)
            .and_then(|n| n.pet.as_ref())
            .is_some_and(|p| p.owner == caster);
        let t = if self.entity.clients.contains_key(&target) {
            target
        } else {
            self.owner_of(target).unwrap_or(0)
        };
        !(pet_of_caster || self.same_group_or_raid_group(caster, t))
    }

    /// `100 + other->spellbonuses.hatemod + itembonuses.hatemod + aabonuses.hatemod` (`Mob::AddToHateList`), at
    /// least 1; a client's item part is its worn effects.
    pub(crate) fn hate_mod(&self, id: u16) -> i64 {
        let mut m = self
            .entity
            .mob_ref(id)
            .map_or(0, |m| i64::from(m.buffs.stats.hatemod));
        if let Some(c) = self.entity.clients.get(&id) {
            let mut item = eq_formulas::StatBonuses::default();
            let worn = crate::spell_bonuses::BonusMob {
                level: i32::from(c.level),
                ..Default::default()
            };
            for fx in &c.vitals.worn_fx {
                crate::spell_bonuses::apply_spell_bonus(&mut item, &worn, fx);
            }
            m += i64::from(item.hatemod) + i64::from(c.aa.bonuses.hatemod);
        }
        (100 + m).max(1)
    }

    /// The hate a damage over time buff adds on every tic (spell_effects.cpp:3944-3960, :3994-3999): not for a feigned client; an
    /// NPC caster hates an NPC target too ("Allow NPC's to generate hate if casted on other NPC's", :3951-3952), whoever it works for.
    fn tick_hate(&mut self, caster: u16, target: u16, hate: i64) {
        // (`AddToHateList(caster, -effect_value)`: a tic's hate is no `iBuffTic` add, it puts the caster on the list)
        if self.entity.clients.contains_key(&caster) {
            if !self.is_feigned(caster) {
                self.spell_hate(caster, target, hate, 0);
            }
        } else if !self.entity.clients.contains_key(&target) {
            self.spell_hate_of(caster, target, hate, 0);
        }
    }

    /// `Mob::CommonDamage`'s `AddToHateList(attacker, 0, damage, true, false, iBuffTic, spell_id)` (attack.cpp:4064-4077): the
    /// damage credit and no hate; for a client not while it feigns, nor for damage of the Abjuration skill (a damage shield's, and
    /// any spell of that skill, `FromDamageShield`) unless `Combat:EXPFromDmgShield`; any other attacker is credited. And
    /// `AddToHateList` itself adds nothing for a spell that adds no aggro (`no_detrimental_spell_aggro`, attack.cpp:3142);
    /// `damage < 0` makes the hate 1 (:3070-3072), and an invulnerable or divinely protected target takes the hit as one
    /// (`DMG_INVULNERABLE`, :4043-4046): hate 1, credit none. A tic does not put the caster on the list
    /// (`AddEntToHateList(.., !iBuffTic)`).
    pub(crate) fn damage_credit(
        &mut self,
        attacker: u16,
        target: u16,
        damage: i64,
        spell: u16,
        tick: bool,
        shield: bool,
    ) {
        // SkillAbjuration is skill 4
        let (abjuration, no_aggro) = self.spells.get(spell).map_or((false, false), |sp| {
            (sp.formula.skill == 4, sp.no_detrimental_spell_aggro)
        });
        let shield = shield || abjuration;
        let attacker_is_client = self.entity.clients.contains_key(&attacker);
        if let Some(c) = self.entity.clients.get(&attacker)
            && (c.combat.feigned || (shield && !self.rules.b("Combat:EXPFromDmgShield")))
        {
            return;
        }
        if no_aggro {
            return;
        }
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: damage,
            ..Default::default()
        };
        let (hate, damage) = if self
            .invulnerable_hit(target, &hit, Some((spell, tick)))
            .is_some()
        {
            (1, 0)
        } else {
            (0, damage)
        };
        if attacker_is_client {
            self.spell_hate_ex(attacker, target, hate, damage, tick);
        } else {
            self.add_to_hate_list_spell(attacker, target, hate, damage, tick);
        }
    }

    pub(crate) fn spell_hate(&mut self, caster: u16, target: u16, hate: i64, damage: i64) {
        self.spell_hate_ex(caster, target, hate, damage, false);
    }

    /// [`Self::spell_hate`] with `iBuffTic`: the damage of a buff's tic
    pub(crate) fn spell_hate_ex(
        &mut self,
        caster: u16,
        target: u16,
        hate: i64,
        damage: i64,
        buff_tic: bool,
    ) {
        // a client in the zone, a bot, or a client's pet (its kills are credited to the owner)
        let credited = self
            .entity
            .clients
            .get(&caster)
            .is_some_and(|c| c.in_zone() && !c.combat.dead)
            || self.entity.npcs.get(&caster).is_some_and(|n| {
                n.bot.is_some()
                    || n.pet
                        .as_ref()
                        .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
            });
        if !credited {
            return;
        }
        self.add_to_hate_list_spell(caster, target, hate, damage, buff_tic);
    }

    /// `Mob::AddToHateList(caster, hate, damage)` of a spell's effect on an NPC target, for any caster (`spell_hate` asks first
    /// whether the caster is one the zone credits)
    pub(crate) fn spell_hate_of(&mut self, caster: u16, target: u16, hate: i64, damage: i64) {
        self.add_to_hate_list_spell(caster, target, hate, damage, false);
    }

    /// `Mob::AddToHateList(caster, hate, damage, true, false, buff_tic)` of a spell's effect on an NPC target (attack.cpp:3054-3290):
    /// the primary aggro flag and `AddRampage` come before the refusals, a tic adds no caster or pet owner that is not on the
    /// list already (`AddEntToHateList(.., !iBuffTic)`), and the pets of the target hear of the caster.
    pub(crate) fn add_to_hate_list_spell(
        &mut self,
        caster: u16,
        target: u16,
        hate: i64,
        damage: i64,
        buff_tic: bool,
    ) {
        self.add_to_hate_list_ex(caster, target, hate, damage, buff_tic, true);
    }

    /// [`Self::add_to_hate_list_spell`] with `iYellForHelp` of `Mob::AddToHateList`: true sets the primary aggro flag, false the assist
    /// aggro flag (attack.cpp:3076-3079).
    pub(crate) fn add_to_hate_list_ex(
        &mut self,
        caster: u16,
        target: u16,
        hate: i64,
        damage: i64,
        buff_tic: bool,
        yell_for_help: bool,
    ) {
        if caster == 0 || caster == target || self.entity.mob_ref(caster).is_none() {
            return;
        }
        // a client that is zoning or not connected is nobody's enemy (attack.cpp:3065)
        if self
            .entity
            .clients
            .get(&caster)
            .is_some_and(|c| c.zoning || !c.connected())
        {
            return;
        }
        let hate = if damage < 0 { 1 } else { hate };
        let hate_mod = self.hate_mod(caster);
        let refused = self.hate_refused(target, caster);
        let Some(n) = self.entity.npcs.get_mut(&target) else {
            return;
        };
        // SetPrimaryAggro(true) (`iYellForHelp`) or SetAssistAggro(true), then AddRampage: both before any refusal (attack.cpp:3076-3087)
        if yell_for_help {
            n.ai.primary_aggro = true;
        } else {
            n.ai.assist_aggro = true;
        }
        let on_list = n.combat.hate.contains(caster);
        // (the live ability, `GetSpecialAbility(Rampage)`)
        let rampage = n.ai.special[crate::special_attacks::spec::RAMPAGE] != 0;
        n.combat.add_rampage(caster, rampage);
        // a pet on hold, stop or regroup (or on ghold) takes nobody onto its list (attack.cpp:3108-3118)
        if Self::pet_holds_off(n, on_list) {
            return;
        }
        // AddToHateList: the target's own AggroImmunity, the immunity to the kind of mob the caster is (a client, a bot, an NPC), the
        // caster being its owner, and a caster with BeingAggroImmunity (a pet that does not tank) get nobody on the list
        // (attack.cpp:3121-3150)
        if refused {
            return;
        }
        // AddToHateList: on the list the caster's hate modifier (SE 114) scales the hate, off it the
        // initial aggro bonus is added
        let hate = if on_list {
            hate * hate_mod / 100
        } else {
            hate + crate::aggro::initial_aggro_bonus(&self.rules, n)
        };
        // AddToHateList: TunnelVision scales the hate for anyone but the current target
        let hate = crate::aggro::tunnel_vision_hate(
            n,
            caster,
            hate,
            f64::from(self.rules.r("Aggro:TunnelVisionAggroMod")),
        );
        let hate = crate::npc::improved_taunt_hate(n, caster, hate);
        let dmg = damage.min(n.current_hp);
        // `AddEntToHateList(other, hate, damage, bFrenzy, !iBuffTic)`: a tic only adds to an entry that is there
        if on_list || !buff_tic {
            n.combat.hate.add(caster, hate, dmg);
        }
        // a pet (or a bot's) that hit it brings its owner onto the list (attack.cpp:3181-3248), a merc's owner too (:3216-3225)
        // (a bot's pet gives way to its bot from here on; a bot with no owner in the zone ends it, :3188-3204)
        let Some(other) = self.pet_owner_joins_hate_ex(caster, target, buff_tic) else {
            return;
        };
        self.merc_owner_joins_hate(caster, target);
        // and the target's own pet, its owner, and its swarm pets hear of the caster (:3250-3290)
        self.add_hate_to_pets_of(target, other);
    }

    pub(crate) async fn spell_hit_points(
        &mut self,
        caster: u16,
        target: u16,
        amount: i64,
        spell: u16,
        tick: bool,
    ) {
        if amount < 0 {
            let damage = amount.saturating_neg();
            // Mob::Damage: `AddToHateList(attacker, 0, damage, ..., iBuffTic)` adds the damage credit and no hate (the hate of a spell
            // is `CheckAggroAmount`'s, added where it lands, and a tic's is added before the damage); a tic does not put the caster
            // on the list (`AddEntToHateList(.., !iBuffTic)`)
            self.damage_credit(caster, target, damage, spell, tick, false);
            self.apply_spell_damage(caster, target, damage, spell, tick)
                .await;
            if !tick {
                self.break_root_from_damage(caster, target, spell, None);
            }
        } else if amount > 0 {
            // LuaMod::HealDamage: a Lua mod may set the amount (ignore_default + return_value)
            let amount = match self.mod_hook("HealDamage", &[target, caster], |s| {
                vec![
                    ("self", s.mod_mob(target)),
                    ("caster", s.mod_mob(caster)),
                    ("value", eq_quest_lua::ModVal::Num(amount as f64)),
                    ("spell_id", eq_quest_lua::ModVal::Num(f64::from(spell))),
                ]
            }) {
                Some(o) if o.ignore_default => o.num().unwrap_or(0.0) as i64,
                _ => amount,
            };
            let Some(m) = self.spell_mob(target) else {
                return;
            };
            let max = if m.is_client {
                self.rules
                    .f()
                    .calc_max_hp(&m, &self.rules.formula, &self.combat_data.base)
                    .max
            } else {
                self.entity.npcs[&target].max_hp
            };
            // Mob::HealDamage: the points really healed, for the heal lines
            let acthealed = self
                .mob_ref(target)
                .map_or(0, |m| amount.min((max - m.current_hp).max(0)));
            let caster_mob = self.entity.mob_ref(caster).map(|_| caster);
            // upstream passes the spell to HealDamage only from the HealOverTime tic (spell_effects.cpp:3973); every other
            // heal calls HealDamage(amount, caster), so its lines are those of a plain heal, not of a buff
            // (YOU_HEAL, not HOT_HEAL_SELF). shortcut: a tic of a spell that has a HealOverTime effect counts as that
            // effect's tic; no other tic heal of such a spell is told apart
            let hot_tic = tick
                && self
                    .spells
                    .get(spell)
                    .is_some_and(|s| s.formula.effect_id.contains(&HEAL_OVER_TIME));
            let message_spell = if hot_tic { spell } else { u16::MAX };
            self.heal_damage_messages(target, caster_mob, message_spell, acthealed);
            // `if (curhp < maxhp) { SetHP; SendHPUpdate }`: a mob at full health is not touched, nothing is sent
            if self.mob_ref(target).is_none_or(|m| m.current_hp >= max) {
                return;
            }
            if let Some(m) = self.entity.mob_mut(target) {
                let hp = m
                    .current_hp
                    .saturating_add(amount)
                    .min(max.max(m.current_hp));
                if m.combat_record.in_combat() {
                    // an NPC in a fight: the combat record sees the heal (Mob::SetHP)
                    m.set_hp_recorded(hp);
                } else {
                    m.current_hp = hp;
                }
            }
            // Mob::HealDamage ends in SendHPUpdate: the own HP update, with the stats a fork sends after it
            // (`vitals.stats_sent`) and `last_hp` kept, not a bare OP_HPUpdate
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.send_hp_update(false);
            }
            if self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.bot.is_some())
            {
                // a bot's SendHPUpdate() compares its own last percent
                self.bot_send_hp_update(target);
            } else if self.entity.npcs.contains_key(&target) {
                // Mob::HealDamage's SendHPUpdate() of an NPC: when its percent changed, to everyone the update reaches
                self.npc_hp_update(target, false);
            } else {
                let hp = self.mob_ref(target).map_or(0, |m| m.current_hp);
                let packet = mob_health(target, hp, max);
                self.queue_mob_health(target, &packet);
            }
        }
    }

    /// `Mob::TryRootFadeByDamage`: direct spell damage may break the first detrimental root of the target
    /// `spell_mob(id)`'s level, in a frame of its own so a caller does not hold two `Mob`s on the stack
    #[inline(never)]
    fn spell_mob_level(&self, id: u16) -> Option<u8> {
        self.spell_mob(id).map(|m| m.level)
    }

    /// `buffslot` is `Mob::Damage`'s own (a script's call): the root in that slot is not broken by it; a
    /// cast passes None and the root of the casting spell is skipped.
    pub(crate) fn break_root_from_damage(
        &mut self,
        caster: u16,
        target: u16,
        spell: u16,
        buffslot: Option<i32>,
    ) {
        let Some((from, to)) = self
            .spell_mob_level(caster)
            .zip(self.spell_mob_level(target))
        else {
            return;
        };
        let Some(buffs) = self.buffs_mut(target).filter(|b| b.rooted) else {
            return;
        };
        let spell_ids: Vec<_> = buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, buff)| buff.as_ref().map(|b| (slot, b.row.spell_id)))
            .collect();
        let Some((slot, root)) = spell_ids.into_iter().find_map(|(slot, id)| {
            let root = self.spells.get(id)?;
            root.formula
                .effect_id
                .contains(&ROOT)
                .then_some((slot, root))
        }) else {
            return;
        };
        if !root.formula.detrimental
            || buffslot.map_or(root.id == spell, |b| i32::try_from(slot) == Ok(b))
        {
            return;
        }
        let scale = match i32::from(from) - i32::from(to) {
            2 => 80,
            3..=20 => 60,
            22.. => 20,
            _ => 100,
        };
        // SE_RootBreakChance (244) of the caster when the root landed lowers the base chance
        let rb = self
            .mob_ref(target)
            .and_then(|m| {
                m.buffs
                    .root_break
                    .iter()
                    .find(|r| r.0 == slot && r.1 == root.id)
            })
            .map_or(0, |r| r.2);
        let base = self.rules.i("Spells:RootBreakFromSpells");
        let chance = ((base - base * rb / 100) * scale / 100).max(1);
        if FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()).roll(chance)
            && !self.try_fade_effect(target, slot)
        {
            self.fade_spell_buff(target, slot);
        }
    }

    /// The cast part of `Mob::Stun`: an interruptible spell breaks unless `PersistantCasting` (SE 229, percent)
    /// holds it (`random.Int(0, 99) > persistent_casting`).
    fn stun_interrupts_cast(&mut self, id: u16, mob: &eq_formulas::mob::Mob) {
        // `bardsong ? bardsong : casting_spell_id` (spells.cpp:5775)
        let song = self.pulsing_song(id);
        let casting = match self.entity.clients.get(&id) {
            Some(c) => c.casting.casting_spell_id(),
            None => self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.mob.casting.casting_spell_id()),
        };
        let Some(spell) = song.or(casting) else {
            return;
        };
        if self.spells.get(spell).is_some_and(|s| s.uninterruptible) {
            return;
        }
        let persistent = i64::from(
            mob.spellbonuses.more.persistant_casting
                + mob.itembonuses.more.persistant_casting
                + mob.aabonuses.more.persistant_casting,
        );
        if i64::from(self.roll_int(0, 99)) <= persistent {
            return;
        }
        match song {
            Some(song) => self.interrupt_song(id, song),
            None => self.interrupt_active_spell(id),
        }
    }

    fn pulsing_song(&self, id: u16) -> Option<u16> {
        let song = self.entity.clients.get(&id)?.casting.song.as_ref()?;
        Some(song.spell.id)
    }

    /// InterruptSpell(bardsong): the pulse ends, and a cast in the air with it (ZeroCastingVars)
    fn interrupt_song(&mut self, id: u16, song: u16) {
        let cast = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.casting.active.take());
        self.send_cast_interrupt(id, song, 0, crate::spells::INTERRUPTED);
        if let Some(cast) = cast.filter(|c| c.aa_rank != 0) {
            self.aa_cast_failed(id, cast.aa_rank);
        }
    }

    /// Mob::UnStun (NPC::UnStun is the same) stops a running stun timer; Client::UnStun tells the client with OP_Stun 0 either way
    pub(crate) fn unstun(&mut self, id: u16) {
        if let Some(m) = self.mob_mut(id)
            && m.combat.stun.active()
        {
            m.combat.stun.stop();
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let packet: eq_rof2::structs::emu::Stun_Struct = eq_rof2::pod::zeroed();
            c.queue(eq_rof2::ops::OP_Stun, eq_rof2::pod::bytes(&packet).to_vec());
        }
    }

    /// Mob::Mesmerize (spells.cpp:5833): `bardsong ? bardsong : casting_spell_id` breaks and the walk stops
    pub(crate) fn mesmerize_interrupts(&mut self, id: u16) {
        if let Some(song) = self.pulsing_song(id) {
            self.interrupt_song(id, song);
        } else if self
            .entity
            .mob_ref(id)
            .is_some_and(|m| m.casting.is_casting())
        {
            self.interrupt_active_spell(id);
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
    }

    /// Client::Stun (OP_Stun with the duration) / NPC::Stun (StopNavigation) on top of Mob::Stun
    pub(crate) fn spell_stun(&mut self, id: u16, duration: i64, max_level: i32, detrimental: bool) {
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let max_level = if max_level == 0 {
            self.rules.i("Spells:BaseImmunityLevel")
        } else {
            max_level
        };
        if detrimental && (mob.special[15] != 0 || i32::from(mob.level) > max_level) {
            return;
        }
        let duration = duration.clamp(0, i64::from(i32::MAX)) as i32;
        if duration == 0 {
            return;
        }
        // Mob::Stun returns early on a longer stun; Client::Stun and NPC::Stun still do their part
        let longer = self
            .mob_ref(id)
            .is_some_and(|m| m.combat.stun.remaining() > duration as u32);
        if !longer {
            self.stun_interrupts_cast(id, &mob);
            if let Some(m) = self.mob_mut(id) {
                m.combat.stun.start(duration);
            }
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let mut packet: Stun_Struct = pod::zeroed();
            packet.duration = duration as u32;
            c.queue(OP_Stun, pod::bytes(&packet).to_vec());
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
    }

    /// SpellEffect SE_CurrentMana / SE_CurrentManaOnce: a bard's mana never changes; a mana tap (on a target that
    /// is no pure melee class) gives the caster what it takes (`|value|`); anything else changes the target's mana.
    #[inline(never)]
    pub(crate) fn current_mana_effect(
        &mut self,
        caster: u16,
        target: u16,
        entry: &SpellData,
        effect: i32,
        amount: i64,
    ) {
        let Some(class) = self.entity.mob_ref(target).map(|m| m.class_) else {
            return;
        };
        if class == crate::bard::BARD {
            return;
        }
        if effect == se::CURRENT_MANA && is_mana_tap(entry) {
            // Mob::IsPureMeleeClass: warrior, monk, rogue, berserker
            if matches!(class, 1 | 7 | 9 | 16) {
                return;
            }
            self.change_spell_mana(target, amount);
            if self.entity.mob_ref(caster).is_some() {
                self.change_spell_mana(caster, amount.abs());
            }
            return;
        }
        self.change_spell_mana(target, amount);
    }

    pub(crate) fn change_spell_mana(&mut self, id: u16, delta: i64) {
        // an NPC: its mana, held to its maximum
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.mob.mana = n
                .mob
                .mana
                .saturating_add(delta)
                .clamp(0, n.mob.max_mana.max(0));
            return;
        }
        let Some(mob) = self.spell_mob(id).filter(|m| m.is_client) else {
            return;
        };
        let max = self
            .rules
            .f()
            .calc_max_mana(&mob, &self.rules.formula, &self.combat_data.base)
            .max
            .max(0);
        // `Mob::SpellEffect` calls `Mob::SetMana` (mob.h:671, not virtual): nothing is reported here, the client hears of it
        // with the next `mana_timer` tick (CheckManaEndUpdate)
        let c = self.entity.clients.get_mut(&id).unwrap();
        let previous = c.mana;
        c.set_mana_raw(previous.saturating_add(delta).clamp(0, max.max(previous)));
    }

    /// NPC::Process: on the 6 s `tic_timer`, EVENT_TICK for an NPC whose scripts handle it.
    pub(crate) async fn process_npc_tick_events(&mut self) {
        // NPC::Process: the resumed-from-zone-suspend protection ends after 10 s
        if self.rules.b("Zone:StateSavingOnShutdown") {
            for n in self.entity.npcs.values_mut() {
                if !n.asleep && n.resumed_shutoff.check() {
                    n.resumed_shutoff.disable();
                    n.resumed_from_suspend = false;
                }
            }
        }
        let due: Vec<(u16, u32)> = self
            .entity
            .npcs
            .values_mut()
            .filter(|n| !n.p_depop && !n.asleep)
            .filter_map(|n| n.quest_tic.check().then_some((n.id, n.npc_type.npc_id)))
            .collect();
        // the rescued NPC of an LDoN rescue adventure reaching its exit
        if self.adv_data.is_some() {
            for &(id, _) in &due {
                self.rescue_npc_tic(id);
            }
        }
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let ids: Vec<u16> = due
            .into_iter()
            .filter(|&(id, t)| {
                q.npc_has_tick(t, || {
                    let mut snap = crate::quest::Snapshot::new();
                    self.snap_add(&mut snap, u32::from(id));
                    snap
                })
            })
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            if self.entity.npcs.contains_key(&id) {
                self.quest_event_npc(crate::quest::Event::Tick, id, None, "", 0, &[]);
            }
        }
    }

    /// `SpellEffect::CurrentHPOnce` of SPELL_MANA_BURN / SPELL_LIFE_BURN: Mana Burn does three times the caster's
    /// mana and empties it, Life Burn the caster's hit points, which fall to a quarter. (The legacy rule
    /// `Spells:LegacyManaburn` only empties the mana, or leaves the caster at 1 hit point: upstream's own
    /// legacy branch deals no damage; shortcut: Life Burn's feign death and lying pose are not ported there.)
    async fn burn_effect(&mut self, caster: u16, target: u16, entry: &SpellData) {
        let Some(m) = self.entity.mob_ref(caster) else {
            return;
        };
        let mana = m.mana;
        let hp = self.mob_hp(caster).map_or(0, |(hp, _)| hp);
        let mana_burn = entry.id == SPELL_MANA_BURN;
        if self.rules.b("Spells:LegacyManaburn") {
            if mana_burn {
                self.mana_effect(caster, -mana);
            } else {
                self.set_hp_and_send(caster, 1);
            }
            return;
        }
        let dmg = if mana_burn {
            self.mana_effect(caster, -mana);
            mana * -3
        } else {
            self.set_hp_and_send(caster, hp / 4);
            -hp
        };
        if dmg < 0 {
            Box::pin(self.spell_hit_points(caster, target, dmg, entry.id, false)).await;
        }
    }

    /// Whose buff list a buff spell lands in: the target's, except a Bind Sight buff, which is the caster's, `caster->AddBuff(caster,
    /// spell_id)`, unless the cast has a level override (an item click level, a proc's level), whose branch buffs the target
    /// (spell_effects.cpp:89-113).
    pub(crate) fn buff_holder(&self, caster: u16, target: u16, entry: &SpellData) -> u16 {
        let overridden =
            self.click_level_override(caster, target).is_some() || self.proc_level_override > 0;
        if entry.formula.effect_id.contains(&73)
            && !overridden
            && self.entity.mob_ref(caster).is_some()
        {
            caster
        } else {
            target
        }
    }

    /// The level `Mob::SpellEffect` casts at for a click of an item with a click level: `GetCastedSpellInvSlot()` is
    /// the slot of the target (`this`), so only a click on oneself counts. `None` for any other cast.
    fn click_level_override(&self, caster: u16, target: u16) -> Option<i32> {
        if caster != target {
            return None;
        }
        let c = self.entity.clients.get(&caster)?;
        let slot = c.casting.item_cast_slot?;
        let level = i32::from(c.items.inv.get(slot)?.item.Click.Level);
        (level > 0).then_some(level)
    }

    /// `degenerating_effects` (`Mob::CalcSpellEffectValue_formula`): a buff's value follows its remaining tics (formulas 107,
    /// 108, 120, 122 and 1001 to 1998)
    fn has_degenerating_buff(&self, id: u16) -> bool {
        self.entity.mob_ref(id).is_some_and(|m| {
            m.buffs
                .slots
                .iter()
                .flatten()
                .filter_map(|b| self.spells.get(b.row.spell_id))
                .any(|e| {
                    (0..e.formula.effect_id.len()).any(|i| {
                        e.formula.effect_id[i] != 254
                            && matches!(e.formula.formula[i], 107 | 108 | 120 | 122 | 1001..=1998)
                    })
                })
        })
    }

    /// Mob::BuffProcess (with DoBuffTic) for every mob on the 6 s tic
    pub(crate) async fn process_spell_ticks(&mut self) {
        self.flush_fade_casts().await;
        self.process_endurance_upkeep();
        let ids: Vec<_> = self
            .entity
            .clients
            .values_mut()
            .filter(|c| c.in_zone() && !c.combat.dead && !c.zoning)
            .filter_map(|c| c.buffs.tick.check().then_some(c.id))
            .chain(
                self.entity
                    .npcs
                    .values_mut()
                    // (`Aura::Process` takes the place of `NPC::Process`: an aura's buffs never tic)
                    .filter(|n| !n.p_depop && !n.asleep && n.aura.is_none())
                    // the timer is checked before the slots are: it runs from the spawn (NPC::Process, npc.cpp:620),
                    // so a first buff does not find it expired and tic at once
                    .filter_map(|n| {
                        (n.buffs.tick.check() && !n.buffs.slots.is_empty()).then_some(n.id)
                    }),
            )
            .collect();
        for id in ids {
            // the worn effects follow the level and the worn items at every tic too (CalcBonuses)
            self.refresh_worn_fx(id);
            let Some(buffs) = self.buffs_mut(id) else {
                continue;
            };
            let slots: Vec<_> = buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, b)| b.clone().map(|b| (slot, b)))
                .collect();
            for (slot, buff) in slots {
                let Some(entry) = self.spells.get(buff.row.spell_id).cloned() else {
                    // the spell is gone (a hot reload of `spells_new`): the buff ends here
                    self.fade_spell_buff(id, slot);
                    continue;
                };
                // boxed: they live across the tick's damage, and this future is made on every pass
                let Some(mut target) = self.spell_mob(id).map(Box::new) else {
                    break;
                };
                // `caster->CombatRange(this)` of ResistSpell's CastingFromRangeImmunity test
                let mut caster = self.buff_caster_mob(buff.caster).map(|mut m| {
                    m.in_combat_range = self.in_combat_range_of(buff.caster, id);
                    Box::new(m)
                });
                // Mob::DoBuffTic: EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT / _NPC / _BOT; a non-zero return skips
                // this tic's effects (the buff still counts down)
                let event = if self.entity.clients.contains_key(&id) {
                    crate::quest::Event::SpellEffectBuffTicClient
                } else if self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some()) {
                    crate::quest::Event::SpellEffectBuffTicBot
                } else {
                    crate::quest::Event::SpellEffectBuffTicNpc
                };
                let skip = self.quest_spell_has_sub(entry.id, event) && {
                    let data = format!(
                        "{} {} {} {}",
                        caster.as_deref().map_or(0, |_| buff.caster),
                        buff.row.ticsremaining,
                        caster.as_deref().map_or(0, |c| c.level),
                        slot
                    );
                    self.quest_event_spell(event, id, entry.id, &data) != 0
                };
                if !skip && buff.row.ticsremaining == 0 {
                    self.cast_on_fade_effects(id, &entry).await;
                }
                let effects: &[i32] = if skip { &[] } else { &entry.formula.effect_id };
                for (i, &effect) in effects.iter().enumerate() {
                    // DoBuffTic SE_Charm: no caster or a failed charisma check breaks the charm
                    if effect == crate::pet_kinds::SE_CHARM {
                        let holds =
                            caster.is_some() && self.charm_tick_passes(id, buff.caster, &entry);
                        if !holds {
                            self.buff_fade_charm(id);
                            // the NPC is wiped from every hate list too (a hit-point-less charm break)
                            if self.entity.npcs.contains_key(&id) {
                                self.remove_from_hate_lists(id);
                                // `WipeHateList(true)`: NPCs only, so the charmer just added stays
                                let npcs: Vec<u16> =
                                    self.entity.npcs.get(&id).map_or_else(Vec::new, |n| {
                                        let ids = n.combat.hate.ids();
                                        ids.filter(|&h| !self.keeps_on_npc_only_wipe(h)).collect()
                                    });
                                if let Some(n) = self.entity.npcs.get_mut(&id) {
                                    npcs.into_iter().for_each(|h| n.combat.hate.remove(h));
                                }
                            }
                            break;
                        }
                    }
                    // DoBuffTic SE_Root and SE_Fear: a resist check may break it, with a charisma check for a fear
                    let check = match effect {
                        ROOT => Some((
                            "Spells:RootBreakCheckChance",
                            ResistOptions {
                                is_root: true,
                                ..Default::default()
                            },
                        )),
                        23 => Some((
                            "Spells:FearBreakCheckChance",
                            ResistOptions {
                                charisma_check: true,
                                ..Default::default()
                            },
                        )),
                        _ => None,
                    };
                    if let Some((chance, options)) = check {
                        let chance = self.rules.i(chance);
                        let random = self.zone.as_mut().unwrap().spawns.random.as_mut();
                        // `ResistSpell` runs only when the roll succeeds: its foci use up a charge and draw dice
                        if FormulaRandom(random).roll(chance) {
                            let owner = self.tic_resist_inputs(
                                id,
                                buff.caster,
                                &entry,
                                &mut target,
                                caster.as_deref_mut(),
                            );
                            let mut rng =
                                FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
                            let resist = self.rules.f().resist_spell(
                                &target,
                                &self.rules.formula,
                                entry.formula.resist_type as u8,
                                entry.id,
                                &entry.formula,
                                caster.as_deref(),
                                owner.as_deref(),
                                options,
                                &mut rng,
                            );
                            if resist < 100.0 {
                                // `if (!TryFadeEffect(slot)) BuffFadeBySlot(slot)`
                                if !self.try_fade_effect(id, slot) {
                                    self.fade_spell_buff(id, slot);
                                }
                                break;
                            }
                        }
                    }
                    // DoBuffTic: the invisibility effects
                    if matches!(effect, 12 | 314 | 28 | 315 | 29 | 316) {
                        self.invisibility_tick(
                            id,
                            slot,
                            buff.caster,
                            &entry,
                            effect,
                            buff.row.ticsremaining,
                        );
                        continue;
                    }
                    // DoBuffTic SE_InterruptCasting: a cast in progress (not one castable while stunned)
                    // may break on every tic
                    if effect == INTERRUPT_CASTING {
                        let casting = self
                            .entity
                            .mob_ref(id)
                            .and_then(|m| m.casting.active.as_ref())
                            .map(|c| c.spell.cast_not_standing);
                        if casting == Some(false)
                            && self.roll_percent(i64::from(entry.formula.base_value[i]))
                        {
                            self.interrupt_active_spell(id);
                        }
                        continue;
                    }
                    // DoBuffTic SE_LocateCorpse: a client faces its closest corpse each tic, and (the case has no
                    // break upstream) goes on into the distance removal check below
                    if effect == crate::spell_corpse::SE_LOCATE_CORPSE
                        && self.entity.clients.contains_key(&id)
                    {
                        self.locate_corpse(id);
                    }
                    // DoBuffTic SE_DistanceRemoval: the buff fades when its target has moved too far from where
                    // it was hit
                    if effect == 441 || effect == crate::spell_corpse::SE_LOCATE_CORPSE {
                        let far = self.combat_body(id).is_some_and(|b| {
                            let d = |p: f32, at: i32| (p as i32 - at).pow(2);
                            d(b.pos[0], buff.row.caston_x)
                                + d(b.pos[1], buff.row.caston_y)
                                + d(b.pos[2], buff.row.caston_z)
                                > entry.formula.base_value[i].pow(2)
                        });
                        if far
                            && self
                                .entity
                                .mob_ref(id)
                                .is_some_and(|m| m.buffs.stats.distance_removal)
                            && !self.try_fade_effect(id, slot)
                        {
                            self.fade_spell_buff(id, slot);
                        }
                        continue;
                    }
                    // DoBuffTic SE_Duration_HP_Pct / _Mana_Pct / _Endurance_Pct
                    if matches!(effect, 524..=526) {
                        let (base, max) = (entry.formula.base_value[i], entry.formula.max_value[i]);
                        if effect == 524 {
                            let mut amt =
                                self.mob_hp(id).map_or(0, |(_, m)| m) * i64::from(base) / 100;
                            amt = amt.abs();
                            if max != 0 && amt > i64::from(max) {
                                amt = i64::from(max);
                            }
                            // Damage(this, amt, 0, SkillEvocation, false): not a tic (`iBuffTic` is false), so the update goes out at once
                            if base < 0 {
                                Box::pin(self.self_damage(id, amt)).await;
                            } else {
                                Box::pin(self.spell_hit_points(id, id, amt, entry.id, false)).await;
                            }
                        } else {
                            self.pct_resource_effect(id, effect, base, max);
                        }
                        continue;
                    }
                    // DoBuffTic SE_AddHateOverTimePct
                    if effect == crate::spell_rest::SE_ADD_HATE_OVER_TIME_PCT {
                        self.add_hate_pct(buff.caster, id, entry.formula.base_value[i]);
                        continue;
                    }
                    // DoBuffTic SE_WipeHateList: not for a mesmerize spell
                    if effect == 63 {
                        if !entry.formula.effect_id.contains(&31) {
                            self.wipe_hate_effect(
                                buff.caster,
                                id,
                                i64::from(entry.formula.base_value[i]),
                            );
                        }
                        continue;
                    }
                    if !matches!(effect, se::CURRENT_HP | HEAL_OVER_TIME | 192 | 334) {
                        continue;
                    }
                    if effect == se::CURRENT_HP
                        && entry.limit_value[i] != 0
                        && !self.pass_cast_restriction(id, entry.limit_value[i])
                    {
                        continue;
                    }
                    // DoBuffTic passes no caster for a heal over time or a hate tic (spell_effects.cpp:3968, 4009)
                    let tic_caster = caster
                        .as_deref()
                        .filter(|_| !matches!(effect, HEAL_OVER_TIME | 192));
                    let amount = self.rules.f().calc_spell_effect_value(
                        &target,
                        &self.rules.formula,
                        entry.id,
                        &entry.formula,
                        i as i32,
                        EffectArgs {
                            caster_level: i32::from(buff.row.caster_level),
                            instrument_mod: buff.instrument_mod(),
                            caster: tic_caster,
                            buff_caster: tic_caster,
                            ticsremaining: buff.row.ticsremaining,
                        },
                        &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
                    );
                    // SE_Hate in a buff: the hate of every tic
                    if effect == 192 {
                        self.hate_effect(buff.caster, id, amount);
                        continue;
                    }
                    // DoBuffTic SE_BardAEDot: a mover takes nothing (unless Spells:PreNerfBardAEDoT), nor does an
                    // invulnerable or divinely protected target; the amount damages (with the caster's hate) or heals
                    if effect == 334 {
                        let moving = self.entity.mob_ref(id).is_some_and(|m| m.moving);
                        let protected =
                            self.entity.mob_ref(id).is_some_and(|m| m.buffs.divine_aura)
                                || self.entity.npcs.get(&id).is_some_and(|n| n.invulnerable)
                                || self.entity.clients.get(&id).is_some_and(|c| c.gminvul);
                        if (self.rules.b("Spells:PreNerfBardAEDoT") || !moving) && !protected {
                            // DoBuffTic: the tic's hate is the amount, but for a feigned client
                            if amount < 0 {
                                self.tick_hate(buff.caster, id, -amount);
                            }
                            Box::pin(self.spell_hit_points(
                                buff.caster,
                                id,
                                amount,
                                entry.id,
                                true,
                            ))
                            .await;
                        }
                        continue;
                    }
                    // a positive SE_CurrentHP in a buff is a regeneration: the regen bonus heals it, not the tick
                    if effect == se::CURRENT_HP && amount > 0 {
                        continue;
                    }
                    // DoBuffTic SE_CurrentHP: a detrimental buff's caster has the amount (before its focuses) as hate on the target,
                    // but a feigned client; the damage that follows adds none
                    if effect == se::CURRENT_HP
                        && amount < 0
                        && caster.is_some()
                        && entry.formula.detrimental
                    {
                        self.tick_hate(buff.caster, id, -amount);
                    }
                    // GetActDoTDamage / GetActSpellHealing for the tick
                    let amount = if amount < 0 {
                        self.act_dot_damage(buff.caster, &entry, amount, id)
                    } else if amount > 0 {
                        self.act_spell_healing_ex(buff.caster, &entry, amount, id, true)
                    } else {
                        amount
                    };
                    if effect == se::CURRENT_HP && amount < 0 && caster.is_some() {
                        Box::pin(self.resource_tap(buff.caster, -amount, &entry)).await;
                    }
                    if (effect == se::CURRENT_HP && (amount > 0 || caster.is_some()))
                        || (effect == HEAL_OVER_TIME && amount > 0)
                    {
                        Box::pin(self.spell_hit_points(buff.caster, id, amount, entry.id, true))
                            .await;
                    }
                    if self.spell_mob(id).is_none() {
                        break;
                    }
                }
                // DoBuffTic ends: `if (degenerating_effects) CalcBonuses();`, before BuffProcess counts this buff down
                if !skip && self.has_degenerating_buff(id) {
                    self.recalculate_buffs(id);
                }
                // `BuffProcess` goes on to the next slot when `DoBuffTic` removed the buff (spell_effects.cpp:3848-3850),
                // so the slot keeps its refresh flag
                if self
                    .buffs_mut(id)
                    .is_none_or(|b| b.slots.get(slot).is_none_or(Option::is_none))
                {
                    continue;
                }
                let suspended = self
                    .zone
                    .as_ref()
                    .is_some_and(|z| z.newzone_data.suspend_buffs != 0);
                let skip = matches!(entry.formula.buff_duration_formula, 50 | 51)
                    || buff.row.ticsremaining == crate::quest_act::PERMANENT_BUFF_DURATION
                    || (suspended && entry.suspendable);
                if !skip
                    && let Some(buffs) = self.buffs_mut(id)
                    && let Some(b) = buffs.slots.get_mut(slot).and_then(Option::as_mut)
                {
                    b.row.ticsremaining -= 1;
                    let expired = b.row.ticsremaining < 0;
                    buffs.mark_dirty();
                    if expired {
                        self.fade_spell_buff(id, slot);
                    }
                }
                // BuffProcess: a client is told the duration of a buff whose duration it cannot work out
                // (`UpdateClient`, set by AddBuff): `SendBuffDurationPacket`
                let pending = self.entity.clients.get_mut(&id).and_then(|c| {
                    let at = c.buffs.update_client.iter().position(|&s| s == slot)?;
                    c.buffs.update_client.swap_remove(at);
                    c.buffs.slots.get(slot).cloned().flatten()
                });
                if let Some(b) = pending {
                    self.queue_buff_packet(id, slot, &b, false);
                }
            }
            if let Some(c) = self.entity.clients.get_mut(&id).filter(|c| !c.combat.dead) {
                c.mob.buffs.fill_profile(&mut c.pp);
            }
        }
    }
}

/// `Mob::CalcMaxHP` for an NPC: its base hit points and item HP, the percent change of SE 214, then the
/// flat change of SE 69 (`NPC::CalcBonuses`). The hit points are held to the new maximum (`Mob::SetHP`).
pub(crate) fn npc_calc_max_hp(n: &mut crate::npc::Npc) {
    let item = n.item_bonuses.as_deref();
    let spell = &n.mob.buffs.stats;
    let aa = n.aa.as_ref().map(|a| &a.bonuses);
    let mut max = n.npc_type.max_hp + item.map_or(0, |b| b.hp);
    let pct = spell.percent_max_hp_change
        + item.map_or(0, |b| b.percent_max_hp_change)
        + aa.map_or(0, |b| b.percent_max_hp_change);
    max += (max as f32 * (pct as f32 / 10000.0)) as i64;
    max += spell.flat_max_hp_change
        + item.map_or(0, |b| b.flat_max_hp_change)
        + aa.map_or(0, |b| b.flat_max_hp_change);
    n.mob.max_hp = max;
    n.mob.current_hp = n.mob.current_hp.min(max);
}

/// `IsManaTapSpell`: SE_CurrentMana on a tap target (ST_Tap, 13)
pub(crate) fn is_mana_tap(entry: &SpellData) -> bool {
    entry.formula.target_type == 13 && entry.formula.effect_id.contains(&se::CURRENT_MANA)
}

/// `IsDistanceModifierSpell`
pub(crate) fn is_distance_modifier_spell(entry: &SpellData) -> bool {
    let e = &entry.extra.ints;
    e.max_dist > e.min_dist && (e.max_dist_mod != 0.0 || e.min_dist_mod != 0.0)
}

impl Server {
    /// `CalcSpellPowerDistanceMod` on the mobs a cast picked (SpellFinished, AESpell): a single target by its
    /// distance from the caster, the targets of an area spell by theirs from its center.
    pub(crate) fn note_distance_mods(
        &mut self,
        caster: u16,
        center: u16,
        entry: &SpellData,
        targets: &[u16],
    ) {
        if !is_distance_modifier_spell(entry) {
            return;
        }
        let single = crate::spell_targets::cast_action(entry.formula.target_type, entry.range)
            == crate::spell_targets::CastAction::Single;
        let Some(origin) = self.mob_pos(if single { caster } else { center }) else {
            return;
        };
        for &t in targets {
            let Some(p) = self.mob_pos(t) else {
                continue;
            };
            let d2: f32 = (0..3).map(|k| (p[k] - origin[k]).powi(2)).sum();
            let m = spell_power_distance_mod(entry, d2.sqrt());
            if let Some(mob) = self.entity.mob_mut(t) {
                mob.spell_power_distance_mod = m;
            }
        }
    }
}

/// `Mob::CalcSpellPowerDistanceMod`: for a distance modifier spell (`IsDistanceModifierSpell`), the percent of its
/// effect values at `distance`: from the min distance mod to the max one along the clamped distance (0: no change).
pub(crate) fn spell_power_distance_mod(entry: &SpellData, distance: f32) -> i32 {
    if !is_distance_modifier_spell(entry) {
        return 0;
    }
    let e = &entry.extra.ints;
    let d = distance.clamp(e.min_dist, e.max_dist);
    let m = e.min_dist_mod
        + (d - e.min_dist) * ((e.max_dist_mod - e.min_dist_mod) / (e.max_dist - e.min_dist));
    (m * 100.0) as i32
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;

    /// `Mob::CalcBonuses` on a buff change: the client's stats (the stats window, tradeskill and attack
    /// rating reads) follow a buff landing and fading at once, not at the next tic.
    #[tokio::test]
    async fn a_buff_refreshes_the_clients_stats_at_once() {
        let (mut s, client, _npc) = zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().pp.STR = 75;
        s.spells.insert_for_test(spell(4500, 4, 20, 10, false));
        assert!(s.spell_on_target(client, client, 4500).await);
        assert_eq!(s.entity.clients[&client].vitals.stats[0], 95);
        let slot = s.entity.clients[&client]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 4500))
            .unwrap();
        s.fade_spell_buff(client, slot);
        assert_eq!(s.entity.clients[&client].vitals.stats[0], 75);
    }

    /// `Mob::BuffFadeNonPersistDeath` of an NPC: its buffs that do not persist through death fade too.
    #[tokio::test]
    async fn an_npcs_non_persistent_buffs_fade() {
        let (mut s, client, npc) = zone_fixture();
        s.spells.insert_for_test(spell(4300, 4, 20, 10, false));
        assert!(s.spell_on_target(client, npc, 4300).await);
        let has = |s: &Server| {
            s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 4300)
        };
        assert!(has(&s));
        s.fade_non_persist_buffs(npc);
        assert!(!has(&s));
    }

    /// `Mob::AddBuff` stores persistant_buff 0 for every spell (`Buff:IsPersistentBuff` is false); death keeps a buff by
    /// `IsPersistDeathSpell` of its spell: the persist-death one stays, the plain one fades.
    #[tokio::test]
    async fn a_persist_death_buff_survives_death_but_is_not_persistent() {
        let (mut s, client, npc) = zone_fixture();
        let mut keeps = spell(4301, 4, 20, 10, false);
        keeps.persist_death = true;
        s.spells.insert_for_test(keeps);
        s.spells.insert_for_test(spell(4302, 5, 20, 10, false));
        assert!(s.spell_on_target(client, npc, 4301).await);
        assert!(s.spell_on_target(client, npc, 4302).await);
        let slot_of = |s: &Server, id: u16| {
            s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == id))
        };
        for id in [4301u16, 4302] {
            let slot = slot_of(&s, id).expect("the buff landed");
            assert_eq!(
                s.quest_mob_get(npc, "Buff:IsPersistentBuff", [slot as f64, 0.0]),
                Some(0.0)
            );
        }
        s.fade_non_persist_buffs(npc);
        assert!(slot_of(&s, 4301).is_some(), "the persist-death buff stays");
        assert!(slot_of(&s, 4302).is_none(), "the plain buff fades");
    }

    /// `Mob::BuffFadeNonPersistDeath` keeps a beneficial illusion only with `IllusionPersistence` above 1 (or the rule): the buff's own
    /// `persistant_buff` flag, which `SetIllusion` sets under any persistence, is not read (spells.cpp:4827-4840). Before, an
    /// illusion with persistence 1 survived death.
    #[tokio::test]
    async fn an_illusion_survives_death_only_with_persistence_above_one() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        for (persistence, stays) in [(1, false), (2, true)] {
            let (mut s, client, _npc) = zone_fixture();
            let mut ill = spell(4303, 58, 0, 10, false);
            ill.formula.good_effect = 1;
            s.spells.insert_for_test(ill);
            s.entity
                .clients
                .get_mut(&client)
                .unwrap()
                .aa
                .bonuses
                .illusion_persistence = persistence;
            let b = s.buffs_mut(client).unwrap();
            b.slots.resize_with(6, || None);
            b.slots[0] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: 4303,
                    caster_level: 30,
                    ticsremaining: 50,
                    persistent: 1,
                    ..Default::default()
                },
                caster: client,
            });
            s.fade_non_persist_buffs(client);
            let has = s
                .buffs_mut(client)
                .is_some_and(|b| b.slots.iter().flatten().any(|b| b.row.spell_id == 4303));
            assert_eq!(has, stays, "persistence {persistence}");
        }
    }

    /// `Client::GetSTR` for a script: the stat with the spell bonuses (CalcSTR), not only base and items.
    #[tokio::test]
    async fn a_scripts_strength_counts_a_strength_buff() {
        let (mut s, client, _npc) = zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().pp.STR = 75;
        let before = s.lua_client_stat(client, 0);
        assert_eq!(before, 75);
        s.spells.insert_for_test(spell(4100, 4, 20, 10, false));
        assert!(s.spell_on_target(client, client, 4100).await);
        assert_eq!(s.lua_client_stat(client, 0), before + 20);
    }

    pub(crate) fn spell(
        id: u16,
        effect: i32,
        value: i32,
        duration: u32,
        detrimental: bool,
    ) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), id);
        spell.short_buff = false; // the row default (-1) is a short buff
        spell.formula.effect_id = [254; 12];
        spell.formula.effect_id[0] = effect;
        spell.formula.formula[0] = 100;
        spell.formula.base_value[0] = value;
        spell.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        spell.formula.buff_duration = duration;
        spell.formula.detrimental = detrimental;
        spell.formula.resist_type = 0;
        spell
    }

    /// A mana effect (SE_CurrentMana, a mana tap) is `Mob::SetMana` in `Mob::SpellEffect` (mob.h:671, not virtual): it
    /// reports nothing at once; `CheckManaEndUpdate` (OP_ManaUpdate, OP_EnduranceUpdate and an OP_ManaChange whose spell is
    /// `casting_spell_id`) follows with the next `mana_timer` tick. Before, the effect reported at once.
    #[tokio::test]
    async fn a_mana_effect_reports_with_the_timer_and_not_at_once() {
        let (mut s, caster, _npc) = zone_fixture();
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.max_mana = 100;
        c.mana = 10;
        c.casting.finishing_spell = 777;
        c.outbox.clear();
        s.change_spell_mana(caster, 20);
        let c = s.entity.clients.get_mut(&caster).unwrap();
        assert_eq!(c.mana, 30);
        assert!(
            c.outbox
                .iter()
                .all(|(o, _)| *o != OP_ManaChange && *o != OP_ManaUpdate)
        );
        c.check_mana_end_update();
        let (_, p) = c.outbox.iter().find(|(o, _)| *o == OP_ManaChange).unwrap();
        assert_eq!(u32::from_le_bytes(p[8..12].try_into().unwrap()), 777);
    }

    /// `Mob::SpellOnTarget`: when `SpellEffect` returns false (a buff that cannot stack) the landing stops: an AA cast
    /// tells the caster "Your spell did not take hold." (SPELL_NO_HOLD, 263) and no second action or zero damage packet
    /// goes out. Before, the zone sent both as if the spell had landed, and no message.
    #[tokio::test]
    async fn a_buff_that_does_not_stack_stops_the_landing_and_an_aa_cast_says_so() {
        let (mut s, caster, _npc) = zone_fixture();
        let strong = spell(990, 1, 100, 100, false);
        let weak = spell(991, 1, 5, 15, false);
        for sp in [&strong, &weak] {
            s.spells.insert_for_test(sp.clone());
        }
        s.add_spell_buff(
            caster,
            &strong,
            Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 990,
                    ticsremaining: 100,
                    caster_level: 10,
                    ..Default::default()
                },
                caster,
            },
        )
        .unwrap();
        let m = s.spell_mob(caster).unwrap();
        for (aa, says) in [(0, false), (7, true)] {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.casting.finishing_aa = aa;
            c.outbox.clear();
            s.land_spell(caster, caster, &m, &weak).await;
            let out = &s.entity.clients[&caster].outbox;
            let told = out
                .iter()
                .any(|(op, p)| *op == OP_SimpleMessage && p[..4] == 263u32.to_le_bytes());
            assert_eq!(told, says, "aa {aa}");
            assert!(
                !out.iter().any(|(op, _)| *op == OP_Damage),
                "no zero damage packet"
            );
        }
    }

    /// `Mob::AddBuff` sets `UpdateClient` on a buff with hit numbers (or a lengthened duration); the next `BuffProcess`
    /// sends the client the buff's duration (`Client::SendBuffDurationPacket`, an OP_Buff of effect_type 2, not a fade)
    /// and clears the flag. Before, a RoF2 client was never sent one.
    #[tokio::test]
    async fn a_buff_with_hit_numbers_is_sent_its_duration_at_the_next_buff_pass() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut sp = spell(995, 1, 5, 100, false);
        sp.numhits = 10;
        s.spells.insert_for_test(sp.clone());
        let c = &mut s.entity.clients.get_mut(&caster).unwrap();
        c.outbox.clear();
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &m, &sp).await;
        let duration = |s: &crate::Server| {
            s.entity.clients[&caster]
                .outbox
                .iter()
                .filter(|(op, p)| {
                    *op == OP_Buff
                        && pod::read::<eq_rof2::structs::emu::SpellBuffPacket_Struct>(p).is_ok_and(
                            |b| {
                                // SendBuffDurationPacket carries the hits left
                                b.bufffade == 0 && b.buff.spellid == 995 && b.buff.num_hits == 10
                            },
                        )
                })
                .count()
        };
        assert_eq!(duration(&s), 0, "not at once");
        // landed again before the pass: `UpdateClient` is a flag of the slot, not a queue
        s.land_spell(caster, caster, &m, &sp).await;
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert_eq!(duration(&s), 1);
        crate::timer::set_for_test(12002);
        s.process_spell_ticks().await;
        assert_eq!(duration(&s), 1, "once");
    }

    /// `Mob::AddBuff` (spells.cpp:3751) also sets `UpdateClient` on a buff that lasts more than a tic longer than the
    /// spell's own formula gives (a focus lengthened it); one of the normal length is not sent again.
    #[tokio::test]
    async fn only_a_lengthened_buff_is_sent_its_duration_at_the_next_buff_pass() {
        // formula 11 at level 30: (30 + 3) * 30, capped by the spell's 100 tics
        for (tics, sent) in [(100, vec![]), (101, vec![]), (102, vec![101])] {
            let (mut s, caster, _npc) = zone_fixture();
            let mut sp = spell(995, 1, 5, 100, false);
            sp.formula.buff_duration_formula = 11;
            sp.formula.buff_duration = 100;
            s.spells.insert_for_test(sp.clone());
            let buff = crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 995,
                    caster_level: 30,
                    ticsremaining: tics,
                    ..Default::default()
                },
                caster,
            };
            s.add_spell_buff(caster, &sp, buff).unwrap();
            s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
            for pass in [6001, 12002] {
                crate::timer::set_for_test(pass);
                s.process_spell_ticks().await;
            }
            let durations: Vec<i32> = s.entity.clients[&caster]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_Buff)
                .filter_map(|(_, p)| {
                    pod::read::<eq_rof2::structs::emu::SpellBuffPacket_Struct>(p).ok()
                })
                .map(|b| b.buff.duration)
                .collect();
            assert_eq!(durations, sent, "{tics} tics");
        }
    }

    /// An NPC's tic timer runs from its spawn (`NPC::Process`, npc.cpp:620): its first buff waits for the next tic.
    #[tokio::test]
    async fn an_npcs_first_buff_waits_for_its_tic() {
        let (mut s, caster, npc) = zone_fixture();
        let buff = spell(996, 2, 5, 100, false);
        s.spells.insert_for_test(buff.clone());
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &m, &buff).await;
        let left = |s: &Server| s.entity.npcs[&npc].buffs.slots[0].clone();
        let tics = left(&s).unwrap().row.ticsremaining;
        crate::timer::set_for_test(8000);
        s.process_spell_ticks().await;
        assert_eq!(left(&s).unwrap().row.ticsremaining, tics);
        crate::timer::set_for_test(12002);
        s.process_spell_ticks().await;
        assert_eq!(left(&s).unwrap().row.ticsremaining, tics - 1);
    }

    /// `Buffs_Struct::UpdateClient` is the slot's and `Mob::BuffFadeBySlot` leaves it: a flagged buff that fades before
    /// the pass hands the refresh to the next buff in its slot, whatever that one's duration.
    #[tokio::test]
    async fn the_refresh_flag_of_a_faded_buff_stays_with_its_slot() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut hits = spell(995, 1, 5, 100, false);
        hits.numhits = 10;
        let plain = spell(996, 2, 5, 100, false);
        s.spells.insert_for_test(hits.clone());
        s.spells.insert_for_test(plain.clone());
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &m, &hits).await;
        s.fade_spell_buff(caster, 0);
        s.land_spell(caster, caster, &m, &plain).await;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        let refreshed: Vec<(u32, u32)> = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Buff)
            .filter_map(|(_, p)| pod::read::<eq_rof2::structs::emu::SpellBuffPacket_Struct>(p).ok())
            .map(|b| (b.buff.spellid, b.slotid))
            .collect();
        assert_eq!(refreshed, [(996, 0)]);
    }

    /// `Mob::BuffProcess` (spell_effects.cpp:3848-3850): a flagged buff that its own tic removes (a distance removal)
    /// is left before the flag is read, so the next buff in the slot is refreshed.
    #[tokio::test]
    async fn the_refresh_flag_of_a_buff_gone_in_its_tic_stays_with_its_slot() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut leash = spell(997, 441, 10, 100, false);
        leash.numhits = 10;
        let plain = spell(996, 2, 5, 100, false);
        s.spells.insert_for_test(leash.clone());
        s.spells.insert_for_test(plain.clone());
        let m = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &m, &leash).await;
        s.entity.clients.get_mut(&caster).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(s.entity.clients[&caster].buffs.slots[0].is_none(), "gone");
        s.land_spell(caster, caster, &m, &plain).await;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        crate::timer::set_for_test(12002);
        s.process_spell_ticks().await;
        let refreshed: Vec<u32> = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Buff)
            .filter_map(|(_, p)| pod::read::<eq_rof2::structs::emu::SpellBuffPacket_Struct>(p).ok())
            .map(|b| b.buff.spellid)
            .collect();
        assert_eq!(refreshed, [996]);
    }

    /// `Mob::SpellFinished` ends a client caster's cast of a spell with hit numbers (`spells[spell_id].hit_number`) by
    /// sending the caster's own buff of it again (`Client::SendBuffNumHitPacket`, a one entry OP_BuffCreate): the hit
    /// count shows in the buff window. Before, only a hit that used one up sent it.
    #[tokio::test]
    async fn a_spell_with_hit_numbers_resends_the_casters_buff_with_its_hits() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut sp = spell(995, 1, 5, 100, false);
        sp.formula.target_type = 6;
        sp.numhits = 10;
        sp.numhits_type = 6;
        sp.formula.effect_id[1] = 162;
        sp.formula.base_value[1] = 100;
        sp.formula.max_value[1] = 100;
        sp.formula.effect_id[2] = 373;
        let sp = std::sync::Arc::new(sp);
        s.spells.insert_for_test((*sp).clone());
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.spell_finished(caster, caster, &sp).await;
        let single: Vec<_> = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, p)| {
                // BuffIcon_Struct: all_buffs 0 is the packet of one buff
                *op == OP_BuffCreate
                    && pod::read::<eq_rof2::structs::emu::BuffIcon_Struct>(p)
                        .is_ok_and(|h| h.all_buffs == 0 && h.count == 1)
            })
            .collect();
        assert_eq!(single.len(), 1);
    }

    /// SpellFinished -> SpellOnTarget(.., use_resist_adjust = true, resist_difficulty): a single target spell between
    /// two players is resisted with its resist_difficulty, not pvp_resist_base. Before, a player's nuke on a player
    /// used pvp_resist_base (here: always resisted).
    #[tokio::test]
    async fn a_players_nuke_on_a_player_uses_its_resist_difficulty() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 500;
        c.max_hp = 500;
        c.position = [1.0; 4];
        c.pp.pvp = 1;
        let victim = s.entity.add_client(c);
        s.entity.clients.get_mut(&caster).unwrap().pp.pvp = 1;
        let mut nuke = spell(370, 0, -50, 0, true);
        nuke.formula.resist_type = 1; // magic
        nuke.formula.resist_difficulty = -1000;
        nuke.formula.pvp_resist_base = 1000;
        s.spells.insert_for_test(nuke.clone());
        s.spell_finished(caster, victim, &Arc::new(nuke)).await;
        assert!(
            s.entity.clients[&victim].current_hp < 500,
            "the nuke landed"
        );
    }

    /// `ResistSpell`: a target with CastingFromRangeImmunity resists fully only a caster out of its combat range
    /// (spells.cpp:5295-5301); before, the caster's range was never set and the spell always resisted.
    #[tokio::test]
    async fn casting_from_range_immunity_resists_only_from_out_of_combat_range() {
        for (distance, lands) in [(2.0, true), (500.0, false)] {
            let (mut s, caster, npc) = zone_fixture();
            let mut nuke = spell(371, 79, -50, 0, true);
            nuke.formula.resist_type = 1;
            nuke.formula.resist_difficulty = -1000;
            nuke.formula.target_type = 5;
            s.spells.insert_for_test(nuke);
            let at = s.entity.npcs[&npc].position;
            s.entity.clients.get_mut(&caster).unwrap().position =
                [at[0], at[1] + distance, at[2], 0.0];
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            std::sync::Arc::make_mut(&mut n.npc_type).special_abilities = "26,1".into();
            n.ai.special[26] = 1;
            n.sync_special_abilities();
            s.spell_on_target(caster, npc, 371).await;
            assert_eq!(s.entity.npcs[&npc].current_hp < 100, lands, "at {distance}");
        }
    }

    /// `SpellOnTarget`: an invulnerable mob and one under Divine Aura are not affected by any spell, good or bad, except the aura
    /// holder's own `cast_not_standing` spell (spells.cpp:4086-4113); the client caster is told.
    #[tokio::test]
    async fn an_invulnerable_or_divine_aura_target_takes_no_spell() {
        // (invulnerable, divine aura on the target, detrimental, lands)
        for (invul, aura, detrimental, lands) in [
            (false, false, true, true),
            (true, false, true, false),
            (false, true, true, false),
            (false, true, false, false),
            // invulnerable under Divine Aura: the aura's own rule lets the spell through (`GetInvul && !DivineAura` is false)
            (true, true, true, false),
        ] {
            let (mut s, caster, npc) = zone_fixture();
            let mut sp = spell(372, 79, if detrimental { -50 } else { 50 }, 0, detrimental);
            sp.formula.target_type = 5;
            s.spells.insert_for_test(sp);
            s.entity.npcs.get_mut(&npc).unwrap().current_hp = 60;
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.invulnerable = invul;
            n.buffs.divine_aura = aura;
            s.spell_on_target(caster, npc, 372).await;
            assert_eq!(
                s.entity.npcs[&npc].current_hp != 60,
                lands,
                "invul {invul} aura {aura} detrimental {detrimental}"
            );
            if !lands {
                assert!(
                    s.entity.clients[&caster]
                        .outbox
                        .iter()
                        .any(|(_, b)| String::from_utf8_lossy(b).contains("invulnerable")),
                    "the caster is told"
                );
            }
        }
    }

    /// A charm on a charm-immune NPC, or on one over its level with `CharmAggroOverLevel`, puts the charm's `CheckAggroAmount` on the
    /// caster's hate on top of the initial bonus, not 1 (spells.cpp:5156-5167, :5185-5189); over its level without the rule it is 1.
    #[tokio::test]
    async fn a_charm_on_an_immune_or_over_level_npc_draws_the_charms_aggro() {
        // (charm immune, level limit, CharmAggroOverLevel, hate on top of the initial bonus)
        for (immune, limit, over_rule, whole) in [
            (true, 0, false, true),
            (false, 5, true, true),
            (false, 5, false, false),
        ] {
            let (mut s, caster, npc) = zone_fixture();
            s.rules.set(
                "Spells:CharmAggroOverLevel",
                if over_rule { "true" } else { "false" },
            );
            let mut charm = spell(373, 22, 10, 50, true);
            charm.formula.target_type = 5;
            charm.formula.max_value[0] = limit;
            s.spells.insert_for_test(charm.clone());
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_hp = 1000;
            n.current_hp = 1000;
            if immune {
                n.ai.special[14] = 1;
                std::sync::Arc::make_mut(&mut n.npc_type).special_abilities = "14,1".into();
                n.sync_special_abilities();
            }
            let aggro = s.check_aggro_amount(caster, &charm, npc, false);
            assert!(aggro > 20, "the charm's own amount: {aggro}");
            s.spell_on_target(caster, npc, 373).await;
            let initial = i64::from(s.rules.i("Aggro:InitialAggroBonus"));
            let hate = s.entity.npcs[&npc].combat.hate.hate_of(caster);
            assert_eq!(
                hate,
                initial + if whole { aggro } else { 1 },
                "immune {immune} limit {limit} rule {over_rule}"
            );
        }
    }

    /// The charm level limit is for a caster that is no NPC (`!caster->IsNPC()`, spells.cpp:5176): a client, and a bot; an NPC charms
    /// what it likes. An over level charm of a bot adds the bot to the target's hate list.
    #[tokio::test]
    async fn a_bots_charm_has_the_level_limit_a_plain_npcs_does_not() {
        let (mut s, _caster, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        let mut charm = spell(373, 22, 10, 50, true);
        charm.formula.target_type = 5;
        charm.formula.max_value[0] = 5;
        s.spells.insert_for_test(charm.clone());
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.mob.level = 20;
        n.max_hp = 1000;
        n.current_hp = 1000;
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&other).unwrap().current_hp = 100;
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        assert!(s.charm_allowed(other, npc, &charm), "a plain NPC");
        assert!(
            !s.charm_allowed(bot, npc, &charm),
            "a bot, a level 20 target over the limit 5"
        );
        assert!(
            s.entity.npcs[&npc].combat.hate.contains(bot),
            "and it is hated"
        );
    }

    /// The heal aggro walks the NPC list (no bots or mercs in it, entity.cpp:768, :3794) and skips `IsPet()`, which a swarm pet is not:
    /// a bot, a merc or a pet fighting the healed one draws no heal aggro on the healer, a plain NPC and a swarm pet do.
    #[tokio::test]
    async fn heal_aggro_skips_bots_and_pets_but_not_swarm_pets() {
        let (mut s, healer, patient) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let mut merc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        merc.merc = Some(Box::default());
        let merc = s.add_npc(merc);
        let mut foes = vec![bot, merc];
        // (the pet is the patient's: a pet of the healer would be refused by `hate_refused` whatever the filter does)
        for (kind, owner) in [
            (None, healer),
            (Some(crate::pets::pet_type::NORMAL), patient),
            (Some(crate::pets::pet_type::SWARM), healer),
        ] {
            let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.pet = kind.map(|k| crate::pets::PetState::new(owner, vec![], k, 0, 0));
            foes.push(s.add_npc(n));
        }
        for &f in &foes {
            s.entity.npcs.get_mut(&f).unwrap().current_hp = 100;
            s.entity
                .npcs
                .get_mut(&f)
                .unwrap()
                .combat
                .hate
                .add(patient, 100, 0);
        }
        // (a roll of half of the time keeps each foe out)
        for _ in 0..40 {
            s.add_heal_aggro(patient, healer, 50);
        }
        let drew = |f: u16| s.entity.npcs[&f].combat.hate.contains(healer);
        assert!(!drew(foes[0]), "a bot");
        assert!(!drew(foes[1]), "a merc");
        assert!(drew(foes[2]), "a plain NPC");
        assert!(!drew(foes[3]), "a pet");
        assert!(drew(foes[4]), "a swarm pet");
    }

    /// A Bind Sight buff is the caster's, wherever the spell is aimed (`caster->AddBuff(caster, spell_id)`, spell_effects.cpp:109-113),
    /// unless the cast has a level override, which buffs the target (:89-96); the cast counts as taken (spells.cpp:2590).
    #[tokio::test]
    async fn a_bind_sight_buff_goes_on_the_caster() {
        for (overridden, on_caster) in [(false, true), (true, false)] {
            let (mut s, caster, _npc) = zone_fixture();
            // the caster's own pet: a beneficial spell may be cast at it
            let mut pet = Npc::new(
                Arc::new(NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    level: 10,
                    ..Default::default()
                }),
                0,
                [1.0, 1.0, 0.0, 0.0],
                None,
            );
            pet.pet = Some(crate::pets::PetState::new(
                caster,
                b"Owner".to_vec(),
                crate::pets::pet_type::NORMAL,
                0,
                0,
            ));
            let pet = s.add_npc(pet);
            let mut sp = spell(374, 73, 1, 50, false);
            sp.formula.good_effect = 1;
            // a spell of level 1 for every class: the pet is not too low for the buff (`CheckSpellLevelRestriction`)
            sp.formula.classes = [1; 16];
            sp.formula.target_type = 5;
            sp.range = 200.0;
            s.spells.insert_for_test(sp.clone());
            s.entity.clients.get_mut(&caster).unwrap().position = [1.0, 6.0, 0.0, 0.0];
            s.buffs_mut(caster).unwrap().slots.resize_with(25, || None);
            s.buffs_mut(pet).unwrap().slots.resize_with(25, || None);
            if overridden {
                s.proc_level_override = 5;
            }
            s.spell_finished(caster, pet, &std::sync::Arc::new(sp))
                .await;
            let has = |s: &Server, who: u16| {
                s.entity
                    .mob_ref(who)
                    .unwrap()
                    .buffs
                    .slots
                    .iter()
                    .flatten()
                    .any(|b| b.row.spell_id == 374)
            };
            assert_eq!(
                has(&s, caster),
                on_caster,
                "override {overridden}: the caster"
            );
            assert_eq!(
                has(&s, pet),
                !on_caster,
                "override {overridden}: the target"
            );
            assert!(
                !s.spell_finished_false,
                "the cast took hold (override {overridden})"
            );
        }
    }

    pub(crate) fn zone_fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.rules.set("Spells:RootBreakCheckChance", "0");
        s.rules.set("Spells:FearBreakCheckChance", "0");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 20;
        c.mana = 50;
        // Client::SetMana holds the mana to the maximum
        c.max_mana = 1000;
        let caster = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                // a mobile NPC: a run speed of 0 roots it for good
                runspeed: 1.25,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ));
        (s, caster, npc)
    }

    /// `MoveToCommand` calls `EntityList::ProcessMove` on every step (mob_movement_manager.cpp:244). Before, the
    /// areas of a walking NPC were asked only when an update went to the clients, at most every 5 s.
    #[tokio::test]
    async fn a_walking_npcs_areas_are_asked_every_step() {
        let (mut s, _, npc) = zone_fixture();
        s.quest_prox.areas.push(crate::quest_prox::Area {
            id: 1,
            kind: 0,
            min: [0.0; 3],
            max: [1.0; 3],
        });
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.position = [10.0, 0.0, 0.0, 0.0];
        n.mv.commands.push_back(crate::movement::Cmd::Move {
            kind: crate::movement::MoveKind::Move,
            x: 1000.0,
            y: 0.0,
            z: 0.0,
            mode: crate::movement::Mode::Running,
            started: false,
            last_sent_time: 0.0,
            last_sent_speed: 0,
            total_h_dist: 0.0,
            total_v_dist: 0.0,
            moved_since_correction: 0.0,
        });
        s.zone.as_mut().unwrap().spawns.frame_time = 0.05;
        for _ in 0..3 {
            s.movement_process();
        }
        let here = s.entity.npcs[&npc].position;
        assert!(here[0] > 12.0);
        assert_eq!(s.quest_prox.npc_last[&npc][0], here[0]);
    }

    /// `EvadeCombatCommand` (stuck behavior 3) fades the buffs, wipes the hate list and restores the health
    /// (mob_movement_manager.cpp:605). Before, the stuck NPC only healed and stayed engaged.
    #[tokio::test]
    async fn a_stuck_npc_that_evades_forgets_its_enemies() {
        let (mut s, caster, npc) = zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.hate.add(caster, 10, 0);
        n.combat.target = Some(caster);
        n.current_hp = 1;
        n.mv.commands.push_back(crate::movement::Cmd::EvadeCombat);
        s.movement_process();
        let n = &s.entity.npcs[&npc];
        assert!(n.combat.hate.is_empty() && n.combat.target.is_none());
        assert_eq!(n.current_hp, n.max_hp);
    }

    /// Lua mods' damage and spell hooks: `IsImmuneToSpell` keeps a spell from landing, `CommonDamage` sets a
    /// hit's damage, `HealDamage` a heal's amount and `CalcSpellEffectValue_formula` an effect's value (each with
    /// `ignore_default`); without it the zone's own numbers stand.
    #[tokio::test]
    async fn lua_mods_set_damage_heals_and_spell_immunity() {
        let (mut s, caster, npc) = zone_fixture();
        let dir = crate::quest::tests::mods_dir(
            "dmg",
            "function IsImmuneToSpell(e)
               if e.spell_id == 360 then return { ignore_default = true, return_value = true } end
             end
             function CommonDamage(e)
               if e.spell_id == 361 then
                 return { ignore_default = true, return_value = e.value + 2 + e.attacker:GetLevel() }
               end
             end
             function HealDamage(e) return { ignore_default = true, return_value = e.value * 2 } end
             function CalcSpellEffectValue_formula(e)
               if e.spell_id == 364 then
                 return { IgnoreDefault = true, ReturnValue = e.base_value * 3 + e.caster_level - 10 }
               end
             end",
        );
        crate::quest::tests::start_with_mods(&mut s, &dir);
        let mut nuke = spell(361, 0, -30, 0, true);
        nuke.formula.no_resist = 1;
        let mut immune = spell(360, 0, -30, 0, true);
        immune.formula.no_resist = 1;
        let mut other = spell(363, 0, -10, 0, true);
        other.formula.no_resist = 1;
        let heal = spell(362, 0, 5, 0, false);
        let mut tripled = spell(364, 0, -5, 0, true);
        tripled.formula.no_resist = 1;
        for sp in [&nuke, &immune, &other, &heal, &tripled] {
            s.spells.insert_for_test(sp.clone());
        }
        let hp = |s: &Server, id: u16| s.entity.mob_ref(id).unwrap().current_hp;
        // 30 + 2 + the caster's level 10
        s.land_spell(caster, npc, &sp_mob(&s, caster), &nuke).await;
        assert_eq!(hp(&s, npc), 100 - 42);
        s.land_spell(caster, npc, &sp_mob(&s, caster), &immune)
            .await;
        assert_eq!(hp(&s, npc), 58);
        s.land_spell(caster, npc, &sp_mob(&s, caster), &other).await;
        assert_eq!(hp(&s, npc), 48);
        s.land_spell(caster, caster, &sp_mob(&s, caster), &heal)
            .await;
        assert_eq!(hp(&s, caster), 30);
        // CalcSpellEffectValue_formula: the mod's value for the effect
        s.land_spell(caster, npc, &sp_mob(&s, caster), &tripled)
            .await;
        assert_eq!(hp(&s, npc), 33);
    }

    /// `Mob::CalcSpellPowerDistanceMod`: a distance modifier spell's values scale from its min distance mod to
    /// its max one along the distance (clamped), measured when the cast picks its targets: a single target from
    /// the caster (a nuke at half the range does 1.5 times its damage), an area spell's from its center. A spell
    /// that is no distance modifier clears the mod.
    #[tokio::test]
    async fn a_distance_modifier_spell_scales_with_the_distance() {
        let (mut s, caster, npc) = zone_fixture();
        let mut sp = spell(340, 0, -10, 0, true);
        sp.formula.no_resist = 1;
        let e = &mut sp.extra.ints;
        (e.min_dist, e.max_dist, e.min_dist_mod, e.max_dist_mod) = (0.0, 100.0, 1.0, 2.0);
        assert_eq!(spell_power_distance_mod(&sp, 50.0), 150);
        assert_eq!(spell_power_distance_mod(&sp, 500.0), 200);
        assert_eq!(
            spell_power_distance_mod(&spell(341, 0, -10, 0, true), 50.0),
            0
        );
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [50.0, 0.0, 0.0, 0.0];
        s.spells.insert_for_test(sp.clone());
        s.spell_finished(caster, npc, &Arc::new(sp.clone())).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 85);
        assert_eq!(s.entity.npcs[&npc].spell_power_distance_mod, 150);
        // an area spell centered on the NPC: a second NPC 25 from it takes 1.25 times, whatever the caster's distance
        let other = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [75.0, 0.0, 0.0, 0.0],
            None,
        ));
        let mut ae = sp.clone();
        ae.id = 342;
        ae.formula.target_type = crate::spell_targets::st::AE_TARGET;
        ae.range = 200.0;
        ae.aoe_range = 30.0;
        s.note_distance_mods(caster, npc, &ae, &[npc, other]);
        assert_eq!(s.entity.npcs[&other].spell_power_distance_mod, 125);
        assert_eq!(s.entity.npcs[&npc].spell_power_distance_mod, 100);
        // another spell clears it
        let plain = spell(343, 0, -1, 0, true);
        s.land_spell(caster, other, &sp_mob(&s, caster), &plain)
            .await;
        assert_eq!(s.entity.npcs[&other].spell_power_distance_mod, 0);
    }

    /// `Mob::CalcMaxHP` on an NPC: SE 214 (percent, in hundredths) then SE 69 (flat) raise its maximum
    /// while the buff holds; the fade puts the base back and holds the hit points to it.
    #[tokio::test]
    async fn an_npc_max_hp_buff_raises_its_maximum_until_it_fades() {
        let (mut s, caster, npc) = zone_fixture();
        let mut sp = spell(320, 69, 500, 10, false);
        sp.formula.effect_id[1] = 214;
        sp.formula.formula[1] = 100;
        sp.formula.base_value[1] = 1000;
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(s.entity.npcs[&npc].max_hp, 610);
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 600;
        s.buff_fade_by_spell_id(npc, 320);
        let n = &s.entity.npcs[&npc];
        assert_eq!((n.max_hp, n.current_hp), (100, 100));
    }

    fn charm_spell(id: u16, max_level: i32) -> SpellData {
        let mut sp = spell(id, 22, 1, 100, true);
        sp.formula.max_value[0] = max_level;
        // a fixed duration: no resist roll, no break check
        sp.formula.no_resist = 1;
        sp
    }

    /// Mob::AddBuff: an Aegolism line buff takes off the symbol and AC buffs; another buff leaves them.
    #[tokio::test]
    async fn an_aegolism_buff_strips_the_symbol_and_ac_buffs() {
        let (mut s, caster, _) = zone_fixture();
        let with = |id: u16, effects: &[i32]| {
            let mut sp = spell(id, 254, 0, 100, false);
            sp.formula.effect_id[..effects.len()].copy_from_slice(effects);
            sp
        };
        let symbol = with(401, &[10, 10, 69, 79]);
        let ac = with(402, &[10, 10, 10, 1]);
        let aego = with(403, &[148, 69, 79, 1, 149]);
        let other = with(404, &[69]);
        for sp in [&symbol, &ac, &aego, &other] {
            assert_eq!(
                (
                    sp.is_aegolism(),
                    sp.is_aegolism_symbol(),
                    sp.is_aegolism_armor_class()
                ),
                (sp.id == 403, sp.id == 401, sp.id == 402)
            );
            s.spells.insert_for_test(sp.clone());
        }
        let worn = |s: &mut Server| -> Vec<u16> {
            s.buffs_mut(caster)
                .unwrap()
                .slots
                .iter()
                .flatten()
                .map(|b| b.row.spell_id)
                .collect()
        };
        {
            let b = s.buffs_mut(caster).unwrap();
            b.slots.resize_with(15, || None);
            for (i, id) in [(0, 401), (1, 402)] {
                let row = CharacterBuffs {
                    spell_id: id,
                    ticsremaining: 100,
                    ..Default::default()
                };
                b.slots[i] = Some(Buff { row, caster });
            }
        }
        let b = |id: u16| Buff {
            row: CharacterBuffs {
                spell_id: id,
                ticsremaining: 100,
                caster_level: 60,
                ..Default::default()
            },
            caster,
        };
        s.add_spell_buff(caster, &other, b(404));
        assert_eq!(worn(&mut s), vec![401, 402, 404]);
        s.add_spell_buff(caster, &aego, b(403))
            .expect("the Aegolism buff lands");
        let mut left = worn(&mut s);
        left.sort();
        assert_eq!(left, vec![403, 404]);
    }

    /// An NPC's charm on a client (client_charm.rs): the client is its pet and the zone's (`IsAIControlled`); it
    /// takes on its owner's target, faces and fights it in range, casts a memorized nuke at it
    /// (`Client::AI_SpellCast`), is on its owner's side for `IsAttackAllowed`; the fade gives it control back.
    #[tokio::test]
    async fn an_npc_charms_a_client_that_fights_for_it_until_the_fade() {
        let (mut s, client, owner) = zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let enemy = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 1000,
                current_hp: 1000,
                ..Default::default()
            }),
            0,
            [1.0, 4.0, 1.0, 0.0],
            None,
        ));
        let mut nuke = spell(370, 0, -25, 0, true);
        nuke.formula.no_resist = 1;
        nuke.range = 200.0;
        nuke.formula.target_type = crate::spell_targets::st::TARGET;
        // a druid (class 6) spell of level 1, cast from gem 0
        nuke.formula.classes[5] = 1;
        nuke.formula.mana = 10;
        nuke.formula.recast_time = 5000;
        s.spells.insert_for_test(nuke);
        let mut charm = charm_spell(371, 0);
        charm.formula.buff_duration = 100;
        s.spells.insert_for_test(charm.clone());
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.position = [1.0, 1.0, 1.0, 0.0];
            c.pp.mem_spells[0] = 370;
            // a GM never fizzles: the gem cast lands every time
            c.pp.gm = 1;
        }
        s.land_spell(owner, client, &sp_mob(&s, owner), &charm)
            .await;
        assert_eq!(s.entity.clients[&client].charmed_by, Some(owner));
        assert!(s.client_ai_controlled(client));
        // another player is fair game for the charmed one (it is on the NPC's side), not after the charm
        let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.client_state = ClientState::Connected;
        other.conn_state = ConnState::ClientConnectFinished;
        other.current_hp = 20;
        let other = s.entity.add_client(other);
        assert!(s.attack_allowed(client, other));
        // the owner fights the enemy: the charmed client takes it on
        let o = s.entity.npcs.get_mut(&owner).unwrap();
        o.combat.hate.add(enemy, 10, 0);
        o.combat.target = Some(enemy);
        crate::timer::set_for_test(10_000);
        s.client_charm_process().await;
        let c = &s.entity.clients[&client];
        assert!(c.combat.hate.contains(enemy));
        assert_eq!(c.combat.target, Some(enemy));
        assert!(c.combat.auto_attack, "in combat range it swings");
        // AI_SpellCast: the memorized nuke landed on the enemy
        assert_eq!(s.entity.npcs[&enemy].current_hp, 975);
        // from its gem: the mana is spent and the gem waits for its recast
        let c = &s.entity.clients[&client];
        assert_eq!(c.mana, 40);
        assert!(c.casting.recast.contains_key(&370));
        s.buff_fade_by_spell_id(client, 371);
        assert_eq!(s.entity.clients[&client].charmed_by, None);
        assert!(!s.client_ai_controlled(client));
        assert!(!s.attack_allowed(client, other));
    }

    /// A link dead client (AI_Start(CLIENT_LD_TIMEOUT)) runs to whoever hit it when out of reach, and casts its
    /// memorized detrimental spells on it (Client::AI_SpellCast).
    #[tokio::test]
    async fn a_link_dead_client_runs_to_its_attacker_and_casts() {
        let (mut s, client, _npc) = zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let enemy = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 1000,
                current_hp: 1000,
                ..Default::default()
            }),
            0,
            [1.0, 60.0, 1.0, 0.0],
            None,
        ));
        let mut nuke = spell(372, 0, -25, 0, true);
        nuke.formula.no_resist = 1;
        nuke.range = 200.0;
        nuke.formula.target_type = crate::spell_targets::st::TARGET;
        nuke.formula.classes[5] = 1;
        nuke.formula.mana = 10;
        nuke.formula.recast_time = 5000;
        s.spells.insert_for_test(nuke);
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.position = [1.0, 1.0, 1.0, 0.0];
            c.pp.mem_spells[0] = 372;
            c.pp.gm = 1;
        }
        s.client_linkdead_ai_start(client);
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_melee_damage(enemy, client, &hit).await;
        crate::timer::set_for_test(10_000);
        s.client_charm_process().await;
        let c = &s.entity.clients[&client];
        assert_eq!(c.combat.target, Some(enemy));
        assert!(!c.combat.auto_attack, "out of reach: no swing");
        // the nuke from its gem
        assert_eq!(s.entity.npcs[&enemy].current_hp, 975);
        // and it runs at the enemy
        let start = s.entity.clients[&client].position[1];
        s.zone.as_mut().unwrap().spawns.frame_time = 0.1;
        for step in 1..=20 {
            crate::timer::set_for_test(10_000 + step * 100);
            s.client_fear_process();
        }
        assert!(
            s.entity.clients[&client].position[1] > start + 1.0,
            "moved toward the enemy: {:?}",
            s.entity.clients[&client].position
        );
    }

    /// SE_Charm: the NPC becomes the caster's charmed pet (nothing hates it, it hates nothing), a
    /// second charm is refused (one pet), a too-high level is refused with hate, and the fade (a caster
    /// death or a camp: `depop_pet_of`) returns the NPC to the world hating its former owner.
    #[tokio::test]
    async fn charm_makes_a_charmed_pet_and_the_fade_lets_it_go() {
        use crate::pets::pet_type;
        let (mut s, caster, npc) = zone_fixture();
        let other = s.add_npc(Npc::new(
            Arc::new(NpcType {
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [2.0; 4],
            None,
        ));
        s.entity
            .npcs
            .get_mut(&other)
            .unwrap()
            .combat
            .hate
            .add(npc, 5, 5);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(other, 5, 5);
        // too high a level for the spell: refused, and it hates the caster
        let low = charm_spell(300, 5);
        s.spells.insert_for_test(low.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &low).await;
        assert!(s.pet_of(caster).is_none());
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
        // a debuff the NPC cast on the caster and one from someone else: the charm fades only the NPC's
        let dot = spell(302, 0, -10, 10, true);
        s.spells.insert_for_test(dot);
        {
            let b = s.buffs_mut(caster).unwrap();
            b.slots.resize_with(4, || None);
            for (i, from) in [(0, npc), (1, other)] {
                let row = CharacterBuffs {
                    spell_id: 302,
                    ticsremaining: 10,
                    ..Default::default()
                };
                b.slots[i] = Some(Buff { row, caster: from });
            }
        }
        // the real charm
        let sp = charm_spell(301, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        let st = s.entity.npcs[&npc].pet.clone().unwrap();
        assert_eq!((st.owner, st.pet_type), (caster, pet_type::CHARMED));
        assert_eq!(s.pet_of(caster), Some(npc));
        let n = &s.entity.npcs[&npc];
        assert!(n.combat.hate.is_empty() && n.combat.target.is_none());
        assert!(!s.entity.npcs[&other].combat.hate.contains(npc));
        let left: Vec<u16> = s
            .buffs_mut(caster)
            .unwrap()
            .slots
            .iter()
            .flatten()
            .map(|b| b.caster)
            .collect();
        assert_eq!(left, vec![other], "EntityList::RemoveDebuffs");
        // one pet only: a second charm does not land
        s.land_spell(caster, other, &sp_mob(&s, caster), &sp).await;
        assert!(s.entity.npcs[&other].pet.is_none());
        // the owner camps / dies: the charm fades, the NPC is nobody's pet and hates the owner
        s.depop_pet_of(caster);
        let n = &s.entity.npcs[&npc];
        assert!(n.pet.is_none() && !n.p_depop);
        assert!(n.combat.hate.contains(caster));
        assert!(n.buffs.slots.iter().flatten().next().is_none());
    }

    /// `Mob::DoBuffTic` case Charm (spell_effects.cpp): a charm that breaks on a tick leaves the NPC hating its charmer, as
    /// `WipeHateList(true)` takes only NPCs off its list. Before, the whole list was cleared and the charmer was forgotten.
    #[tokio::test]
    async fn a_charm_that_breaks_on_a_tick_turns_the_npc_on_its_charmer() {
        let (mut s, caster, npc) = zone_fixture();
        let sp = charm_spell(301, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(s.pet_of(caster), Some(npc));
        // the buff's caster is not found: the tick breaks the charm
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        for b in n.buffs.slots.iter_mut().flatten() {
            b.caster = 9999;
        }
        crate::timer::set_for_test(7000);
        s.process_spell_ticks().await;
        let n = &s.entity.npcs[&npc];
        assert!(n.pet.is_none());
        assert!(n.combat.hate.contains(caster));
    }

    /// SE_Charm (spell_effects.cpp:804-830): the buff list goes again to those who target the NPC, now a pet
    /// (`QueueClientsByTarget(MakeBuffsPacket)`), and `SetAppearance(eaStanding)` says so only when the NPC was not standing
    /// already. Before, the target window was not told and a standing NPC was told to stand.
    #[tokio::test]
    async fn a_charm_updates_the_target_window_and_stands_a_sitting_npc_only() {
        use crate::client::{ClientState, ConnState};
        use eq_rof2::ops::{OP_SpawnAppearance, OP_TargetBuffs};
        let (mut s, caster, npc) = zone_fixture();
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.combat.target = Some(npc);
        }
        let sp = charm_spell(301, 20);
        s.spells.insert_for_test(sp.clone());
        let count = |s: &Server, op| {
            s.entity.clients[&caster]
                .outbox
                .iter()
                .filter(|(o, _)| *o == op)
                .count()
        };
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(s.pet_of(caster), Some(npc));
        assert_eq!(count(&s, OP_TargetBuffs), 1, "the target window");
        assert_eq!(count(&s, OP_SpawnAppearance), 1, "only the pet appearance");
        // a sitting NPC is stood up
        s.depop_pet_of(caster);
        s.entity.npcs.get_mut(&npc).unwrap().appearance = 1; // eaSitting
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(
            count(&s, OP_SpawnAppearance),
            2,
            "stand up and the pet appearance"
        );
    }

    /// SE_CurrentMana: a drain lowers an NPC's mana; a mana tap gives the caster what it takes; a bard's mana does
    /// not move.
    #[tokio::test]
    async fn mana_drains_taps_and_bards() {
        let (mut s, caster, npc) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.mob.class_ = 2;
            (n.mob.mana, n.mob.max_mana) = (100, 100);
        }
        let mut drain = spell(355, 15, -30, 0, true);
        drain.formula.no_resist = 1;
        s.spells.insert_for_test(drain.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &drain).await;
        assert_eq!(s.entity.npcs[&npc].mob.mana, 70);
        let mut tap = spell(356, 15, -20, 0, true);
        tap.formula.no_resist = 1;
        tap.formula.target_type = 13;
        s.spells.insert_for_test(tap.clone());
        let before = s.entity.clients[&caster].mana;
        s.land_spell(caster, npc, &sp_mob(&s, caster), &tap).await;
        assert_eq!(s.entity.npcs[&npc].mob.mana, 50);
        assert!(s.entity.clients[&caster].mana > before, "the caster gains");
        s.entity.npcs.get_mut(&npc).unwrap().mob.class_ = crate::bard::BARD;
        s.land_spell(caster, npc, &sp_mob(&s, caster), &drain).await;
        assert_eq!(s.entity.npcs[&npc].mob.mana, 50, "a bard");
    }

    /// SpellOnTarget: a fully resisted spell tells the caster TARGET_RESISTED with the spell's name (Chat::SpellFailure).
    #[tokio::test]
    async fn a_resisted_spell_names_itself_to_the_caster() {
        let (mut s, caster, npc) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let mut t = (*n.npc_type).clone();
            t.combat.resists = [32000; 7];
            n.npc_type = Arc::new(t);
            n.mob.level = 60;
        }
        let mut nuke = spell(354, 0, -10, 0, true);
        nuke.formula.resist_type = 1;
        nuke.name = "Bolt".into();
        s.spells.insert_for_test(nuke.clone());
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, npc, &sp_mob(&s, caster), &nuke).await;
        let told = s.entity.clients[&caster].outbox.iter().any(|(o, p)| {
            *o == eq_rof2::ops::OP_FormattedMessage
                && p.len() > 12
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == 425
                && p.windows(4).any(|w| w == b"Bolt")
        });
        assert!(told);
    }

    /// SpellOnTarget: a fully resisted spell returns before the target's spell damage shield. Before, the shield
    /// answered a resisted spell too.
    #[tokio::test]
    async fn a_resisted_spell_does_not_meet_the_spell_damage_shield() {
        let (mut s, caster, npc) = zone_fixture();
        let shield = spell(355, crate::spell_mods::SPELL_DAMAGE_SHIELD, -5, 10, false);
        s.spells.insert_for_test(shield);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let mut t = (*n.npc_type).clone();
            t.combat.resists = [32000; 7];
            n.npc_type = Arc::new(t);
            n.mob.level = 60;
            let row = CharacterBuffs {
                spell_id: 355,
                ticsremaining: 10,
                ..Default::default()
            };
            n.buffs.slots = vec![Some(Buff { row, caster: npc })];
        }
        let mut nuke = spell(354, 0, -1, 0, true);
        nuke.formula.resist_type = 1;
        nuke.feedbackable = true;
        s.spells.insert_for_test(nuke.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &nuke).await;
        assert_eq!(s.entity.clients[&caster].current_hp, 20);
        // the same spell, not resisted, is answered
        nuke.formula.resist_type = 0;
        s.land_spell(caster, npc, &sp_mob(&s, caster), &nuke).await;
        assert!(s.entity.clients[&caster].current_hp < 20);
    }

    /// SpellOnTarget: a resisted lull gets a second check with charisma, and puts the caster on the NPC's hate list
    /// when that is resisted too. Before, a resisted lull never aggroed.
    #[tokio::test]
    async fn a_resisted_lull_aggros() {
        let (mut s, caster, npc) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let mut t = (*n.npc_type).clone();
            t.combat.resists = [32000; 7];
            n.npc_type = Arc::new(t);
            n.mob.level = 60;
        }
        let mut lull = spell(356, 18, 0, 10, true);
        lull.formula.resist_type = 1;
        // a lull makes hate only through its `HateAdded`
        lull.hate_added = 100;
        s.spells.insert_for_test(lull.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &lull).await;
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
    }

    /// `DoBuffTic`: a positive SE_CurrentHP in a buff is a regeneration the regen bonus carries (`HPRegen`);
    /// the buff tic itself heals nothing (before, it healed a second time, with crits and messages).
    #[tokio::test]
    async fn a_regen_buff_heals_through_the_regen_bonus_only() {
        let (mut s, caster, npc) = zone_fixture();
        // a player's beneficial spell holds on an NPC only when it allows that
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[38] = 1;
        let mut regen = spell(353, 0, 10, 10, false);
        regen.formula.good_effect = 1;
        s.spells.insert_for_test(regen.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &regen).await;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        assert_eq!(n.buffs.stats.hp_regen, 10);
        n.current_hp = n.max_hp / 2;
        let before = n.current_hp;
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert_eq!(s.entity.npcs[&npc].current_hp, before);
    }

    /// SE_Charm: the charmed NPC's own pet dies (`my_pet->Kill()`).
    #[tokio::test]
    async fn a_charmed_npcs_own_pet_dies() {
        let (mut s, caster, npc) = zone_fixture();
        let mut st =
            crate::pets::PetState::new(npc, b"Orc".to_vec(), crate::pets::pet_type::NORMAL, 0, 0);
        st.owner_npc = true;
        let mut p = Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 50,
                current_hp: 50,
                level: 5,
                ..Default::default()
            }),
            0,
            [2.0, 2.0, 0.0, 0.0],
            None,
        );
        p.pet = Some(st);
        let pet = s.add_npc(p);
        assert_eq!(s.pet_of(npc), Some(pet));
        let sp = charm_spell(312, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(s.pet_of(caster), Some(npc), "charmed");
        assert!(
            s.entity
                .npcs
                .get(&pet)
                .is_none_or(|n| n.current_hp <= 0 || n.p_depop),
            "the old pet is dead"
        );
    }

    /// `Character:MaxCharmDurationForPlayerCharacter` (15 tics) caps a charm on a player only: a player's charm
    /// of an NPC keeps its full duration.
    #[tokio::test]
    async fn the_player_charm_cap_does_not_shorten_a_charm_of_an_npc() {
        let (mut s, caster, npc) = zone_fixture();
        let sp = charm_spell(311, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        let tics: Vec<i32> = s.entity.npcs[&npc]
            .buffs
            .slots
            .iter()
            .flatten()
            .map(|b| b.row.ticsremaining)
            .collect();
        assert_eq!(tics.len(), 1);
        assert!(tics[0] > 15, "{tics:?}");
    }

    /// `NPC::ModifyStatsOnCharm`: the charm stats replace the NPC's while charmed (0 keeps the normal value) and
    /// come back with the charm; `Spells:CharmDisablesSpecialAbilities` clears the special abilities meanwhile.
    #[tokio::test]
    async fn a_charmed_npc_fights_with_its_charm_stats_and_gets_its_own_back() {
        let (mut s, caster, npc) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let mut t = (*n.npc_type).clone();
            t.combat.ac = 100;
            t.combat.atk = 50;
            t.combat.min_damage = 5;
            t.combat.max_damage = 20;
            t.combat.charm_ac = 300;
            t.combat.charm_min_dmg = 40;
            t.combat.charm_max_dmg = 90;
            t.special_abilities = "1,1".into();
            n.ai.special = crate::combat_data::abilities("1,1").0;
            n.npc_type = Arc::new(t);
            // the NPC as it spawned (`default_*` of the constructor)
            n.spawn_type = n.npc_type.clone();
        }
        s.rules.set("Spells:CharmDisablesSpecialAbilities", "true");
        let sp = charm_spell(310, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        let c = &s.entity.npcs[&npc].npc_type.combat;
        assert_eq!((c.ac, c.atk, c.min_damage, c.max_damage), (300, 50, 40, 90));
        assert!(s.entity.npcs[&npc].ai.special.iter().all(|&v| v == 0));
        assert!(s.entity.npcs[&npc].npc_type.special_abilities.is_empty());
        s.depop_pet_of(caster);
        let n = &s.entity.npcs[&npc];
        let c = &n.npc_type.combat;
        assert_eq!((c.ac, c.atk, c.min_damage, c.max_damage), (100, 50, 5, 20));
        assert_eq!(n.ai.special[1], 1);
    }

    /// `NPC::ModifyStatsOnCharm` (npc.cpp:3310) does not swap a charm min damage above its max as the constructor
    /// does: `base_damage` goes negative. Before, the swap hid it.
    #[tokio::test]
    async fn a_charm_with_min_above_max_damage_is_not_swapped() {
        let (mut s, _caster, npc) = zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let mut t = (*n.npc_type).clone();
            t.combat.charm_min_dmg = 90;
            t.combat.charm_max_dmg = 40;
            n.npc_type = Arc::new(t);
        }
        s.modify_stats_on_charm(npc, false);
        let (base, min, _) = crate::combat::npc_damage_values(&s.entity.npcs[&npc]);
        // round((40 - 90) / 1.9) = -26; 90 - round(-2.6) = 93
        assert_eq!((base, min), (-26, 93));
        s.modify_stats_on_charm(npc, true);
        assert!(s.entity.npcs[&npc].charm_damage.is_none());
    }

    /// `NPC::ModifyStatsOnCharm` puts back the `default_*` stats of the constructor: a change made to the NPC after it
    /// spawned (here its AC) does not come back when the charm ends.
    #[tokio::test]
    async fn a_charm_break_restores_the_stats_the_npc_spawned_with() {
        let (mut s, caster, npc) = zone_fixture();
        let spawn_ac = 50;
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            std::sync::Arc::make_mut(&mut n.spawn_type).combat.ac = spawn_ac;
            std::sync::Arc::make_mut(&mut n.npc_type).combat.ac = spawn_ac + 77;
        }
        s.modify_stats_on_charm(npc, false);
        s.modify_stats_on_charm(npc, true);
        assert_eq!(
            s.entity.npcs[&npc].npc_type.combat.ac, spawn_ac,
            "the spawn value is restored, not the value at the charm"
        );
        let _ = caster;
    }

    /// `NPC::Death`: `BuffFadeAll` (attack.cpp:2561) ends the charm before the faction hits, the owner test and the corpse.
    /// The killer is the top damager from before the charm's hate wipe, the striker is on the list after it, and
    /// `RemoveFromTargets` (attack.cpp:2551) has taken the dying NPC off every list first. Before, a charmed NPC left no
    /// corpse, and an NPC that hated it took up its charmer.
    #[tokio::test]
    async fn a_charmed_npc_that_dies_ends_its_charm_and_leaves_a_corpse() {
        let (mut s, caster, npc) = zone_fixture();
        let cd = Arc::make_mut(&mut s.combat_data);
        cd.factions.insert(
            291,
            eq_formulas::faction::Faction {
                base: 0,
                min: -2000,
                max: 2000,
                mods: Default::default(),
            },
        );
        cd.npc_faction_entries.insert(
            5,
            vec![
                eq_db_repos::tables::npc_faction_entries::NpcFactionEntries {
                    npc_faction_id: 5,
                    faction_id: 291,
                    value: -10,
                    npc_value: 0,
                    temp: 0,
                },
            ],
        );
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        let t = Arc::make_mut(&mut n.npc_type);
        (t.combat.faction, t.combat.kill_exp_mod) = (5, 100);
        let sp = charm_spell(311, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(s.pet_of(caster), Some(npc));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Striker".to_vec();
        c.character_id = 2;
        let striker = s.entity.add_client(c);
        let c = s.entity.clients.get_mut(&caster).unwrap();
        (c.character_id, c.data_loaded) = (1, true);
        let exp = c.pp.exp;
        s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
        // an NPC that hates the pet while it fights somebody else
        let mk =
            |s: &mut Server| s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let (bystander, foe) = (mk(&mut s), mk(&mut s));
        let b = s.entity.npcs.get_mut(&bystander).unwrap();
        b.combat.hate.add(npc, 5, 0);
        b.combat.hate.add(foe, 500, 0);
        b.combat.target = Some(foe);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(caster, 1, 100);
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        // somebody else strikes the last blow: the corpse is made for the client that did the most
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 10,
            ..Default::default()
        };
        s.apply_melee_damage(striker, npc, &hit).await;
        assert!(!s.entity.npcs.contains_key(&npc));
        assert_eq!(s.pet_of(caster), None);
        assert_eq!(s.entity.corpses[&npc].loot.allowed_looters[0], 1, "rights");
        assert!(s.entity.clients[&caster].pp.exp > exp, "experience");
        let told = |id: u16| {
            let out = &s.entity.clients[&id].outbox;
            out.iter()
                .any(|(_, b)| b.windows(10).any(|w| w == b"Faction291"))
        };
        assert!(told(caster) && told(striker), "faction hits");
        assert!(!s.entity.npcs[&bystander].combat.hate.contains(caster));
        // the sit button of the charmer's pet window is up (attack.cpp:4106-4118)
        let sit_off = [u32::from(crate::pets::button::SIT), 0].map(u32::to_le_bytes);
        assert!(
            s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(op, b)| *op == eq_rof2::ops::OP_PetCommandState
                    && b[..] == sit_off.concat()[..]),
            "sit button"
        );
    }

    /// AddEntToHateList (hate_list.cpp:215): the blow of a player who is dead by then puts nobody on the dying pet's list
    #[tokio::test]
    async fn a_dead_players_blow_that_kills_a_charmed_npc_is_not_hated() {
        for dead in [false, true] {
            let (mut s, caster, npc) = zone_fixture();
            let sp = charm_spell(311, 20);
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
            assert_eq!(s.pet_of(caster), Some(npc));
            let striker =
                s.entity
                    .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
            s.entity.clients.get_mut(&striker).unwrap().combat.dead = dead;
            let hit = eq_formulas::combat::DamageHitInfo {
                damage_done: 10,
                ..Default::default()
            };
            s.end_charm_of_dying_npc(npc, striker, &hit);
            let hate = &s.entity.npcs[&npc].combat.hate;
            assert_eq!(hate.contains(striker), !dead, "dead {dead}");
        }
    }

    /// `Pets:LivelikeBreakCharmOnInvis`: the owner going invisible costs the charmed pet at once; without the
    /// rule only a pet that could not see the owner either loses the charm.
    #[tokio::test]
    async fn an_invisible_owner_loses_the_charmed_pet_under_the_rule() {
        let (mut s, caster, npc) = zone_fixture();
        let sp = charm_spell(311, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(s.pet_of(caster), Some(npc));
        s.entity.mob_mut(caster).unwrap().nobuff_invisible = 1;
        s.rules.set("Pets:LivelikeBreakCharmOnInvis", "true");
        s.calc_invisible_levels(caster);
        assert_eq!(s.pet_of(caster), None, "the charm broke");
    }

    /// `Mob::AddToHateList`: hate off the list gets `Aggro:InitialPetAggroBonus` when the hating NPC is charmed,
    /// `Aggro:InitialAggroBonus` otherwise (here through a spell's hate).
    #[tokio::test]
    async fn a_charmed_npc_takes_the_pet_aggro_bonus_for_new_hate() {
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "100");
        s.rules.set("Aggro:InitialPetAggroBonus", "7");
        assert_eq!(
            crate::aggro::initial_aggro_bonus(&s.rules, &s.entity.npcs[&npc]),
            100
        );
        let sp = charm_spell(312, 20);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &sp_mob(&s, caster), &sp).await;
        assert_eq!(
            crate::aggro::initial_aggro_bonus(&s.rules, &s.entity.npcs[&npc]),
            7
        );
    }

    fn sp_mob(s: &Server, id: u16) -> eq_formulas::mob::Mob {
        s.spell_mob(id).unwrap()
    }

    /// Hot reload of `spells_new`: a buff whose spell id is gone ends at the next buff tic.
    #[tokio::test]
    async fn a_buff_of_a_spell_removed_by_a_reload_fades() {
        let (mut s, caster, npc) = zone_fixture();
        let dot = spell(100, se::CURRENT_HP, -7, 5, true);
        s.spells.insert_for_test(dot.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &dot).await;
        assert!(s.entity.npcs[&npc].buffs.slots[0].is_some());
        // the reload brings a spell set without id 100
        let mut fresh = crate::zonedb::Spells::default();
        fresh.insert_for_test(spell(101, se::CURRENT_HP, -1, 1, true));
        s.spells = fresh;
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(s.entity.npcs[&npc].buffs.slots[0].is_none());
    }

    /// EVENT_SPELL_EFFECT_BUFF_TIC_NPC of the buff's spell script: the caster, the tics left, the caster's
    /// level and the buff slot; a non-zero answer skips the tic's effects.
    #[tokio::test]
    async fn the_buff_tic_event_reaches_the_spell_script_and_can_skip_the_tic() {
        let (mut s, caster, npc) = zone_fixture();
        let dot = spell(100, se::CURRENT_HP, -7, 5, true);
        s.spells.insert_for_test(dot.clone());
        let dir = crate::quest_events_raised::scripts(
            &mut s,
            &[(
                "global/spells/100.lua",
                "function event_spell_buff_tic(e)
                   e.target:SetEntityVariable('tic', e.caster_id .. ':' .. e.tics_remaining .. ':' .. e.caster_level .. ':' .. e.buff_slot)
                   return 1
                 end
",
            )],
        );
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &dot).await;
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        s.quest_flush().await;
        let tic = crate::quest_events_raised::var(&s, npc, "tic").unwrap();
        assert!(
            tic.starts_with(&format!("{caster}:")) && tic.ends_with(":10:0"),
            "{tic}"
        );
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 100,
            "the answer skipped the DoT"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn dot_credits_hate_and_damage_through_the_zero_tick() {
        let (mut s, caster, npc) = zone_fixture();
        let dot = spell(100, se::CURRENT_HP, -7, 1, true);
        s.spells.insert_for_test(dot.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &dot).await;
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
        assert_eq!(s.entity.npcs[&npc].current_hp, 100);
        for (time, hp, ticks) in [(6001, 93, Some(0)), (12002, 86, None)] {
            crate::timer::set_for_test(time);
            s.process_spell_ticks().await;
            let n = &s.entity.npcs[&npc];
            assert_eq!(n.current_hp, hp);
            assert_eq!(
                n.buffs.slots[0].as_ref().map(|b| b.row.ticsremaining),
                ticks
            );
        }
    }

    /// A buff a script made permanent (`ApplySpellBuff` with -1) holds `PERMANENT_BUFF_DURATION`, the number
    /// the C++ zone stores and sends, and no tick counts it down.
    #[tokio::test]
    async fn a_permanent_buff_is_never_counted_down() {
        let (mut s, caster, _npc) = zone_fixture();
        let buff = spell(101, 1, 5, 10, false);
        s.spells.insert_for_test(buff.clone());
        s.quest_act(
            caster,
            eq_quest_lua::ActOp::ApplySpellBuff {
                spell: 101,
                duration: -1,
            },
        )
        .await;
        let left = |s: &Server| {
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .flatten()
                .next()
                .map(|b| b.row.ticsremaining)
        };
        assert_eq!(left(&s), Some(-1000));
        for time in [6001, 12002, 18003] {
            crate::timer::set_for_test(time);
            s.process_spell_ticks().await;
        }
        assert_eq!(left(&s), Some(-1000));
    }

    /// `ApplySpellBuff` with a set duration lands the whole spell (here an illusion), then keeps the set time.
    #[tokio::test]
    async fn a_timed_quest_buff_runs_the_spells_effects() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut buff = spell(102, 58, 60, 10, false);
        buff.formula.good_effect = 1;
        buff.formula.target_type = 6; // self
        s.spells.insert_for_test(buff);
        s.quest_act(
            caster,
            eq_quest_lua::ActOp::ApplySpellBuff {
                spell: 102,
                duration: 50,
            },
        )
        .await;
        let c = &s.entity.clients[&caster];
        assert_eq!(c.race, 60, "the illusion took");
        let left: Vec<i32> = c
            .buffs
            .slots
            .iter()
            .flatten()
            .map(|b| b.row.ticsremaining)
            .collect();
        assert_eq!(left, [50]);
    }

    /// `ApplySpellBuff` with the duration the spell gives anyway sends the buff once, as SpellOnTarget does (the set time is
    /// only sent again when it differs).
    #[tokio::test]
    async fn a_quest_buff_with_the_spells_own_duration_is_sent_once() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut buff = spell(102, 58, 60, 10, false);
        buff.formula.good_effect = 1;
        buff.formula.target_type = 6;
        s.spells.insert_for_test(buff);
        s.quest_act(
            caster,
            eq_quest_lua::ActOp::ApplySpellBuff {
                spell: 102,
                duration: 50,
            },
        )
        .await;
        let own = s.entity.clients[&caster].buffs.slots[0]
            .as_ref()
            .map(|b| b.row.ticsremaining)
            .unwrap();
        s.buff_fade_by_spell_id(caster, 102);
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.quest_act(
            caster,
            eq_quest_lua::ActOp::ApplySpellBuff {
                spell: 102,
                duration: 50,
            },
        )
        .await;
        let sent = |s: &Server| {
            s.entity.clients[&caster]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_BuffCreate)
                .count()
        };
        let different = sent(&s);
        s.buff_fade_by_spell_id(caster, 102);
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        // the spell's own length: what it gets with no duration given
        s.quest_act(
            caster,
            eq_quest_lua::ActOp::ApplySpellBuff {
                spell: 102,
                duration: 0,
            },
        )
        .await;
        let natural = s.entity.clients[&caster].buffs.slots[0]
            .as_ref()
            .map(|b| b.row.ticsremaining)
            .unwrap();
        s.buff_fade_by_spell_id(caster, 102);
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.quest_act(
            caster,
            eq_quest_lua::ActOp::ApplySpellBuff {
                spell: 102,
                duration: natural,
            },
        )
        .await;
        assert_eq!(sent(&s), 1, "its own duration: one packet");
        assert!(different >= 1 && own == 50);
    }

    /// SE_BardAEDot: a pulse (not a buff's first tic) damages a target that stands still; a moving one takes
    /// nothing unless `Spells:PreNerfBardAEDoT`.
    #[tokio::test]
    async fn bard_ae_dot_needs_a_target_that_stands_still() {
        let (mut s, caster, npc) = zone_fixture();
        let song = spell(341, 334, -7, 0, true);
        s.spells.insert_for_test(song.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &song).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 93);
        s.entity.npcs.get_mut(&npc).unwrap().mob.moving = true;
        s.land_spell(caster, npc, &mob, &song).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 93,
            "a moving target takes nothing"
        );
        s.rules.set("Spells:PreNerfBardAEDoT", "true");
        s.land_spell(caster, npc, &mob, &song).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 86);
    }

    /// `Mob::DoBuffTic` ends in `CalcBonuses` while a buff of a degenerating formula is up (spell_effects.cpp:4245), so a
    /// haste that decays does so tic by tic. Before, it kept the value it landed with.
    #[tokio::test]
    async fn a_degenerating_haste_is_recalculated_at_each_tic() {
        let (mut s, caster, npc) = zone_fixture();
        // formula 120: base - 5 per tic; SE 11 base 150 is a haste of 50
        let mut haste = spell(371, 11, 150, 0, true);
        haste.formula.formula[0] = 120;
        haste.formula.buff_duration_formula = 3600;
        haste.formula.buff_duration = 10;
        s.spells.insert_for_test(haste.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &haste).await;
        let now = |s: &Server| s.entity.npcs[&npc].mob.buffs.stats.haste;
        let landed = now(&s);
        for tic in 1..=3 {
            crate::timer::set_for_test(tic * 6_001);
            s.process_spell_ticks().await;
        }
        assert!(now(&s) < landed, "{} from {landed}", now(&s));
    }

    /// A blind buff makes an NPC blind (the IsBlind bonus), except a raid target unless
    /// `Combat:AllowRaidTargetBlind`.
    #[tokio::test]
    async fn a_raid_target_takes_no_blind_bonus_unless_the_rule_allows() {
        let (mut s, caster, npc) = zone_fixture();
        let blind = spell(370, 20, 0, 60, true);
        s.spells.insert_for_test(blind.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &blind).await;
        assert!(s.entity.npcs[&npc].mob.buffs.stats.more.is_blind);
        // a raid target
        let mut t = (*s.entity.npcs[&npc].npc_type).clone();
        t.raid_target = true;
        s.entity.npcs.get_mut(&npc).unwrap().npc_type = Arc::new(t);
        s.recalculate_buffs(npc);
        assert!(!s.entity.npcs[&npc].mob.buffs.stats.more.is_blind);
        assert!(
            s.entity.npcs[&npc].mob.buffs.blind,
            "the effect itself still lands"
        );
        s.rules.set("Combat:AllowRaidTargetBlind", "true");
        s.recalculate_buffs(npc);
        assert!(s.entity.npcs[&npc].mob.buffs.stats.more.is_blind);
    }

    /// A lifetap spell heals its caster by the damage it did (Mob::CommonDamage); `Spells:CompoundLifetapHeals`
    /// puts the heal through the caster's healing foci first.
    #[tokio::test]
    async fn a_lifetap_heals_the_caster_by_its_damage() {
        let (mut s, caster, npc) = zone_fixture();
        let mut tap = spell(350, se::CURRENT_HP, -50, 0, true);
        tap.formula.target_type = 13; // ST_Tap
        s.spells.insert_for_test(tap.clone());
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .set_combat_hp(100);
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &tap).await;
        assert_eq!(s.entity.clients[&caster].combat_hp(), 150);
        assert_eq!(s.entity.npcs[&npc].current_hp, 50);
        // another spell does not heal the caster
        let nuke = spell(351, se::CURRENT_HP, -10, 0, true);
        s.spells.insert_for_test(nuke.clone());
        s.land_spell(caster, npc, &mob, &nuke).await;
        assert_eq!(s.entity.clients[&caster].combat_hp(), 150);
    }

    /// SpellOnTarget's `IsAttackAllowed`: a detrimental spell does nothing to an NPC with `HarmFromClientImmunity`
    /// (35) whoever casts it, nothing from a client to one with `ClientDamageImmunity` (47), nothing from an NPC
    /// to one with `NPCDamageImmunity` (48); a beneficial spell lands.
    #[tokio::test]
    async fn a_harmful_spell_does_not_land_on_an_npc_that_may_not_be_harmed() {
        let (mut s, caster, npc) = zone_fixture();
        let other = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ));
        let nuke = spell(351, se::CURRENT_HP, -10, 0, true);
        let heal = spell(352, se::CURRENT_HP, 5, 0, false);
        s.spells.insert_for_test(nuke.clone());
        s.spells.insert_for_test(heal.clone());
        let by_client = s.spell_mob(caster).unwrap();
        let by_npc = s.spell_mob(other).unwrap();
        let hp = |s: &Server| s.entity.npcs[&npc].current_hp;
        // (ability, the client's spell lands, the NPC's spell lands)
        for (ability, client_lands, npc_lands) in [
            (35, false, false),
            (47, false, true),
            (48, true, false),
            (0, true, true),
        ] {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.ai.special[35] = 0;
            n.ai.special[47] = 0;
            n.ai.special[48] = 0;
            n.ai.special[ability] = 1;
            n.current_hp = 100;
            assert_eq!(s.attack_allowed(caster, npc), client_lands, "{ability}");
            assert_eq!(s.attack_allowed(other, npc), npc_lands, "{ability}");
            s.land_spell(caster, npc, &by_client, &nuke).await;
            assert_eq!(hp(&s) < 100, client_lands, "a client's nuke, {ability}");
            s.entity.npcs.get_mut(&npc).unwrap().current_hp = 100;
            s.land_spell(other, npc, &by_npc, &nuke).await;
            assert_eq!(hp(&s) < 100, npc_lands, "an NPC's nuke, {ability}");
        }
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.ai.special[35] = 1;
        n.current_hp = 50;
        s.land_spell(caster, npc, &by_client, &heal).await;
        assert_eq!(hp(&s), 55, "a heal lands");
    }

    /// SpellOnTarget: a detrimental spell on an NPC the caster may not harm says SPELL_NO_HOLD (263) to its
    /// caster, and a GM caster is not stopped ("GMs can cast on anything"). Before, the caster was refused
    /// without a word and a GM was refused too.
    #[tokio::test]
    async fn a_refused_harmful_spell_tells_its_caster_and_a_gm_passes() {
        let (mut s, caster, npc) = zone_fixture();
        let nuke = spell(353, se::CURRENT_HP, -10, 0, true);
        s.spells.insert_for_test(nuke.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[35] = 1;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, npc, &mob, &nuke).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 100, "refused");
        let told = |s: &Server| {
            s.entity.clients[&caster].outbox.iter().any(|(op, d)| {
                *op == eq_rof2::ops::OP_SimpleMessage
                    && d.get(..4).is_some_and(|b| b == 263u32.to_le_bytes())
            })
        };
        assert!(told(&s), "the caster hears SPELL_NO_HOLD");
        s.entity.clients.get_mut(&caster).unwrap().pp.gm = 1;
        s.land_spell(caster, npc, &mob, &nuke).await;
        assert!(s.entity.npcs[&npc].current_hp < 100, "a GM's spell lands");
    }

    /// SpellOnTarget: a client's beneficial spell on an NPC (not its pet) does not take hold and says SPELL_NO_HOLD
    /// (`IsBeneficialAllowed`), unless the NPC allows it (special ability 38) or the caster is a GM. Before, a
    /// player could heal or buff any NPC.
    #[tokio::test]
    async fn a_players_beneficial_spell_does_not_hold_on_an_npc() {
        let (mut s, caster, npc) = zone_fixture();
        let mut heal = spell(354, se::CURRENT_HP, 40, 0, false);
        heal.formula.good_effect = 1;
        s.spells.insert_for_test(heal.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 50;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, npc, &mob, &heal).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 50, "refused");
        assert!(
            s.entity.clients[&caster].outbox.iter().any(|(op, d)| {
                *op == eq_rof2::ops::OP_SimpleMessage
                    && d.get(..4).is_some_and(|b| b == 263u32.to_le_bytes())
            }),
            "the caster hears SPELL_NO_HOLD"
        );
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[38] = 1;
        s.land_spell(caster, npc, &mob, &heal).await;
        assert!(s.entity.npcs[&npc].current_hp > 50, "an NPC that allows it");
    }

    /// Mob::SpellEffect SE_CurrentMana: a buff (mana regeneration, handled with the bonuses) gives no mana when it
    /// lands, an instant spell does. Before, the buff gave its per-tick amount at once.
    #[tokio::test]
    async fn a_mana_buff_gives_no_mana_when_it_lands() {
        let (mut s, caster, _) = zone_fixture();
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.class_ = 11;
            c.mana = 100;
        }
        let mob = s.spell_mob(caster).unwrap();
        let buff = spell(360, se::CURRENT_MANA, 5, 10, false);
        s.land_spell(caster, caster, &mob, &buff).await;
        assert_eq!(s.entity.clients[&caster].mana, 100, "a buff: nothing yet");
        let instant = spell(361, se::CURRENT_MANA, 5, 0, false);
        s.land_spell(caster, caster, &mob, &instant).await;
        assert_eq!(s.entity.clients[&caster].mana, 105, "an instant spell");
    }

    /// `Mob::CommonDamage`'s credit (attack.cpp:4064-4077) is the damage and no hate: a damage shield adds its damage to the
    /// credit, not to the hate; a feigned client and a spell that adds no aggro (`no_detrimental_spell_aggro`, attack.cpp:3142) add
    /// nothing, and the latter does not put its caster on the list.
    #[tokio::test]
    async fn a_spells_damage_credit_adds_no_hate_and_not_for_feign_or_a_no_aggro_spell() {
        // the shield: the damage is the credit, the hate only the initial aggro bonus
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Combat:EXPFromDmgShield", "true");
        s.rules.set("Aggro:InitialAggroBonus", "7");
        s.apply_shield_damage(caster, npc, 5, 360).await;
        let entry = s.entity.npcs[&npc]
            .combat
            .hate
            .entries()
            .find(|e| e.0 == caster)
            .unwrap();
        assert_eq!((entry.1, entry.2), (5, 7), "damage, hate");
        // a spell nuke: listed, with its damage; one that adds no aggro: not listed; a feigned caster: not listed
        for (no_aggro, feigned, listed) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let (mut s, caster, npc) = zone_fixture();
            let mut nuke = spell(4401, 0, -5, 0, true);
            nuke.no_detrimental_spell_aggro = no_aggro;
            s.spells.insert_for_test(nuke);
            s.entity.clients.get_mut(&caster).unwrap().combat.feigned = feigned;
            s.spell_hit_points(caster, npc, -5, 4401, false).await;
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(caster),
                listed,
                "no aggro {no_aggro}, feigned {feigned}"
            );
        }
    }

    /// What `CommonDamage` makes of the credit for the rest: a spell of the Abjuration skill (4) is a damage shield's `FromDamageShield`
    /// (no credit for a client without the rule); an NPC attacker is credited the damage; an invulnerable target gets hate 1 and no
    /// credit (`DMG_INVULNERABLE`); and the hate that goes to the list skips a caster the target owns and is scaled by TunnelVision.
    #[tokio::test]
    async fn the_damage_credit_follows_skill_attacker_and_target() {
        // a client's nuke of the Abjuration skill: listed only with the rule
        for (rule, listed) in [("false", false), ("true", true)] {
            let (mut s, caster, npc) = zone_fixture();
            s.rules.set("Combat:EXPFromDmgShield", rule);
            let mut nuke = spell(4402, 0, -5, 0, true);
            nuke.formula.skill = 4;
            s.spells.insert_for_test(nuke);
            s.spell_hit_points(caster, npc, -5, 4402, false).await;
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(caster),
                listed,
                "rule {rule}"
            );
        }
        // an NPC's damage is credited too
        let (mut s, _caster, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.spells.insert_for_test(spell(4401, 0, -5, 0, true));
        s.damage_credit(other, npc, 5, 4401, false, false);
        let e = s.entity.npcs[&npc]
            .combat
            .hate
            .entries()
            .find(|e| e.0 == other)
            .unwrap();
        assert_eq!((e.1, e.2), (5, 0), "damage, hate");
        // an invulnerable target: hate 1, no credit
        s.entity.npcs.get_mut(&npc).unwrap().invulnerable = true;
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .remove(other);
        s.damage_credit(other, npc, 5, 4401, false, false);
        let e = s.entity.npcs[&npc]
            .combat
            .hate
            .entries()
            .find(|e| e.0 == other)
            .unwrap();
        assert_eq!((e.1, e.2), (0, 1), "no credit, hate 1");
        // the owner is not hated by what it owns
        let (mut s, caster, npc) = zone_fixture();
        s.entity.npcs.get_mut(&npc).unwrap().pet = Some(crate::pets::PetState::new(
            caster,
            vec![],
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        s.spell_hate(caster, npc, 40, 0);
        assert!(!s.entity.npcs[&npc].combat.hate.contains(caster));
        // TunnelVision: the hate of anyone but the target is scaled
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        s.rules.set("Aggro:TunnelVisionAggroMod", "0.5");
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.ai.special[29] = 1;
        n.combat.target = Some(other);
        s.spell_hate(caster, npc, 40, 0);
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(caster), 20);
    }

    /// A damage over time tic on an NPC adds its amount as hate for an NPC caster too ("Allow NPC's to generate hate if casted on
    /// other NPC's", spell_effects.cpp:3951-3952), not for a tic on a client.
    #[tokio::test]
    async fn an_npcs_dot_tic_on_an_npc_adds_hate() {
        let (mut s, _caster, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.tick_hate(other, npc, 40);
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(other), 40);
    }

    /// An NPC's damage to an NPC goes through `AddToHateList` as a swing's does (attack.cpp:3108-3150): a held pet takes nobody
    /// onto its list, a swarm pet refuses its swarm owner, and a bot is refused by BotAggroImmunity (56), any other NPC by
    /// NPCAggroImmunity (50).
    #[tokio::test]
    async fn an_npcs_damage_follows_the_refusals_of_add_to_hate_list() {
        let (mut s, client, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        s.spells.insert_for_test(spell(4401, 0, -5, 0, true));
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let listed = |s: &Server, who: u16| s.entity.npcs[&npc].combat.hate.contains(who);
        let reset = |s: &mut Server| {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.remove(other);
            n.combat.hate.remove(bot);
            n.combat.hate.remove(client);
        };
        // a held pet that is not engaged hates nobody new; a pet that is not held does
        let pet = |held: bool, kind: u8| {
            let mut p = crate::pets::PetState::new(client, vec![], kind, 0, 0);
            p.held = held;
            Some(p)
        };
        s.entity.npcs.get_mut(&npc).unwrap().pet = pet(true, crate::pets::pet_type::NORMAL);
        s.damage_credit(other, npc, 5, 4401, false, false);
        assert!(!listed(&s, other), "a held pet");
        s.entity.npcs.get_mut(&npc).unwrap().pet = pet(false, crate::pets::pet_type::NORMAL);
        s.damage_credit(other, npc, 5, 4401, false, false);
        assert!(listed(&s, other), "a pet that is not held");
        // a swarm pet's `GetOwner()` is its swarm owner, which it refuses as its own owner (attack.cpp:3146)
        reset(&mut s);
        s.entity.npcs.get_mut(&npc).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: client,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.spell_hate(client, npc, 10, 0);
        assert!(!listed(&s, client), "a swarm pet's owner");
        s.entity.npcs.get_mut(&npc).unwrap().swarm = None;
        // BotAggroImmunity refuses a bot and no other NPC; NPCAggroImmunity the other NPC and no bot
        for (slot, bot_refused) in [(56, true), (50, false)] {
            reset(&mut s);
            s.entity.npcs.get_mut(&npc).unwrap().ai.special[slot] = 1;
            s.damage_credit(other, npc, 5, 4401, false, false);
            s.damage_credit(bot, npc, 5, 4401, false, false);
            assert_eq!(listed(&s, bot), !bot_refused, "the bot, immunity {slot}");
            assert_eq!(listed(&s, other), bot_refused, "the NPC, immunity {slot}");
            s.entity.npcs.get_mut(&npc).unwrap().ai.special[slot] = 0;
        }
        // a merc's damage brings its owner onto the list at no hate (attack.cpp:3216-3225)
        let (mut s, owner, merc, npc) = crate::merc_process::tests::world(1, vec![]);
        s.spells.insert_for_test(spell(4401, 0, -5, 0, true));
        s.damage_credit(merc, npc, 5, 4401, false, false);
        let hate = &s.entity.npcs[&npc].combat.hate;
        assert!(
            hate.contains(merc) && hate.contains(owner),
            "the merc and its owner"
        );
        assert_eq!(hate.hate_of(owner), 0);
    }

    /// `SpellOnTarget` adds the hate of a detrimental spell unless the caster `IsNPC()` and is not a client's pet (spells.cpp:4553):
    /// a bot is no NPC there, so its nukes draw hate; a merc and a plain NPC are skipped.
    #[tokio::test]
    async fn a_bots_detrimental_spell_draws_hate_but_a_plain_npcs_at_an_npc_and_a_mercs_do_not() {
        let (mut s, _client, npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        s.rules.set("Aggro:SpellAggroMod", "100");
        let mut nuke = spell(4403, 0, -50, 0, true);
        nuke.formula.detrimental = true;
        let nuke = Arc::new(nuke);
        s.spells.insert_for_test((*nuke).clone());
        let other = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&other).unwrap().current_hp = 100;
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        s.spell_aggro(other, npc, &nuke);
        assert!(
            !s.entity.npcs[&npc].combat.hate.contains(other),
            "a plain NPC"
        );
        s.spell_aggro(bot, npc, &nuke);
        assert!(s.entity.npcs[&npc].combat.hate.contains(bot), "a bot");
        // a client's pet is no plain NPC, a client's swarm pet is (it has no `GetOwner()`, `IsPet()` is false): the first draws the hate,
        // the second does not
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        let client = s.entity.clients.keys().next().copied().unwrap();
        for (kind, drawn) in [
            (crate::pets::pet_type::NORMAL, true),
            (crate::pets::pet_type::SWARM, false),
        ] {
            s.entity.npcs.get_mut(&other).unwrap().pet =
                Some(crate::pets::PetState::new(client, vec![], kind, 0, 0));
            s.spell_aggro(other, npc, &nuke);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(other),
                drawn,
                "a pet of kind {kind}"
            );
            s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        }
        s.entity.npcs.get_mut(&other).unwrap().pet = None;
        // a plain NPC at a bot: the bot is no NPC, it takes the hate
        s.spell_aggro(other, bot, &nuke);
        assert!(s.entity.npcs[&bot].combat.hate.contains(other), "at a bot");
        let (mut s, _owner, merc, npc) = crate::merc_process::tests::world(1, vec![]);
        s.spells.insert_for_test((*nuke).clone());
        s.spell_aggro(merc, npc, &nuke);
        assert!(!s.entity.npcs[&npc].combat.hate.contains(merc), "a merc");
    }

    /// The heal aggro of `SpellOnTarget` (spells.cpp:4567-4583) has the gate of the hate of a detrimental spell (:4553): it is not
    /// drawn by an NPC healing an NPC, but a bot is no NPC there, on either side. A bot healing a bot and a plain NPC healing a bot
    /// draw the aggro of those fighting the target; a plain NPC healing a plain NPC does not.
    #[tokio::test]
    async fn a_heal_draws_aggro_unless_a_plain_npc_heals_a_plain_npc() {
        let (mut s, _client, enemy) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "0");
        s.rules.set("Aggro:SpellAggroMod", "100");
        let mut heal = spell(4411, 0, 300, 0, true);
        heal.formula.detrimental = false;
        heal.formula.good_effect = 1;
        let heal = Arc::new(heal);
        s.spells.insert_for_test((*heal).clone());
        let row = |id: u32| eq_db_repos::tables::bot_data::BotData {
            bot_id: id,
            owner_id: 1,
            name: format!("Botty{id}"),
            race: 1,
            class_: 1,
            level: 60,
            hp: 500,
            ..Default::default()
        };
        let healer = s.add_bot(crate::bot::spawn::bot_from_data(&row(7), None));
        let patient = s.add_bot(crate::bot::spawn::bot_from_data(&row(8), None));
        let plain = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let plain_patient = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let other_enemy = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        for id in [plain, plain_patient, patient] {
            s.entity.npcs.get_mut(&id).unwrap().current_hp = 100;
        }
        // `enemy` fights the bot patient, `other_enemy` the plain one
        for (foe, target) in [(enemy, patient), (other_enemy, plain_patient)] {
            s.entity
                .npcs
                .get_mut(&foe)
                .unwrap()
                .combat
                .hate
                .add(target, 100, 0);
        }
        // (the heal aggro of a landing is rolled against the witnesses, half of the time)
        for (caster, target) in [(healer, patient), (plain, patient), (plain, plain_patient)] {
            let mob = s.spell_mob(caster).unwrap();
            for _ in 0..40 {
                s.land_spell(caster, target, &mob, &heal).await;
                s.entity.npcs.get_mut(&target).unwrap().current_hp = 100;
            }
        }
        // the plain NPC drew the aggro of the one who fights the bot, not of the one who fights the plain NPC
        let hates = |foe: u16, who: u16| s.entity.npcs[&foe].combat.hate.contains(who);
        assert!(hates(enemy, healer), "a bot healing a bot");
        assert!(hates(enemy, plain), "a plain NPC healing a bot");
        assert!(
            !hates(other_enemy, plain),
            "a plain NPC healing a plain NPC"
        );
    }

    /// `SpellOnTarget` answers true for a blocked buff right after the casting checks (spells.cpp:4041-4083), before the invulnerable,
    /// untargetable and double invisibility checks: a blocked buff on an invulnerable target is no refusal and says nothing; the same
    /// buff not blocked is refused with the invulnerable message.
    #[tokio::test]
    async fn a_blocked_buff_answers_true_before_the_invulnerable_check() {
        for blocked in [true, false] {
            let (mut s, caster, _npc) = zone_fixture();
            s.rules.set("Spells:EnableBlockedBuffs", "true");
            let mut buff = spell(962, 4, 5, 100, false);
            buff.formula.detrimental = false;
            buff.formula.good_effect = 1;
            buff.formula.target_type = 6;
            s.spells.insert_for_test(buff.clone());
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.gminvul = true;
            if blocked {
                c.blocked_buffs.insert(962);
            }
            c.outbox.clear();
            let mob = s.spell_mob(caster).unwrap();
            let landed = s.land_spell(caster, caster, &mob, &buff).await;
            let told = s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(12).any(|w| w == b"invulnerable"));
            assert_eq!((landed, told), (blocked, !blocked), "blocked: {blocked}");
        }
    }

    /// All of `DoCastingChecksOnTarget(false)` comes before the blocked buff in `SpellOnTarget` (spells.cpp:4038-4041), the level
    /// restriction among them: a high level buff a low level player has blocked is refused with SPELL_TOO_POWERFUL (false), where the
    /// one a high level player has blocked answers true, silently.
    #[tokio::test]
    async fn a_blocked_buff_is_still_refused_by_the_level_restriction() {
        for (level, landed) in [(10, false), (60, true)] {
            let (mut s, caster, _npc) = zone_fixture();
            s.rules.set("Spells:EnableBlockedBuffs", "true");
            s.rules.set("Spells:BuffLevelRestrictions", "true");
            let mut buff = spell(964, 0, 5, 5, false);
            buff.formula.detrimental = false;
            buff.formula.good_effect = 1;
            buff.formula.target_type = 5;
            buff.formula.classes = [255; 16];
            buff.formula.classes[0] = 60;
            s.spells.insert_for_test(buff.clone());
            let mut other = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            other.client_state = crate::client::ClientState::Connected;
            other.conn_state = crate::client::ConnState::ClientConnectFinished;
            other.level = level;
            other.blocked_buffs.insert(964);
            let other = s.entity.add_client(other);
            s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
            let mob = s.spell_mob(caster).unwrap();
            assert_eq!(
                s.land_spell(caster, other, &mob, &buff).await,
                landed,
                "target level {level}"
            );
            // (string id, channel) of the simple messages the caster got: SPELL_TOO_POWERFUL (197) on channel 289
            let told: Vec<(u32, u32)> = s.entity.clients[&caster]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
                .map(|(_, d)| {
                    (
                        u32::from_le_bytes(d[0..4].try_into().unwrap()),
                        u32::from_le_bytes(d[4..8].try_into().unwrap()),
                    )
                })
                .collect();
            let want: &[(u32, u32)] = if landed { &[] } else { &[(197, 289)] };
            assert_eq!(told, want, "target level {level}");
        }
    }

    /// `Mob::SpellEffect` does not apply a buff that disallows sitting to a client that sits or rides (spell_effects.cpp:58): the
    /// landing is refused (false), so a cast of it ends with no mana taken.
    #[tokio::test]
    async fn a_no_sit_buff_does_not_take_hold_on_a_sitting_or_riding_client() {
        for (sitting, horse, lands) in [(false, 0, true), (true, 0, false), (false, 7, false)] {
            let (mut s, caster, _npc) = zone_fixture();
            let mut buff = spell(963, 4, 5, 100, false);
            buff.formula.detrimental = false;
            buff.formula.good_effect = 1;
            buff.disallow_sit = true;
            buff.formula.target_type = 6;
            s.spells.insert_for_test(buff.clone());
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.combat.client_action(u8::from(sitting));
            c.horse_id = horse;
            let mob = s.spell_mob(caster).unwrap();
            let landed = s.land_spell(caster, caster, &mob, &buff).await;
            assert_eq!(landed, lands, "sitting {sitting}, horse {horse}");
        }
    }

    /// A NegateAttacks rune's first buff window has no hit count, as `AddBuff` sends it before the effect's case sets
    /// `hit_number` (spells.cpp:3736, spell_effects.cpp:1951); the buff has it. Before, the icon showed the count at once.
    #[tokio::test]
    async fn a_negate_attacks_buff_is_announced_before_its_hit_count() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut buff = spell(964, 163, 2, 100, false);
        buff.formula.detrimental = false;
        buff.formula.good_effect = 1;
        buff.formula.target_type = 6;
        s.spells.insert_for_test(buff.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        assert!(s.land_spell(caster, caster, &mob, &buff).await);
        let c = &s.entity.clients[&caster];
        let slot = c.buffs.slots.iter().flatten().next().unwrap();
        assert_eq!(slot.row.numhits, 2);
        let (_, window) = c
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_BuffCreate)
            .expect("the buff window");
        // the entry: spell, tics, hit count
        let at = window
            .windows(4)
            .position(|w| w == 964u32.to_le_bytes())
            .expect("the spell's entry");
        assert_eq!(window[at + 8..at + 12], 0u32.to_le_bytes(), "{window:?}");
    }

    /// A NegateAttacks spell with a hit number of its own is announced with that number grown by the caster's focuses
    /// (spell_effects.cpp:138-150), then takes the rune's. Before, the window had the spell's bare number.
    #[tokio::test]
    async fn a_negate_attacks_window_counts_the_focused_hits() {
        let (mut s, caster, _npc) = zone_fixture();
        // SE_FcIncreaseNumHits (421) on a buff of the caster's
        let mut focus = spell(965, 421, 4, 100, false);
        focus.formula.detrimental = false;
        focus.formula.good_effect = 1;
        focus.formula.target_type = 6;
        let mut buff = spell(966, 163, 2, 100, false);
        buff.formula.detrimental = false;
        buff.formula.good_effect = 1;
        buff.formula.target_type = 6;
        buff.numhits = 3;
        s.spells.insert_for_test(focus.clone());
        s.spells.insert_for_test(buff.clone());
        let mob = s.spell_mob(caster).unwrap();
        assert!(s.land_spell(caster, caster, &mob, &focus).await);
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        assert!(s.land_spell(caster, caster, &mob, &buff).await);
        let c = &s.entity.clients[&caster];
        let window = c
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_BuffCreate)
            .find_map(|(_, w)| {
                let at = w.windows(4).position(|x| x == 966u32.to_le_bytes())?;
                Some(w[at + 8..at + 12].to_vec())
            })
            .expect("the buff window");
        assert_eq!(window, 7u32.to_le_bytes());
    }

    /// Combat:EXPFromDmgShield: a player's damage shield damage counts for hate (and experience) only under the
    /// rule; an NPC owner's always.
    #[tokio::test]
    async fn damage_shield_damage_credits_a_player_only_under_the_rule() {
        let (mut s, caster, npc) = zone_fixture();
        s.apply_shield_damage(caster, npc, 5, 360).await;
        assert!(!s.entity.npcs[&npc].combat.hate.contains(caster));
        s.rules.set("Combat:EXPFromDmgShield", "true");
        s.apply_shield_damage(caster, npc, 5, 360).await;
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
    }

    /// A kill by a spell alone (a direct hit, a DoT tick, a bard song pulse is the same landing)
    /// leaves a corpse with the NPC's items: the caster is credited with the damage.
    #[tokio::test]
    async fn spell_and_dot_kills_leave_a_corpse_with_the_loot() {
        for dot in [false, true] {
            let (mut s, caster, npc) = zone_fixture();
            {
                let n = s.entity.npcs.get_mut(&npc).unwrap();
                n.current_hp = 5;
                n.loot_items.push(crate::loot::LootItem::new(1001));
            }
            let sp = spell(100, se::CURRENT_HP, -7, if dot { 1 } else { 0 }, true);
            s.spells.insert_for_test(sp.clone());
            let mob = s.spell_mob(caster).unwrap();
            s.land_spell(caster, npc, &mob, &sp).await;
            if dot {
                assert!(
                    s.entity.npcs.contains_key(&npc),
                    "a DoT does not kill at once"
                );
                for time in [6001, 12002] {
                    crate::timer::set_for_test(time);
                    s.process_spell_ticks().await;
                }
            }
            assert!(
                !s.entity.npcs.contains_key(&npc),
                "the NPC died (dot: {dot})"
            );
            let corpse = s.entity.corpses.get(&npc).expect("a corpse");
            assert_eq!(corpse.loot.items.len(), 1, "with its item (dot: {dot})");
        }
    }

    /// A pet's spell kill is credited to its owner: the corpse is made and holds the loot.
    #[tokio::test]
    async fn a_pets_spell_kill_leaves_a_corpse_for_the_owner() {
        let (mut s, owner, npc) = zone_fixture();
        let pet = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ));
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            0,
            0,
            0,
        ));
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.current_hp = 5;
            n.loot_items.push(crate::loot::LootItem::new(1001));
        }
        let sp = spell(100, se::CURRENT_HP, -50, 0, true);
        s.spells.insert_for_test(sp.clone());
        let mob = s.spell_mob(pet).unwrap();
        s.land_spell(pet, npc, &mob, &sp).await;
        let corpse = s.entity.corpses.get(&npc).expect("a corpse");
        assert_eq!(corpse.loot.items.len(), 1);
    }

    #[tokio::test]
    async fn the_buff_list_goes_out_whole() {
        let (mut s, caster, _) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let bonus = spell(100, 69, 50, 1, false);
        s.spells.insert_for_test(bonus.clone());
        s.land_spell(caster, caster, &mob, &bonus).await;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.send_buffs_packet(caster);
        let out = &s.entity.clients[&caster].outbox;
        let (_, p) = out.iter().find(|(op, _)| *op == OP_BuffCreate).unwrap();
        // entity id, all buffs, one entry for spell 100
        assert_eq!(
            u32::from_le_bytes(p[..4].try_into().unwrap()),
            u32::from(caster)
        );
        assert_eq!((p[4], u16::from_le_bytes([p[5], p[6]])), (1, 1));
        assert_eq!(u32::from_le_bytes(p[20..24].try_into().unwrap()), 100);
    }

    #[tokio::test]
    async fn a_blocked_buff_does_not_land() {
        let (mut s, caster, _) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let mut buff = spell(100, 1, 10, 30, false);
        buff.formula.good_effect = 1;
        // a spell some class has: the level restriction is not what this test is about
        buff.formula.classes = [1; 16];
        s.spells.insert_for_test(buff.clone());
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .blocked_buffs
            .insert(100);
        s.land_spell(caster, caster, &mob, &buff).await;
        assert!(
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
        // the list is off with the rule
        s.rules.set("Spells:EnableBlockedBuffs", "false");
        s.land_spell(caster, caster, &mob, &buff).await;
        assert!(
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .any(Option::is_some)
        );
    }

    /// SE 3 of every buff adds up (`spellbonuses.movementspeed +=`): +48 and -35 leave +13, and with
    /// `Spells:SnareOverridesSpeedBonuses` a negative SE 272 replaces what the buffs before it added.
    #[tokio::test]
    async fn movement_speed_buffs_add_up() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        for (i, (id, se, v)) in [(110u16, 3, 48), (111, 3, -35)].into_iter().enumerate() {
            let sp = spell(id, se, v, 100, i == 1);
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, npc, &mob, &sp).await;
        }
        assert_eq!(s.entity.npcs[&npc].buffs.speed, 13);
        s.rules.set("Spells:SnareOverridesSpeedBonuses", "true");
        let sp = spell(112, 272, -20, 100, true);
        s.spells.insert_for_test(sp.clone());
        s.land_spell(caster, npc, &mob, &sp).await;
        // the override comes last: it replaces +13
        assert_eq!(s.entity.npcs[&npc].buffs.speed, -20);
    }

    /// `Client::CalcRestState`: a detrimental buff with tics left keeps a client out of the rest state unless
    /// its spell allows rest. Before, no buff stopped rest regen.
    #[tokio::test]
    async fn a_detrimental_buff_blocks_rest_unless_its_spell_allows_rest() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(npc).unwrap();
        assert!(!s.rest_blocked(caster));
        let mut dot = spell(106, 0, -1, 5, true);
        s.spells.insert_for_test(dot.clone());
        s.land_spell(npc, caster, &mob, &dot).await;
        assert!(s.rest_blocked(caster), "a detrimental buff");
        dot.extra.ints.allow_rest = 1;
        s.spells.insert_for_test(dot);
        assert!(!s.rest_blocked(caster), "a spell that allows rest");
        // a buff of the Lich global group (spell_category 46) marks the buffs (Client::CalcHPRegen reads it)
        let mut lich = spell(107, 15, 10, 5, false);
        lich.spell_category = 46;
        s.spells.insert_for_test(lich.clone());
        let me = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &me, &lich).await;
        assert!(s.entity.clients[&caster].buffs.lich);
    }

    /// `Mob::TryRootFadeByDamage`: a root that a spell breaks fades through `TryFadeEffect` and queues its
    /// SE_CastOnFadeEffectAlways spell. Before, the root faded without its fade cast.
    #[tokio::test]
    async fn a_root_broken_by_a_spell_casts_its_fade_spell() {
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Spells:RootBreakFromSpells", "100");
        let mob = s.spell_mob(caster).unwrap();
        let mut root = spell(101, ROOT, 0, 1, true);
        root.formula.effect_id[1] = 373;
        root.formula.base_value[1] = 104;
        let fade = spell(104, 0, 25, 0, false);
        let nuke = spell(105, 0, -10, 0, true);
        for entry in [&root, &fade, &nuke] {
            s.spells.insert_for_test(entry.clone());
        }
        s.land_spell(caster, npc, &mob, &root).await;
        assert!(s.entity.npcs[&npc].buffs.rooted);
        s.land_spell(caster, npc, &mob, &nuke).await;
        assert!(!s.entity.npcs[&npc].buffs.rooted);
        assert_eq!(
            s.fade_casts,
            vec![(npc, 104)],
            "the root's SE_CastOnFadeEffectAlways"
        );
    }

    /// `Mob:Damage(from, dmg, spell, skill, avoidable, buffslot)` with a valid spell goes through
    /// `TryRootFadeByDamage(buffslot, ..)`: the root in `buffslot` stays, any other buff slot breaks it.
    #[tokio::test]
    async fn a_script_damage_with_a_spell_breaks_the_root_unless_it_is_the_roots_slot() {
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Spells:RootBreakFromSpells", "100");
        let mob = s.spell_mob(caster).unwrap();
        let root = spell(101, ROOT, 0, 1, true);
        s.spells.insert_for_test(root.clone());
        s.spells.insert_for_test(spell(105, 0, -10, 0, true));
        s.land_spell(caster, npc, &mob, &root).await;
        assert!(s.entity.npcs[&npc].buffs.rooted);
        let slot = s.entity.npcs[&npc]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 101))
            .unwrap() as i32;
        let dmg = |buffslot, buff_tic| eq_quest_lua::MobOp::Damage {
            from: u32::from(caster),
            damage: 1,
            spell_id: 105,
            skill: 1,
            avoidable: false,
            buffslot,
            buff_tic,
        };
        let op = |op| eq_quest_lua::HostAction::MobOp {
            id: u32::from(npc),
            op,
        };
        s.quest_do(op(dmg(slot, false))).await;
        assert!(s.entity.npcs[&npc].buffs.rooted, "the root's own slot");
        s.quest_do(op(dmg(-1, true))).await;
        assert!(s.entity.npcs[&npc].buffs.rooted, "a tic does not break it");
        s.quest_do(op(dmg(-1, false))).await;
        assert!(!s.entity.npcs[&npc].buffs.rooted);
    }

    /// `Mob::DoBuffTic` (SE_Root, SE_Fear): a root or fear the tic's resist check breaks fades through
    /// `TryFadeEffect` and queues its SE_CastOnFadeEffectAlways spell. Before, it faded without the cast.
    #[tokio::test]
    async fn a_root_broken_on_a_tic_casts_its_fade_spell() {
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Spells:RootBreakCheckChance", "100");
        let mob = s.spell_mob(caster).unwrap();
        let mut root = spell(101, ROOT, 0, 10, true);
        root.formula.effect_id[1] = 373;
        root.formula.base_value[1] = 104;
        root.formula.resist_type = 1;
        root.formula.resist_difficulty = -1000;
        s.spells.insert_for_test(root.clone());
        s.spells.insert_for_test(spell(104, 0, 25, 0, false));
        s.land_spell(caster, npc, &mob, &root).await;
        assert!(s.entity.npcs[&npc].buffs.rooted);
        // the tic's check is made against the spell as it is then: this one is easy to break
        root.formula.resist_difficulty = 1000;
        s.spells.insert_for_test(root.clone());
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(!s.entity.npcs[&npc].buffs.rooted);
        assert_eq!(s.fade_casts, vec![(npc, 104)]);
    }

    /// `Mob::ResistSpell` (spells.cpp) applies the caster's resist rate focus, the target's incoming resist focus and,
    /// for a client's pet, the owner's resists on every call: the root and fear checks of a tic too. Before, the tic
    /// read none of the three.
    #[tokio::test]
    async fn a_tics_root_and_fear_checks_read_the_resist_foci_and_the_pet_owners_resists() {
        for effect in [ROOT, 23] {
            // (who holds the buff the check reads, its effect)
            for (holder, read) in [("caster", 126), ("target", 510), ("owner", 46)] {
                // counted over trials: a root check keeps a floor of 9 to be resisted (`ResistSpell`, IsRootSpell)
                let mut holds = 0;
                for _ in 0..10 {
                    let (mut s, client, npc) = zone_fixture();
                    s.rules.set("Spells:RootBreakCheckChance", "100");
                    s.rules.set("Spells:FearBreakCheckChance", "100");
                    let mut hold = spell(101, effect, 0, 10, true);
                    hold.formula.resist_type = 2;
                    hold.formula.resist_difficulty = -1000;
                    s.spells.insert_for_test(hold.clone());
                    // a resist focus gives a random share of its value: large enough that the share does not matter
                    let buff = spell(104, read, 1_000_000, 10, false);
                    s.spells.insert_for_test(buff.clone());
                    // an owner's case: the NPC holds the client's pet
                    let (caster, target) = if holder == "owner" {
                        let pet = hate_test_npc(
                            &mut s,
                            "",
                            Some((client, crate::pets::pet_type::NORMAL)),
                        );
                        (npc, pet)
                    } else {
                        (client, npc)
                    };
                    let keeper = match holder {
                        "target" => target,
                        _ => client,
                    };
                    let mob = s.spell_mob(keeper).unwrap();
                    s.land_spell(keeper, keeper, &mob, &buff).await;
                    let mob = s.spell_mob(caster).unwrap();
                    s.land_spell(caster, target, &mob, &hold).await;
                    let held = |s: &Server| {
                        let slots = &s.entity.mob_ref(target).unwrap().buffs.slots;
                        slots.iter().flatten().any(|b| b.row.spell_id == 101)
                    };
                    assert!(held(&s));
                    hold.formula.resist_difficulty = if holder == "owner" { 0 } else { 1000 };
                    s.spells.insert_for_test(hold.clone());
                    crate::timer::set_for_test(6001);
                    s.process_spell_ticks().await;
                    holds += i32::from(held(&s));
                }
                // a focus keeps the spell on; the owner's resist breaks it off the pet
                assert_eq!(holds > 5, holder != "owner", "{effect} {holder}: {holds}");
            }
        }
    }

    /// `Mob::DoBuffTic` calls `ResistSpell` only when the break chance's roll succeeds (spell_effects.cpp SE_Root, SE_Fear;
    /// aggro.cpp PassCharismaCheck): a failed roll uses no charge of a resist focus.
    #[tokio::test]
    async fn a_tic_that_rolls_no_break_check_uses_no_resist_focus_charge() {
        for effect in [ROOT, 23, crate::pet_kinds::SE_CHARM] {
            for (chance, charges) in [("0", 5), ("100", 4)] {
                let (mut s, client, npc) = zone_fixture();
                s.rules.set("Spells:RootBreakCheckChance", chance);
                s.rules.set("Spells:FearBreakCheckChance", chance);
                // `Int(0, 99) > chance`: only -1 never checks
                let charm = if chance == "0" { "-1" } else { chance };
                s.rules.set("Spells:CharmBreakCheckChance", charm);
                let mut hold = spell(101, effect, 0, 10, true);
                hold.formula.resist_type = 2;
                s.spells.insert_for_test(hold.clone());
                let mut focus = spell(104, 126, 1_000_000, 10, false);
                focus.numhits = 5;
                focus.numhits_type = 7; // NumHit::MatchingSpells
                s.spells.insert_for_test(focus.clone());
                let mob = s.spell_mob(client).unwrap();
                s.land_spell(client, client, &mob, &focus).await;
                hold.formula.resist_difficulty = -1000;
                s.spells.insert_for_test(hold.clone());
                s.land_spell(client, npc, &mob, &hold).await;
                hold.formula.resist_difficulty = 0;
                s.spells.insert_for_test(hold);
                crate::timer::set_for_test(6001);
                s.process_spell_ticks().await;
                let left = s.entity.clients[&client]
                    .buffs
                    .slots
                    .iter()
                    .flatten()
                    .find(|b| b.row.spell_id == 104)
                    .map(|b| b.row.numhits);
                assert_eq!(left, Some(charges), "{effect} {chance}");
            }
        }
    }

    /// `Mob::SpellEffect` (`Click.Level`): a click of an item with a click level, on oneself, casts at that level,
    /// not the wearer's. Before, the clicker's own level scaled the heal.
    #[tokio::test]
    async fn an_item_click_casts_at_the_click_level() {
        let (mut s, caster, _) = zone_fixture();
        let mut heal = spell(450, se::CURRENT_HP, 100, 0, false);
        heal.formula.formula[0] = 101;
        s.spells.insert_for_test(heal.clone());
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7100;
        d.Click.Level = 60;
        let inst = crate::item_instance::ItemInstance::new(
            Arc::new(d),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        s.cl(caster).unwrap().items.inv.put_item(23, inst);
        s.cl(caster).unwrap().max_hp = 1000;
        let heal_of = |s: &mut Server, slot: Option<i16>| {
            let c = s.cl(caster).unwrap();
            c.set_combat_hp(10);
            c.casting.item_cast_slot = slot;
        };
        let mob = s.spell_mob(caster).unwrap();
        heal_of(&mut s, None);
        s.land_spell(caster, caster, &mob, &heal).await;
        let plain = s.entity.clients[&caster].combat_hp();
        heal_of(&mut s, Some(23));
        s.land_spell(caster, caster, &mob, &heal).await;
        let clicked = s.entity.clients[&caster].combat_hp();
        assert!(clicked > plain, "{clicked} {plain}");
        // the animation packet of the landing says the caster's own level (spells.cpp:3952, spells.cpp:3995), not the
        // click level: `Action_Struct.level` at byte 4
        let own = u32::from(mob.level);
        let c = s.cl(caster).unwrap();
        c.outbox.clear();
        c.casting.item_cast_slot = Some(23);
        s.land_spell(caster, caster, &mob, &heal).await;
        let c = s.cl(caster).unwrap();
        let success: Vec<u32> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Action)
            .filter_map(|(_, b)| pod::read::<Action_Struct>(b).ok())
            .filter(|a| a.effect_flag == 4)
            .map(|a| u32::from(a.level))
            .collect();
        assert_eq!(success, vec![own]);
    }

    /// `SpellEffect::CurrentHPOnce` (SPELL_MANA_BURN, SPELL_LIFE_BURN): Mana Burn deals three times the caster's
    /// mana and empties it, Life Burn the caster's hit points and leaves a quarter of them. Before, both dealt the
    /// spell's own value and left the caster's mana and hit points alone.
    #[tokio::test]
    async fn mana_burn_and_life_burn_take_the_casters_mana_and_hit_points() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let mut burn = spell(SPELL_MANA_BURN, se::CURRENT_HP_ONCE, -1, 0, true);
        burn.formula.no_resist = 1;
        let mut life = spell(SPELL_LIFE_BURN, se::CURRENT_HP_ONCE, -1, 0, true);
        life.formula.no_resist = 1;
        s.spells.insert_for_test(burn.clone());
        s.spells.insert_for_test(life.clone());
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 1000;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 1000;
        s.entity.clients.get_mut(&caster).unwrap().mana = 40;
        s.land_spell(caster, npc, &mob, &burn).await;
        assert_eq!(s.entity.clients[&caster].mana, 0);
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000 - 120);
        s.entity.clients.get_mut(&caster).unwrap().set_combat_hp(20);
        s.land_spell(caster, npc, &mob, &life).await;
        assert_eq!(s.entity.clients[&caster].combat_hp(), 5);
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000 - 120 - 20);
    }

    #[tokio::test]
    async fn buffs_apply_hp_mana_stats_root_snare_and_stun() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let mut bonus = spell(100, 69, 50, 1, false);
        bonus.formula.effect_id[1..4].copy_from_slice(&[97, 4, 15]);
        bonus.formula.formula[1..4].fill(100);
        bonus.formula.base_value[1..4].copy_from_slice(&[60, 7, 3]);
        s.spells.insert_for_test(bonus.clone());
        s.land_spell(caster, caster, &mob, &bonus).await;
        let b = &s.entity.clients[&caster].buffs;
        assert_eq!(
            (
                b.stats.flat_max_hp_change,
                b.stats.mana,
                b.stats.str,
                b.mana_regen
            ),
            (50, 60, 7, 3)
        );
        let root = spell(101, ROOT, 0, 1, true);
        let snare = spell(102, 3, -35, 1, true);
        for entry in [&root, &snare] {
            s.spells.insert_for_test(entry.clone());
            s.land_spell(caster, npc, &mob, entry).await;
        }
        assert!(s.entity.npcs[&npc].buffs.rooted);
        assert_eq!(s.entity.npcs[&npc].buffs.speed, -35);
        s.fade_spell_buff(npc, 0);
        assert!(!s.entity.npcs[&npc].buffs.rooted);
        assert_eq!(s.entity.npcs[&npc].buffs.speed, -35);
        let mut stun = spell(103, STUN, 3000, 0, true);
        stun.formula.max_value[0] = 9;
        s.land_spell(caster, npc, &mob, &stun).await;
        assert!(!s.entity.npcs.get_mut(&npc).unwrap().combat.stun.active());
        stun.formula.max_value[0] = 10;
        s.land_spell(caster, npc, &mob, &stun).await;
        assert!(s.entity.npcs.get_mut(&npc).unwrap().combat.stun.active());
    }

    #[tokio::test]
    async fn a_root_keeps_the_casters_root_break_chance() {
        // SE_Root: buffs[slot].RootBreakChance = the caster's aa + item + spell RootBreakChance (SE 244)
        let (mut s, caster, npc) = zone_fixture();
        let mut mob = s.spell_mob(caster).unwrap();
        mob.aabonuses.more.root_break_chance = 30;
        mob.itembonuses.more.root_break_chance = 10;
        let root = spell(101, ROOT, 0, 1, true);
        s.spells.insert_for_test(root.clone());
        s.land_spell(caster, npc, &mob, &root).await;
        assert_eq!(s.entity.npcs[&npc].buffs.root_break, vec![(0, 101, 40)]);
        // a root of a caster without the bonus records 0
        mob.aabonuses.more.root_break_chance = 0;
        mob.itembonuses.more.root_break_chance = 0;
        s.fade_spell_buff(npc, 0);
        s.land_spell(caster, npc, &mob, &root).await;
        assert_eq!(s.entity.npcs[&npc].buffs.root_break, vec![(0, 101, 0)]);
    }

    /// Mob::SpellEffect raises EVENT_SPELL_EFFECT_CLIENT for a global spell script
    /// (`global/spells/<id>.lua`, upstream GetQIBySpellQuest): the script reads the live zone (the
    /// inventory, the zone store) and moves the client; its non-zero return skips the spell's own
    /// effects (the heal), as upstream. EVENT_SPELL_FADE runs when the buff of a script fades.
    #[tokio::test]
    async fn a_global_spell_script_runs_on_landing_and_moves_the_client() {
        let (mut s, caster, _) = zone_fixture();
        let heal = spell(4000, se::CURRENT_HP, 5, 0, false);
        let buff = spell(4001, 69, 10, 2, false);
        s.spells.insert_for_test(heal.clone());
        s.spells.insert_for_test(buff.clone());
        let dir = std::env::temp_dir().join(format!("zz_spell_scripts_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global/spells")).unwrap();
        std::fs::write(
            dir.join("global/spells/4000.lua"),
            r#"function event_spell_effect(e)
  local client = e.target:CastToClient()
  if client:GetInventory():HasItem(17899, 1, 2) > 1 then return end
  local zone = eq.get_zone_id_by_name("qeynos2")
  client:Message(15, e.spell_id .. " " .. e.caster_id .. " " .. e.buff_slot .. " " .. eq.get_zone_long_name_by_id(zone))
  client:MovePC(zone, eq.get_zone_safe_x(zone), eq.get_zone_safe_y(zone), eq.get_zone_safe_z(zone), client:GetBindHeading())
  return 1
end"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("global/spells/4001.lua"),
            "function event_spell_fade(e) e.target:Message(15, 'faded ' .. e.buff_slot) return 1 end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let mob = s.spell_mob(caster).unwrap();
        let hp = s.entity.clients[&caster].current_hp;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, caster, &mob, &heal).await;
        s.quest_flush().await;
        let c = &s.entity.clients[&caster];
        assert_eq!(c.current_hp, hp, "the script's return skips the heal");
        let (_, p) = c
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_RequestClientZoneChange)
            .expect("MovePC");
        // RequestClientZoneChange_Struct: zone id, instance, y, x, z, heading (the zone's safe spot)
        assert_eq!(u16::from_le_bytes([p[0], p[1]]), 2);
        let f = |o: usize| f32::from_le_bytes(p[o..o + 4].try_into().unwrap());
        assert_eq!((f(4), f(8), f(12), f(16)), (678.0, 114.0, 4.0, 0.0));
        assert_eq!(c.zonesummon_id, 2);
        let text = format!("4000 {caster} -2 North Qeynos");
        assert!(
            c.outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes())),
            "e.spell_id, e.caster_id, e.buff_slot and the zone store reach the script"
        );
        // a fade the script stops (non-zero return) leaves the buff in its slot
        s.land_spell(caster, caster, &mob, &buff).await;
        let slot = s.entity.clients[&caster]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 4001))
            .unwrap();
        s.fade_spell_buff(caster, slot);
        assert!(s.entity.clients[&caster].buffs.slots[slot].is_some());
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ApplySpellsBonuses: a haste buff, a slow with the NPC's slow mitigation, and a regen buff land in the
    /// mob's spell bonuses (the formulas' `haste` reads them).
    #[tokio::test]
    async fn buff_bonuses_reach_the_formula_mob() {
        let (mut s, caster, npc) = zone_fixture();
        let mut haste = spell(200, 11, 150, 100, false);
        haste.formula.effect_id[1] = 0;
        haste.formula.formula[1] = 100;
        haste.formula.base_value[1] = 4; // a positive CurrentHP in a buff: regen
        s.spells.insert_for_test(haste.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &mob, &haste).await;
        let c = &s.entity.clients[&caster];
        assert_eq!((c.buffs.stats.haste, c.buffs.stats.hp_regen), (50, 4));
        assert_eq!(s.spell_mob(caster).unwrap().spellbonuses.haste, 50);
        // the slow (value 40 = -60) on an NPC that mitigates half of it
        s.entity.npcs.get_mut(&npc).unwrap().npc_type = Arc::new({
            let mut t = (*s.entity.npcs[&npc].npc_type).clone();
            t.combat.slow_mitigation = 50;
            t
        });
        let slow = spell(201, 11, 40, 100, true);
        s.spells.insert_for_test(slow.clone());
        s.land_spell(caster, npc, &mob, &slow).await;
        assert_eq!(s.entity.npcs[&npc].buffs.stats.haste, -30);
    }

    /// SE_PetShield: the pet shields its owner for base * 12 s with the spell's mitigations.
    #[tokio::test]
    async fn pet_shield_makes_the_pet_shield_its_owner() {
        let (mut s, owner, npc) = zone_fixture();
        s.entity.npcs.get_mut(&npc).unwrap().pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            0,
            0,
            0,
        ));
        s.entity.npcs.get_mut(&npc).unwrap().position = [1.0; 4];
        s.entity.clients.get_mut(&owner).unwrap().position = [2.0; 4];
        let mut sp = spell(260, PET_SHIELD, 2, 0, false);
        sp.limit_value[0] = 40;
        s.spells.insert_for_test(sp.clone());
        let mob = s.spell_mob(owner).unwrap();
        s.land_spell(owner, npc, &mob, &sp).await;
        let pet = &s.entity.npcs[&npc].combat.shield;
        assert_eq!(pet.shield_target_id, owner);
        // max_value 0: the shielder's mitigation is 50
        assert_eq!(pet.shielder_mitigation, 50);
        let o = &s.entity.clients[&owner].combat.shield;
        assert_eq!((o.shielder_id, o.shield_target_mitigation), (npc, 40));
    }

    /// SE_ApplyEffect: the chance roll, then the limit spell is cast on the target.
    #[tokio::test]
    async fn apply_effect_casts_the_limit_spell() {
        let (mut s, caster, npc) = zone_fixture();
        let mut hit = spell(210, se::CURRENT_HP, -30, 0, true);
        hit.formula.target_type = 5;
        s.spells.insert_for_test(hit);
        let mut apply = spell(211, 374, 100, 0, true);
        apply.limit_value[0] = 210;
        s.spells.insert_for_test(apply.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &apply).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 70);
        // 0 percent never fires
        let mut never = spell(212, 374, 0, 0, true);
        never.limit_value[0] = 210;
        s.land_spell(caster, npc, &mob, &never).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 70);
    }

    /// SE_SpellTrigger: chances adding up to 100 share one roll and cast one spell.
    #[tokio::test]
    async fn spell_trigger_casts_exactly_one_of_a_group() {
        let (mut s, caster, npc) = zone_fixture();
        for (id, hp) in [(220, -10), (221, -20)] {
            let mut sp = spell(id, se::CURRENT_HP, hp, 0, true);
            sp.formula.target_type = 5;
            s.spells.insert_for_test(sp);
        }
        let mut group = spell(222, 340, 40, 0, true);
        group.formula.effect_id[1] = 340;
        group.formula.base_value[1] = 60;
        group.limit_value[0] = 220;
        group.limit_value[1] = 221;
        s.spells.insert_for_test(group.clone());
        let mob = s.spell_mob(caster).unwrap();
        for _ in 0..4 {
            let before = s.entity.npcs[&npc].current_hp;
            s.land_spell(caster, npc, &mob, &group).await;
            let lost = before - s.entity.npcs[&npc].current_hp;
            assert!(
                lost == 10 || lost == 20,
                "one spell of the group, got {lost}"
            );
        }
    }

    /// The counter effects: a poison buff lands with its counters, a weak cure takes some off, a strong
    /// cure takes the rest and ends the buff (with SE_CastOnCurer / SE_CastOnCure spells).
    #[tokio::test]
    async fn cures_pay_off_counters_in_slot_order() {
        let (mut s, caster, npc) = zone_fixture();
        let poison = spell(230, 36, 5, 100, true);
        s.spells.insert_for_test(poison.clone());
        s.spells
            .insert_for_test(spell(231, se::CURRENT_HP, -9, 0, true));
        let mut cure = spell(232, 36, -3, 0, true);
        cure.formula.effect_id[1] = 387; // SE_CastOnCure
        cure.formula.base_value[1] = 231;
        s.spells.insert_for_test(cure.clone());
        let mut full = spell(233, 36, -9, 0, true);
        full.formula.detrimental = false;
        s.spells.insert_for_test(full.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &poison).await;
        assert_eq!(
            s.entity.npcs[&npc].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .counters,
            5
        );
        s.land_spell(caster, npc, &mob, &cure).await;
        assert_eq!(
            s.entity.npcs[&npc].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .counters,
            2
        );
        // the half cure does not end it and casts nothing
        assert_eq!(s.entity.npcs[&npc].current_hp, 100);
        s.land_spell(caster, npc, &mob, &full).await;
        assert!(s.entity.npcs[&npc].buffs.slots[0].is_none());
    }

    /// DoBuffTic: SE_CastOnFadeEffect casts its spell on the last tic.
    #[tokio::test]
    async fn cast_on_fade_effect_fires_on_the_last_tic() {
        let (mut s, caster, npc) = zone_fixture();
        let mut tick_hit = spell(241, se::CURRENT_HP, -11, 0, true);
        tick_hit.formula.target_type = 5;
        s.spells.insert_for_test(tick_hit);
        let mut buff = spell(240, 289, 241, 1, true);
        buff.formula.effect_id[1] = 254;
        s.spells.insert_for_test(buff.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &buff).await;
        for t in 1..=3 {
            crate::timer::set_for_test(6001 * t);
            s.process_spell_ticks().await;
        }
        assert_eq!(s.entity.npcs[&npc].current_hp, 89);
    }

    /// SE_DispelBeneficial / SE_DispelDetrimental (chance out of 1000, one buff) and SE_Purify, and the
    /// `nodispell` flag that protects a buff.
    #[tokio::test]
    async fn dispels_take_buffs_of_their_kind() {
        let (mut s, caster, npc) = zone_fixture();
        // a player's beneficial spell holds on an NPC only when it allows that
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[38] = 1;
        let mob = s.spell_mob(caster).unwrap();
        let mut good = spell(250, 1, 10, 100, false);
        good.formula.good_effect = 1;
        let mut safe = spell(251, 2, 10, 100, false);
        safe.dispel_flag = 1;
        safe.formula.good_effect = 1;
        let bad = spell(252, 36, 3, 100, true);
        for sp in [&good, &safe, &bad] {
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, npc, &mob, sp).await;
        }
        let ids = |s: &Server| -> Vec<u16> {
            s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .flatten()
                .map(|b| b.row.spell_id)
                .collect()
        };
        assert_eq!(ids(&s), vec![250, 251, 252]);
        // the dispel flag is 0 for a buff a dispel can take (the column default is -1)
        let mut takeable = spell(253, 4, 10, 100, false);
        takeable.dispel_flag = 0;
        takeable.formula.good_effect = 1;
        s.spells.insert_for_test(takeable.clone());
        s.land_spell(caster, npc, &mob, &takeable).await;
        let mut dispel = spell(254, 209, 1000, 0, true);
        dispel.formula.base_value[0] = 1000;
        s.spells.insert_for_test(dispel.clone());
        s.land_spell(caster, npc, &mob, &dispel).await;
        assert_eq!(
            ids(&s),
            vec![250, 251, 252],
            "the one takeable beneficial buff went"
        );
        let mut hurt = spell(255, 154, 1000, 0, true);
        hurt.formula.base_value[0] = 1000;
        s.spells.insert_for_test(hurt.clone());
        s.land_spell(caster, npc, &mob, &hurt).await;
        assert_eq!(ids(&s), vec![250, 251, 252], "nodispell -1 buffs stay");
        let purify = spell(256, 291, 5, 0, false);
        s.spells.insert_for_test(purify.clone());
        s.land_spell(caster, npc, &mob, &purify).await;
        assert_eq!(
            ids(&s),
            vec![250, 251],
            "Purify removes the detrimental one"
        );
    }

    /// Mob::DispelMagic passes `caster->GetCasterLevel(spell_id)` to TryDispel: the effective casting level of
    /// the caster's buffs counts. Here the plain level 10 against a buff of level 30 dispels one time in seven
    /// (14 %); with 20 more levels and a modifier of 12 it is certain (109 %). Before, the plain level was used.
    #[tokio::test]
    async fn a_dispel_counts_the_effective_casting_level_of_its_caster() {
        let (mut s, caster, npc) = zone_fixture();
        // a player's beneficial spell holds on an NPC only when it allows that
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[38] = 1;
        let mob = s.spell_mob(caster).unwrap();
        let mut ward = spell(270, 4, 10, 100, false);
        ward.dispel_flag = 0;
        ward.formula.good_effect = 1;
        s.spells.insert_for_test(ward.clone());
        let cancel = spell(271, 27, 12, 0, true);
        s.spells.insert_for_test(cancel.clone());
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .mob
            .buffs
            .stats
            .more
            .effective_casting_level = 20;
        assert_eq!(s.effective_caster_level(caster), Some(30));
        s.land_spell(caster, npc, &mob, &ward).await;
        for b in s.buffs_mut(npc).unwrap().slots.iter_mut().flatten() {
            b.row.caster_level = 30;
        }
        let held = |s: &Server| {
            s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 270)
        };
        assert!(held(&s));
        s.land_spell(caster, npc, &mob, &cancel).await;
        assert!(!held(&s), "the dispel takes the ward");
    }

    /// SE_Illusion: an NPC takes the race of the spell, and gets its own back when the buff fades.
    #[tokio::test]
    async fn illusion_changes_the_race_until_the_buff_fades() {
        let (mut s, caster, npc) = zone_fixture();
        let mut ill = spell(260, 58, 128, 100, false);
        ill.formula.effect_id[0] = 58;
        s.spells.insert_for_test(ill.clone());
        let before = s.entity.npcs[&npc].race;
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &ill).await;
        assert_eq!(s.entity.npcs[&npc].race, 128);
        s.fade_spell_buff(npc, 0);
        assert_eq!(s.entity.npcs[&npc].race, before);
    }

    /// SE_SummonItem: the item lands on the cursor of the client, with the charges the formula gives up to
    /// the stack size.
    #[tokio::test]
    async fn summon_item_puts_the_item_on_the_cursor() {
        use crate::item_data::{DbItems, ItemData};
        let (mut s, caster, _npc) = zone_fixture();
        let mut src = DbItems::default();
        let mut food: ItemData = eq_rof2::pod::zeroed();
        food.ID = 5000;
        food.Stackable = 1;
        food.StackSize = 20;
        src.insert(food);
        s.items.source = Box::new(src);
        s.entity.clients.get_mut(&caster).unwrap().items.loaded = true;
        let mut sp = spell(270, 32, 5000, 0, false);
        sp.formula.formula[0] = 100;
        s.spells.insert_for_test(sp.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &mob, &sp).await;
        let c = &s.entity.clients[&caster];
        let item = c.items.inv.cursor_item().expect("on the cursor");
        assert_eq!((item.id(), item.charges), (5000, 20));
    }

    /// SE_Mez: the buff makes the mob mezzed (and it ends with the buff); a mesmerize-immune NPC, or one
    /// over the spell's maximum level, refuses and hates the caster.
    #[tokio::test]
    async fn mez_sets_the_flag_and_immunities_refuse_it() {
        let (mut s, caster, npc) = zone_fixture();
        let mut mez = spell(280, 31, 0, 100, true);
        mez.formula.max_value[0] = 20;
        s.spells.insert_for_test(mez.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &mez).await;
        assert!(s.entity.npcs[&npc].buffs.mezzed);
        s.fade_spell_buff(npc, 0);
        assert!(!s.entity.npcs[&npc].buffs.mezzed);
        // too high a level for the spell
        let mut low = mez.clone();
        low.id = 281;
        low.formula.max_value[0] = 5;
        s.spells.insert_for_test(low.clone());
        s.land_spell(caster, npc, &mob, &low).await;
        assert!(s.entity.npcs[&npc].buffs.slots.iter().all(Option::is_none));
        assert!(s.entity.npcs[&npc].combat.hate.contains(caster));
        // immune
        let immune = s.add_npc(Npc::new(
            Arc::new(NpcType {
                level: 10,
                max_hp: 100,
                current_hp: 100,
                special_abilities: "13,1".into(),
                ..Default::default()
            }),
            0,
            [2.0; 4],
            None,
        ));
        s.land_spell(caster, immune, &mob, &mez).await;
        assert!(
            s.entity.npcs[&immune]
                .buffs
                .slots
                .iter()
                .all(Option::is_none)
        );
    }

    /// `Mob::GetCHA()` of an NPC caster is its npc_types.cha, which `ResistSpell` reads for the charisma check of
    /// a charm, mez or fear (a CHA of 300 takes 45 off the target's resist chance, a CHA of 0 adds 42). Before,
    /// the NPC's charisma was 0, so a dragon's mez resisted as if its CHA were 0.
    #[tokio::test]
    async fn an_npc_caster_carries_its_charisma_into_the_resist_check() {
        let (mut s, _caster, _npc) = zone_fixture();
        let mut t = NpcType {
            level: 60,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        t.combat.charisma = 300;
        let id = s.add_npc(Npc::new(Arc::new(t), 0, [3.0; 4], None));
        assert_eq!(s.spell_mob(id).unwrap().cha, 300);
    }

    /// Silence, Amnesia and Divine Aura follow their buffs.
    #[tokio::test]
    async fn silence_and_divine_aura_follow_the_buff() {
        let (mut s, caster, _npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        for (id, effect) in [(290u16, 96), (291, 40)] {
            let sp = spell(id, effect, 0, 100, false);
            s.spells.insert_for_test(sp.clone());
            s.land_spell(caster, caster, &mob, &sp).await;
        }
        let b = &s.entity.clients[&caster].buffs;
        assert!(b.silenced && b.divine_aura && !b.mezzed && !b.amnesiac);
    }

    /// SE_Hate adds hate on landing, a negative value lowers it (never under 1), SE_WipeHateList at 100
    /// percent makes the target forget.
    #[tokio::test]
    async fn hate_and_memory_blur_effects() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let up = spell(300, 192, 500, 0, true);
        s.spells.insert_for_test(up.clone());
        s.land_spell(caster, npc, &mob, &up).await;
        let before = s.entity.npcs[&npc].combat.hate.hate_of(caster);
        assert!(before >= 500, "{before}");
        let down = spell(301, 192, -100000, 0, true);
        s.spells.insert_for_test(down.clone());
        s.land_spell(caster, npc, &mob, &down).await;
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(caster), 1);
        let blur = spell(302, 63, 100, 0, true);
        s.spells.insert_for_test(blur.clone());
        s.land_spell(caster, npc, &mob, &blur).await;
        assert!(!s.entity.npcs[&npc].combat.hate.contains(caster));
    }

    /// `Mob::AddToHateList` returns for an attacker with BeingAggroImmunity (attack.cpp:3150), a spell's hate included: a client's pet that has
    /// it casts a detrimental spell and is not hated for it.
    #[tokio::test]
    async fn a_pet_with_being_aggro_immunity_is_not_hated_for_its_spell() {
        for immune in [false, true] {
            let (mut s, owner, npc) = zone_fixture();
            let mut t = (*s.entity.npcs[&npc].npc_type).clone();
            t.special_abilities = "25,1".into();
            let mut pet = crate::npc::Npc::new(
                std::sync::Arc::new(if immune { t } else { Default::default() }),
                0,
                [0.0; 4],
                None,
            );
            pet.pet = Some(crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                crate::pets::pet_type::NORMAL,
                0,
                0,
            ));
            pet.ai.special[crate::aggro::BEING_AGGRO_IMMUNITY] = i32::from(immune);
            let pet = s.add_npc(pet);
            s.spell_hate(pet, npc, 100, 0);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(pet),
                !immune,
                "immune {immune}"
            );
        }
    }

    /// `Mob::AddToHateList`: ClientAggroImmunity (49) is for a client attacker and NPCAggroImmunity (50) for an NPC one, so a
    /// client's pet is kept off the list by 50 and not by 49, whatever the npc_type string says.
    #[tokio::test]
    async fn a_spells_hate_follows_the_immunity_of_the_casters_kind() {
        for (ability, hated) in [(49, true), (50, false)] {
            let (mut s, owner, npc) = zone_fixture();
            s.entity.npcs.get_mut(&npc).unwrap().ai.special[ability] = 1;
            let mut pet =
                crate::npc::Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
            pet.pet = Some(crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                crate::pets::pet_type::NORMAL,
                0,
                0,
            ));
            let pet = s.add_npc(pet);
            s.spell_hate(pet, npc, 100, 0);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(pet),
                hated,
                "ability {ability}"
            );
            s.spell_hate(owner, npc, 100, 0);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(owner),
                ability != 49,
                "owner, ability {ability}"
            );
        }
    }

    /// A mob with `n` for the NPC type's special abilities, a pet of `owner` when given
    fn hate_test_npc(s: &mut Server, abilities: &str, owner: Option<(u16, u8)>) -> u16 {
        let mut n = crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: 10,
                special_abilities: abilities.into(),
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        if let Some((owner, kind)) = owner {
            n.pet = Some(crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                kind,
                0,
                0,
            ));
        }
        s.add_npc(n)
    }

    /// `AddToHateList` sets the primary aggro flag and runs `AddRampage` before any refusal (attack.cpp:3076-3087): a spell's hate
    /// on a rampaging NPC does the same, though the NPC refuses the caster. Before, the spell path did neither.
    #[tokio::test]
    async fn a_spells_hate_flags_primary_aggro_and_adds_the_rampage_before_the_refusals() {
        for refused in [false, true] {
            let (mut s, caster, _npc) = zone_fixture();
            let abilities = if refused { "3,1^24,1" } else { "3,1" };
            let target = hate_test_npc(&mut s, abilities, None);
            s.spell_hate(caster, target, 10, 0);
            let n = &s.entity.npcs[&target];
            assert!(n.ai.primary_aggro, "refused {refused}");
            assert!(n.combat.rampage.contains(&caster), "refused {refused}");
            assert_eq!(
                n.combat.hate.contains(caster),
                !refused,
                "refused {refused}"
            );
        }
    }

    /// A buff tic adds no caster or pet owner who is not on the list already (`AddEntToHateList(.., !iBuffTic)`, attack.cpp:3182
    /// and :3247), but the damage of a tic is credited to one who is. Before, a tic returned before anything of the sort.
    #[tokio::test]
    async fn a_tic_adds_nobody_new_to_the_hate_list() {
        let (mut s, owner, _npc) = zone_fixture();
        // the caster is a pet of a client: its owner joins the list with it, unless it is a tic
        for (tic, listed, pet_on, owner_on) in [
            (false, false, true, true),
            (true, false, false, false),
            (true, true, true, false),
        ] {
            let target = hate_test_npc(&mut s, "", None);
            let pet = hate_test_npc(&mut s, "", Some((owner, crate::pets::pet_type::NORMAL)));
            if listed {
                s.entity
                    .npcs
                    .get_mut(&target)
                    .unwrap()
                    .combat
                    .hate
                    .add(pet, 1, 0);
            }
            s.spell_hate_ex(pet, target, 5, 7, tic);
            let n = &s.entity.npcs[&target];
            assert_eq!(
                n.combat.hate.contains(pet),
                pet_on,
                "tic {tic} listed {listed}"
            );
            assert_eq!(
                n.combat.hate.contains(owner),
                owner_on,
                "owner, tic {tic} listed {listed}"
            );
            if listed {
                // the 1 it had and the tic's 5 (the pet's hate modifier is 100)
                assert_eq!(
                    n.combat.hate.hate_of(pet),
                    6,
                    "the tic's hate counts for one on the list"
                );
            }
        }
    }

    /// A swarm pet of a bot is a pet of the bot to `AddToHateList` (`GetOwner()`, attack.cpp:3189): the target hates the bot (the
    /// owner block, :3247) and what hears of the hit hears of the bot. Before, a swarm pet had no owner there.
    #[tokio::test]
    async fn a_bots_swarm_pet_hate_goes_on_as_the_bot() {
        let (mut s, client, _npc) = zone_fixture();
        s.rules.set("Bots:Enabled", "true");
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        s.entity.npcs.get_mut(&bot).unwrap().current_hp = 100;
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(client);
        let swarm_info = |owner: u16| crate::pet_kinds::SwarmInfo {
            owner,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        };
        let pet = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&pet).unwrap().swarm = Some(swarm_info(bot));
        let target = hate_test_npc(&mut s, "", None);
        let listener = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&listener).unwrap().swarm = Some(swarm_info(target));
        s.add_to_hate_list_spell(pet, target, 10, 0, false);
        let hate = |s: &Server, who: u16, of: u16| s.entity.npcs[&of].combat.hate.contains(who);
        assert!(hate(&s, pet, target), "the swarm pet");
        assert!(hate(&s, bot, target), "its owner, the bot");
        assert!(hate(&s, bot, listener), "what hears of it hears of the bot");
        assert!(!hate(&s, pet, listener), "not of the swarm pet");
    }

    /// `AddEntToHateList` on an entry that is there refreshes its `last_modified` (hate_list.cpp:220-224): the swarm pets that
    /// hear of the caster again, and the owner of a pet that a tic hits (:3247, `!iBuffTic` only keeps a new one off).
    #[tokio::test]
    async fn a_spells_hate_refreshes_the_entries_it_tells_the_pets_and_owners_of() {
        let (mut s, owner, _npc) = zone_fixture();
        let target = hate_test_npc(&mut s, "", None);
        let pet = hate_test_npc(&mut s, "", Some((owner, crate::pets::pet_type::NORMAL)));
        let swarm = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&swarm).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: target,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        crate::timer::set_for_test(1000);
        for (who, of) in [(pet, swarm), (owner, target), (pet, target)] {
            s.entity
                .npcs
                .get_mut(&of)
                .unwrap()
                .combat
                .hate
                .add(who, 5, 0);
        }
        crate::timer::set_for_test(9000);
        // a tic: the pet and its owner are on the list, so both are touched; the swarm pet hears of the pet again
        s.add_to_hate_list_spell(pet, target, 3, 0, true);
        let modified =
            |s: &Server, who: u16, of: u16| s.entity.npcs[&of].combat.hate.modified_of(who);
        assert_eq!(
            modified(&s, pet, swarm),
            Some(9000),
            "the swarm pet's entry is refreshed"
        );
        assert_eq!(
            modified(&s, owner, target),
            Some(9000),
            "the owner's entry is refreshed on a tic"
        );
        assert_eq!(
            s.entity.npcs[&swarm].combat.hate.hate_of(pet),
            5,
            "with no hate"
        );
    }

    /// With `Bots:Enabled` a bot's pet that hits gives way to its bot for the rest of `AddToHateList` (attack.cpp:3189-3191): the
    /// target's swarm pets hear of the bot, by the immunity to a bot. A bot with no owner in the zone ends it at :3196 and :3203:
    /// no owner block and no pets are told. Before, the pet itself was told, and an unowned bot did not end anything.
    #[tokio::test]
    async fn a_bots_pets_hate_goes_on_as_the_bot_and_ends_without_an_owner_in_the_zone() {
        // (the bot's owner dead, the bot's immunity to bots set or not) -> (the swarm pet hears of the bot, the bot is listed)
        for (owner_dead, bot_immune, swarm_hears_bot, bot_listed) in [
            (false, false, true, true),
            (false, true, false, true),
            (true, false, false, false),
        ] {
            let (mut s, client, _npc) = zone_fixture();
            s.rules.set("Bots:Enabled", "true");
            s.entity.clients.get_mut(&client).unwrap().combat.dead = owner_dead;
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 7,
                owner_id: 1,
                name: "Botty".into(),
                race: 1,
                class_: 1,
                level: 60,
                ..Default::default()
            };
            let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
            s.entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .owner = Some(client);
            s.entity.npcs.get_mut(&bot).unwrap().current_hp = 100;
            let pet = hate_test_npc(&mut s, "", Some((bot, crate::pets::pet_type::NORMAL)));
            let target = hate_test_npc(&mut s, "", None);
            let swarm = hate_test_npc(&mut s, if bot_immune { "56,1" } else { "" }, None);
            s.entity.npcs.get_mut(&swarm).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: target,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            s.add_to_hate_list_spell(pet, target, 10, 0, false);
            let hate = |s: &Server, who: u16, of: u16| s.entity.npcs[&of].combat.hate.contains(who);
            let case = format!("owner dead {owner_dead} immune {bot_immune}");
            assert!(hate(&s, pet, target), "{case}: the pet is on the list");
            assert_eq!(
                hate(&s, bot, target),
                bot_listed,
                "{case}: its bot (the owner block)"
            );
            assert_eq!(
                hate(&s, bot, swarm),
                swarm_hears_bot,
                "{case}: the swarm pet hears of the bot"
            );
            assert!(!hate(&s, pet, swarm), "{case}: not of the pet");
        }
    }

    /// A bot's `GetOwner()` is its owner client (bot.cpp:5654-5661): the bot refuses to hate it (attack.cpp:3146).
    #[tokio::test]
    async fn a_bot_refuses_its_owner_client_as_a_foe() {
        let (mut s, client, npc) = zone_fixture();
        s.rules.set("Bots:Enabled", "true");
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(client);
        assert!(s.hate_refused(bot, client), "its owner client");
        assert!(!s.hate_refused(bot, npc), "another mob");
    }

    /// A swarm pet that hates somebody tells its NPC owner (attack.cpp:3271-3285: `my_owner` is the swarm owner); the owner's own
    /// pets are told as before.
    #[tokio::test]
    async fn a_swarm_pet_tells_its_npc_owner_who_it_hates() {
        let (mut s, _client, _npc) = zone_fixture();
        let owner = hate_test_npc(&mut s, "", None);
        let pet = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&pet).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        let foe = hate_test_npc(&mut s, "", None);
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .combat
            .hate
            .add(foe, 5, 0);
        s.pets_tick();
        assert!(s.entity.npcs[&owner].combat.hate.contains(foe), "the owner");
    }

    /// What a swarm pet tells its owner is one way: the owner's own haters reach the pet only through the swarm's own rule, which
    /// has the pet's immunity to the kind of mob (entity.cpp:4351-4354). A client that hates the owner is not told to a pet with
    /// ClientAggroImmunity, though the owned-pet rule has only its NPC immunity to go by.
    #[tokio::test]
    async fn the_owner_of_a_swarm_pet_does_not_tell_it_by_the_pet_rule() {
        let (mut s, client, _npc) = zone_fixture();
        let owner = hate_test_npc(&mut s, "", None);
        let pet = hate_test_npc(&mut s, "49,1", None);
        s.entity.npcs.get_mut(&pet).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.entity
            .npcs
            .get_mut(&owner)
            .unwrap()
            .combat
            .hate
            .add(client, 5, 0);
        s.pets_tick();
        assert!(!s.entity.npcs[&pet].combat.hate.contains(client));
    }

    fn hate_test_bot(s: &mut Server) -> u16 {
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        s.entity.npcs.get_mut(&bot).unwrap().current_hp = 100;
        bot
    }

    /// A swarm pet tells its owner who it hates only where `AddToHateList` does (attack.cpp:3271-3285): not past the owner's
    /// AggroImmunity, nor past the pet's own immunity to the kind of mob the owner is (BotAggroImmunity for a bot, NPCAggroImmunity
    /// for an NPC; a bot is no `IsNPC()`), and with no hate. Before, the owner was told whatever they were, with hate 1.
    #[tokio::test]
    async fn a_swarm_pet_tells_its_owner_but_not_past_the_immunities() {
        // (the owner is a bot, the owner's AggroImmunity, the pet's abilities) -> told
        for (bot_owner, owner_immune, pet_abilities, told) in [
            (false, false, "", true),
            (false, true, "", false),
            (false, false, "50,1", false),
            (false, false, "56,1", true),
            (true, false, "56,1", false),
            (true, false, "50,1", true),
            (true, true, "", false),
        ] {
            let (mut s, _client, _npc) = zone_fixture();
            s.rules.set("Bots:Enabled", "true");
            let owner = if bot_owner {
                hate_test_bot(&mut s)
            } else {
                hate_test_npc(&mut s, "", None)
            };
            s.entity.npcs.get_mut(&owner).unwrap().ai.special[24] = i32::from(owner_immune);
            let pet = hate_test_npc(&mut s, pet_abilities, None);
            s.entity.npcs.get_mut(&pet).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                owner,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            let foe = hate_test_npc(&mut s, "", None);
            s.entity
                .npcs
                .get_mut(&pet)
                .unwrap()
                .combat
                .hate
                .add(foe, 5, 0);
            s.pets_tick();
            let case = format!("bot {bot_owner} owner immune {owner_immune} pet {pet_abilities:?}");
            let l = &s.entity.npcs[&owner].combat.hate;
            assert_eq!(l.contains(foe), told, "{case}");
            if told {
                assert_eq!(l.hate_of(foe), 0, "{case}: no hate");
            }
        }
    }

    /// `AddTempPetsToHateList` refuses by the kind of mob that is to hate: BotAggroImmunity for a bot, ClientAggroImmunity for a
    /// client, NPCAggroImmunity for what is neither (entity.cpp:4351-4354; a bot is no `IsNPC()`).
    #[tokio::test]
    async fn a_swarm_pet_hears_of_a_bot_by_the_immunity_to_bots_only() {
        for (abilities, bot_hears, npc_hears) in [
            ("", true, true),
            ("56,1", false, true),
            ("50,1", true, false),
            ("24,1", false, false),
        ] {
            let (mut s, _client, _npc) = zone_fixture();
            s.rules.set("Bots:Enabled", "true");
            let owner = hate_test_npc(&mut s, "", None);
            let pet = hate_test_npc(&mut s, abilities, None);
            s.entity.npcs.get_mut(&pet).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                owner,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            let bot = hate_test_bot(&mut s);
            let other = hate_test_npc(&mut s, "", None);
            for who in [bot, other] {
                s.entity
                    .npcs
                    .get_mut(&owner)
                    .unwrap()
                    .combat
                    .hate
                    .add(who, 5, 0);
            }
            s.pets_tick();
            let l = &s.entity.npcs[&pet].combat.hate;
            assert_eq!(l.contains(bot), bot_hears, "a bot, pet {abilities:?}");
            assert_eq!(l.contains(other), npc_hears, "an NPC, pet {abilities:?}");
        }
    }

    /// The first mark of a swarm pet on a target that is its own owner: the owner is refused (a swarm pet's `GetOwner()` is its
    /// swarm owner, attack.cpp:3146), but AddRampage and the target lock still run (aa.cpp:149-163).
    #[tokio::test]
    async fn a_swarm_pet_cast_at_its_owner_still_marks_the_rampage_and_the_lock() {
        let (mut s, client, _npc) = zone_fixture();
        let made = hate_test_npc(&mut s, "3,1", None);
        let mut npc = s.entity.npcs.remove(&made).unwrap();
        npc.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: client,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.swarm_pet_first_mark(&mut npc, client, client, 1000, true);
        assert!(npc.combat.rampage.contains(&client), "AddRampage");
        assert!(!npc.combat.hate.contains(client), "no hate for the owner");
        assert_eq!(npc.swarm.as_ref().unwrap().target, client, "the lock");
    }

    /// What an owner tells its pet is what `AddToHateList` tells it (attack.cpp:3252-3265): not past the pet's AggroImmunity, nor its
    /// immunity to the kind of mob the owner is (BotAggroImmunity for a bot, NPCAggroImmunity for an NPC), and never a familiar.
    #[tokio::test]
    async fn an_owner_tells_its_pet_but_not_past_the_pets_immunities() {
        use crate::pets::pet_type::{FAMILIAR, NORMAL};
        // (the owner is a bot, the pet's kind and abilities) -> told
        for (bot_owner, kind, abilities, told) in [
            (false, NORMAL, "", true),
            (false, NORMAL, "24,1", false),
            (false, NORMAL, "50,1", false),
            (false, NORMAL, "56,1", true),
            (false, FAMILIAR, "", false),
            (true, NORMAL, "", true),
            (true, NORMAL, "56,1", false),
            (true, NORMAL, "50,1", true),
        ] {
            let (mut s, _client, _npc) = zone_fixture();
            s.rules.set("Bots:Enabled", "true");
            let owner = if bot_owner {
                hate_test_bot(&mut s)
            } else {
                hate_test_npc(&mut s, "", None)
            };
            let pet = hate_test_npc(&mut s, abilities, Some((owner, kind)));
            let foe = hate_test_npc(&mut s, "", None);
            s.entity
                .npcs
                .get_mut(&owner)
                .unwrap()
                .combat
                .hate
                .add(foe, 5, 0);
            s.pets_tick();
            assert_eq!(
                s.entity.npcs[&pet].combat.hate.contains(foe),
                told,
                "bot owner {bot_owner} kind {kind} abilities {abilities:?}"
            );
        }
    }

    /// A pet tells its owner only when it has no pet of its own (`else if (my_owner)`, attack.cpp:3252-3271): then it tells that pet.
    #[tokio::test]
    async fn a_pet_with_a_pet_of_its_own_does_not_tell_its_owner() {
        use crate::pets::pet_type::NORMAL;
        for (has_pet, owner_told) in [(false, true), (true, false)] {
            let (mut s, _client, _npc) = zone_fixture();
            let owner = hate_test_npc(&mut s, "", None);
            let pet = hate_test_npc(&mut s, "", Some((owner, NORMAL)));
            let grand = has_pet.then(|| hate_test_npc(&mut s, "", Some((pet, NORMAL))));
            let foe = hate_test_npc(&mut s, "", None);
            s.entity
                .npcs
                .get_mut(&pet)
                .unwrap()
                .combat
                .hate
                .add(foe, 5, 0);
            s.pets_tick();
            assert_eq!(
                s.entity.npcs[&owner].combat.hate.contains(foe),
                owner_told,
                "pet has a pet: {has_pet}"
            );
            if let Some(g) = grand {
                assert!(s.entity.npcs[&g].combat.hate.contains(foe), "its pet");
            }
        }
    }

    /// A locked swarm pet (`Spells:SwarmPetTargetLock`, aa.cpp:164-167) takes AggroImmunity, and leaves when it goes for another
    /// target (`NPC::SetTarget` -> `TryDepopTargetLockedPets`, npc.cpp:537, pets.cpp:319-331); one that is not locked does not.
    #[tokio::test]
    async fn a_locked_swarm_pet_is_immune_and_leaves_when_it_switches_targets() {
        let (mut s, client, _npc) = zone_fixture();
        let foe = hate_test_npc(&mut s, "", None);
        let other = hate_test_npc(&mut s, "", None);
        let make = |s: &mut Server, lock: bool| {
            let made = hate_test_npc(s, "", None);
            let mut npc = s.entity.npcs.remove(&made).unwrap();
            npc.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: client,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            s.swarm_pet_first_mark(&mut npc, client, foe, 1000, lock);
            s.add_npc(npc)
        };
        let (locked, free) = (make(&mut s, true), make(&mut s, false));
        assert_eq!(s.entity.npcs[&locked].ai.special[24], 1, "AggroImmunity");
        assert_eq!(s.entity.npcs[&free].ai.special[24], 0, "not locked");
        for id in [locked, free] {
            s.entity.npcs.get_mut(&id).unwrap().combat.target = Some(foe);
        }
        s.pets_tick();
        assert!(!s.entity.npcs[&locked].p_depop, "its own target");
        for id in [locked, free] {
            s.entity.npcs.get_mut(&id).unwrap().combat.target = Some(other);
        }
        s.pets_tick();
        assert!(s.entity.npcs[&locked].p_depop, "another target");
        assert!(!s.entity.npcs[&free].p_depop, "not locked");
    }

    /// A detrimental single target spell lands on a player a delayed death keeps at -5 (the target list and `SpellOnTarget` have no hit
    /// point check, spells.cpp:3915), as it does on one at full health. (The target list holds the player by `attack_allowed`: the
    /// fallbacks of `spells.rs` for a target the list dropped are not reached from here.)
    #[tokio::test]
    async fn a_detrimental_spell_lands_on_a_player_at_minus_5() {
        let (mut s, caster, _npc) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().pp.pvp = 1;
        s.entity.clients.get_mut(&caster).unwrap().pp.gm = 0;
        let mut v = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        v.client_state = ClientState::Connected;
        v.conn_state = ConnState::ClientConnectFinished;
        v.name = b"Victim".to_vec();
        v.pp.pvp = 1;
        v.aa.bonuses.delay_death = 1000;
        let victim = s.entity.add_client(v);
        s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(-5);
        let mut nuke = SpellData::from_row(SpellsNew::default(), 31_902);
        nuke.formula.effect_id = [254; 12];
        nuke.formula.effect_id[0] = 79;
        nuke.formula.formula[0] = 100;
        nuke.formula.base_value[0] = -40;
        nuke.formula.target_type = 5;
        nuke.formula.detrimental = true;
        nuke.formula.classes = [255; 16];
        let nuke = Arc::new(nuke);
        s.spells.insert_for_test((*nuke).clone());
        s.spell_finished(caster, victim, &nuke).await;
        let hp = s.entity.clients[&victim].combat_hp();
        assert!(hp < -5, "the nuke landed: {hp}");
    }

    /// A locked swarm pet engaged on `client`, its swarm owner a stand-in id that is no mob.
    fn locked_pet_on(s: &mut Server, client: u16, abilities: &str) -> u16 {
        let made = hate_test_npc(s, abilities, None);
        let mut npc = s.entity.npcs.remove(&made).unwrap();
        npc.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: made.wrapping_add(1000),
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.swarm_pet_first_mark(&mut npc, made.wrapping_add(1000), client, 1000, true);
        npc.combat.target = Some(client);
        s.add_npc(npc)
    }

    /// Every way of taking a locked swarm pet's target off it that is a `SetTarget` in C++ leaves the pet depopped
    /// (`TryDepopTargetLockedPets`, pets.cpp:319-331): Fading Memories and Escape, the zone clearing a player's aggro, a player leaving the
    /// water, a quest's `RemoveFromHateList` and `SetTarget`, and a `HateSummon` with nobody on the list.
    #[tokio::test]
    async fn the_paths_that_take_a_locked_pets_target_off_it_depop_it() {
        use eq_quest_lua::{HostAction, MobOp};
        for path in 0..6 {
            let (mut s, client, _npc) = zone_fixture();
            // (Summon level 1, hurt: a pet that pulls by HateSummon; underwater for the water path)
            let pet = locked_pet_on(&mut s, client, "1,1");
            {
                let n = s.entity.npcs.get_mut(&pet).unwrap();
                Arc::make_mut(&mut n.npc_type).underwater = true;
                n.current_hp = 500;
                n.max_hp = 1000;
            }
            match path {
                0 => s.remove_from_targets(client, 0, false),
                1 => s.clear_aggro(client),
                2 => s.clear_water_aggro(client),
                3 => {
                    s.quest_do(HostAction::RemoveFromHateList {
                        npc: u32::from(pet),
                        target: u32::from(client),
                    })
                    .await
                }
                4 => s.quest_mob_op(pet, MobOp::SetTarget(0)),
                _ => {
                    // (the list emptied, the target still set)
                    s.entity.npcs.get_mut(&pet).unwrap().combat.hate = Default::default();
                    s.hate_summon(pet);
                }
            }
            assert!(s.entity.npcs[&pet].p_depop, "path {path}");
        }
    }

    /// Clearing a player's aggro, and clearing it for a player that leaves the water, take the player off a mob's list only for a mob
    /// that has it there (`if (CheckAggro(targ))`, entity.cpp:3562-3567, :3590-3593): a locked pet whose first mark was refused (the player is its swarm
    /// owner) and that a quest set on the lock keeps its target and stays.
    #[tokio::test]
    async fn clearing_a_players_aggro_leaves_a_pet_that_never_hated_it() {
        use eq_quest_lua::MobOp;
        for water in [false, true] {
            let (mut s, client, _npc) = zone_fixture();
            let made = hate_test_npc(&mut s, "", None);
            let mut npc = s.entity.npcs.remove(&made).unwrap();
            npc.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: client,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            Arc::make_mut(&mut npc.npc_type).underwater = true;
            // (refused: the target is its own owner, but the pet is locked to it)
            s.swarm_pet_first_mark(&mut npc, client, client, 1000, true);
            let pet = s.add_npc(npc);
            assert!(!s.entity.npcs[&pet].combat.hate.contains(client));
            s.quest_mob_op(pet, MobOp::SetTarget(u32::from(client)));
            assert_eq!(s.entity.npcs[&pet].combat.target, Some(client));
            if water {
                s.clear_water_aggro(client);
            } else {
                s.clear_aggro(client);
            }
            assert!(!s.entity.npcs[&pet].p_depop, "water {water}");
            assert_eq!(
                s.entity.npcs[&pet].combat.target,
                Some(client),
                "water {water}"
            );
        }
    }

    /// `HateSummon` sets the top of the list as the target, and a target the mob has already is no `SetTarget` (npc.cpp:534-535): a locked
    /// pet that has its top mob as its target stays.
    #[tokio::test]
    async fn a_hate_summon_of_the_target_it_has_does_not_depop_a_locked_pet() {
        let (mut s, client, _npc) = zone_fixture();
        let other = hate_test_npc(&mut s, "", None);
        let pet = locked_pet_on(&mut s, client, "1,1");
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.current_hp = 500;
        n.max_hp = 1000;
        n.combat.hate.add(other, 99_999, 0);
        n.combat.target = Some(other);
        s.hate_summon(pet);
        assert_eq!(s.entity.npcs[&pet].combat.target, Some(other));
        assert!(!s.entity.npcs[&pet].p_depop, "no SetTarget");
    }

    /// A locked pet whose swarm target is 0 (a quest's `SetSwarmTarget(0)`) does not leave when it goes for another target
    /// (pets.cpp:324: `GetSwarmInfo()->target`).
    #[tokio::test]
    async fn a_locked_swarm_pet_without_a_swarm_target_stays() {
        let (mut s, client, _npc) = zone_fixture();
        let other = hate_test_npc(&mut s, "", None);
        let pet = locked_pet_on(&mut s, client, "");
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.swarm.as_mut().unwrap().target = 0;
        n.combat.target = Some(other);
        s.pets_tick();
        assert!(!s.entity.npcs[&pet].p_depop, "no swarm target");
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .swarm
            .as_mut()
            .unwrap()
            .target = client;
        s.pets_tick();
        assert!(s.entity.npcs[&pet].p_depop, "with one it goes");
    }

    /// A quest's `AddToHateList` is the whole of `Mob::AddToHateList(other, hate, damage, yell)` (attack.cpp:3054-3290): the initial
    /// aggro bonus on top of the hate for a mob not on the list, the damage credit, the assist flag for a call that does not yell,
    /// `AddRampage` before the refusals, and the NPC's own pet told of the newcomer.
    #[tokio::test]
    async fn a_quests_add_to_hate_list_is_the_whole_add() {
        use eq_quest_lua::HostAction;
        let (mut s, client, _npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "100");
        // (Rampage, and AggroImmunity)
        let plain = hate_test_npc(&mut s, "", None);
        let refusing = hate_test_npc(&mut s, "3,1,100,2^24,1", None);
        let pet = hate_test_npc(&mut s, "", Some((plain, crate::pets::pet_type::NORMAL)));
        for (npc, yell) in [(plain, false), (refusing, true)] {
            s.quest_do(HostAction::AddToHateList {
                npc: u32::from(npc),
                target: u32::from(client),
                hate: 0,
                damage: 30,
                yell,
            })
            .await;
        }
        let n = &s.entity.npcs[&plain];
        assert_eq!(n.combat.hate.hate_of(client), 100, "the initial bonus");
        assert_eq!(
            n.combat.hate.entries().find(|e| e.0 == client).map(|e| e.1),
            Some(30),
            "the damage"
        );
        assert!(n.ai.assist_aggro && !n.ai.primary_aggro, "no yell");
        assert!(
            s.entity.npcs[&pet].combat.hate.contains(client),
            "its pet hears of the client"
        );
        let r = &s.entity.npcs[&refusing];
        assert!(!r.combat.hate.contains(client), "refused");
        assert!(r.ai.primary_aggro, "the yell");
        assert!(r.combat.rampage.contains(&client), "AddRampage came first");
    }

    /// A string of OP_FormattedMessage that a mob "says" (`Mob::SayString`): its arguments, the mob's name then the string id.
    fn said_ids(s: &Server, client: u16) -> Vec<String> {
        s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage)
            .filter_map(|(_, b)| {
                let mut args = b.get(12..)?.split(|&c| c == 0);
                args.next()?;
                Some(String::from_utf8_lossy(args.next()?).into_owned())
            })
            .collect()
    }

    fn bystander(s: &mut Server, at: f32) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [0.0, at, 0.0, 0.0];
        s.entity.add_client(c)
    }

    /// `NPC::Attack` that finds `IsAttackAllowed` false (attack.cpp:2222-2234): an owned NPC (a pet, a charmed one, a merc, but not a
    /// swarm pet, which has no owner id) says NOT_LEGAL_TARGET to every client within 200, the target takes it off its extended
    /// targets, and the NPC removes the target from its hate and rampage lists; nobody swings.
    #[tokio::test]
    async fn the_attack_that_is_not_allowed_is_told_dropped_and_removed() {
        use crate::pets::pet_type;
        let owned = |s: &mut Server, who: u8, foe: u16| -> u16 {
            let (npc, owner) =
                match who {
                    0 => (hate_test_npc(s, "", Some((1, pet_type::NORMAL))), 1),
                    1 => {
                        // (a client's swarm pet has the pet link too, a type of its own: it has no owner id)
                        let pet = locked_pet_on(s, foe, "");
                        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(
                            crate::pets::PetState::new(1, b"Owner".to_vec(), pet_type::SWARM, 0, 0),
                        );
                        (pet, 0)
                    }
                    _ => (hate_test_npc(s, "", None), 1),
                };
            if who == 2 {
                s.entity.npcs.get_mut(&npc).unwrap().merc =
                    Some(Box::new(crate::merc::MercState {
                        owner,
                        ..Default::default()
                    }));
            }
            npc
        };
        for (who, told) in [(0, true), (1, false), (2, true)] {
            let (mut s, _client, _npc) = zone_fixture();
            // (HarmFromClientImmunity: nobody may harm it)
            let foe = hate_test_npc(&mut s, "35,1", None);
            let rival = hate_test_npc(&mut s, "", None);
            let near = bystander(&mut s, 150.0);
            let far = bystander(&mut s, 250.0);
            let pet = owned(&mut s, who, foe);
            {
                let n = s.entity.npcs.get_mut(&pet).unwrap();
                n.combat.hate.add(foe, 5, 0);
                n.combat.hate.add(rival, 1, 0);
                n.combat.target = Some(foe);
                n.combat.rampage.push(foe);
            }
            s.melee_swing(pet, foe, eq_formulas::combat::SLOT_PRIMARY)
                .await;
            assert_eq!(
                said_ids(&s, near).contains(&crate::pets::sid::NOT_LEGAL_TARGET.to_string()),
                told,
                "kind {who}: a bystander near it"
            );
            assert!(said_ids(&s, far).is_empty(), "kind {who}: one far away");
            let n = &s.entity.npcs[&pet];
            assert!(
                !n.combat.hate.contains(foe),
                "kind {who}: off its hate list"
            );
            assert!(!n.combat.rampage.contains(&foe), "kind {who}: and rampage");
            if who != 1 {
                assert_eq!(n.combat.target, Some(rival), "kind {who}: the next target");
            } else {
                assert!(n.p_depop, "a locked pet that lost its target leaves");
            }
        }
    }

    /// The start of `NPC::Attack` before the refusal: Divine Aura ends it with the lists untouched, and an NPC with no target takes
    /// `other` for it (attack.cpp:2209-2213), which sends a swarm pet locked to another target away.
    #[tokio::test]
    async fn the_start_of_an_npc_attack_asks_divine_aura_then_takes_the_target() {
        let (mut s, client, _npc) = zone_fixture();
        let foe = hate_test_npc(&mut s, "35,1", None);
        let npc = hate_test_npc(&mut s, "", None);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(foe, 5, 0);
        s.entity.npcs.get_mut(&npc).unwrap().buffs.divine_aura = true;
        s.melee_swing(npc, foe, eq_formulas::combat::SLOT_PRIMARY)
            .await;
        assert!(s.entity.npcs[&npc].combat.hate.contains(foe), "divine aura");
        assert_eq!(s.entity.npcs[&npc].combat.target, None, "before SetTarget");
        // a locked pet with no target at the moment: it takes `foe`, which is not what it is locked to
        let pet = locked_pet_on(&mut s, client, "");
        s.entity.npcs.get_mut(&pet).unwrap().combat.target = None;
        s.melee_swing(pet, foe, eq_formulas::combat::SLOT_PRIMARY)
            .await;
        assert!(s.entity.npcs[&pet].p_depop, "SetTarget(other) came first");
    }

    /// `IsAttackAllowed` has no check of the target's life, so a swing at a foe that is gone (its killing blow's later doubles, off hand
    /// or multi swings) is no refusal: the pet says nothing, and its lists and target are as they were.
    #[tokio::test]
    async fn a_pet_swinging_at_a_dead_foe_says_nothing() {
        let (mut s, client, _npc) = zone_fixture();
        let foe = hate_test_npc(&mut s, "", None);
        let near = bystander(&mut s, 150.0);
        let pet = hate_test_npc(&mut s, "", Some((client, crate::pets::pet_type::NORMAL)));
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            n.combat.hate.add(foe, 5, 0);
            n.combat.target = Some(foe);
        }
        // the foe has died (it leaves) and is gone from the zone
        s.entity.npcs.get_mut(&foe).unwrap().p_depop = true;
        for gone in [false, true] {
            if gone {
                s.entity.npcs.remove(&foe);
            }
            s.melee_swing(pet, foe, eq_formulas::combat::SLOT_PRIMARY)
                .await;
            assert!(said_ids(&s, near).is_empty(), "gone {gone}");
            let n = &s.entity.npcs[&pet];
            assert!(n.combat.hate.contains(foe), "gone {gone}: its list");
            assert_eq!(n.combat.target, Some(foe), "gone {gone}: its target");
        }
    }

    /// After the killing blow the death cleared the pet's target; the round's later swings at the id that is gone do not take it.
    #[tokio::test]
    async fn a_swing_at_a_foe_that_is_gone_does_not_make_it_the_target() {
        let (mut s, client, _npc) = zone_fixture();
        let foe = hate_test_npc(&mut s, "", None);
        let pet = hate_test_npc(&mut s, "", Some((client, crate::pets::pet_type::NORMAL)));
        s.entity.npcs.remove(&foe);
        s.melee_swing(pet, foe, eq_formulas::combat::SLOT_PRIMARY)
            .await;
        assert_eq!(s.entity.npcs[&pet].combat.target, None);
    }

    /// `NPC::SetTarget` has nothing to do for the target the NPC has (npc.cpp:533-535): a locked swarm pet whose target is not its lock
    /// goes only when it is given a target that is another one.
    #[tokio::test]
    async fn setting_the_target_an_npc_has_does_nothing() {
        let (mut s, client, _npc) = zone_fixture();
        let other = hate_test_npc(&mut s, "", None);
        let pet = locked_pet_on(&mut s, client, "");
        s.entity.npcs.get_mut(&pet).unwrap().combat.target = Some(other);
        s.npc_set_target(pet, Some(other));
        assert!(!s.entity.npcs[&pet].p_depop, "the same target");
        s.npc_set_target(pet, None);
        assert!(s.entity.npcs[&pet].p_depop, "another one");
    }

    /// A bot that is not allowed to attack goes the `Mob::Attack` way: it keeps its hate list; and a client that the NPC is not allowed
    /// to attack lets go of it in its extended targets.
    #[tokio::test]
    async fn a_refused_attack_leaves_a_bots_hate_and_drops_the_pet_from_a_clients_xtargets() {
        let (mut s, client, _npc) = zone_fixture();
        let foe = hate_test_npc(&mut s, "35,1", None);
        let bot = hate_test_bot(&mut s);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .combat
            .hate
            .add(foe, 5, 0);
        s.melee_swing(bot, foe, eq_formulas::combat::SLOT_PRIMARY)
            .await;
        assert!(s.entity.npcs[&bot].combat.hate.contains(foe), "a bot");
        // a pet of the client against another client that is not in PvP with it
        let other = bystander(&mut s, 0.0);
        let pet = hate_test_npc(&mut s, "", Some((client, crate::pets::pet_type::NORMAL)));
        s.entity.clients.get_mut(&other).unwrap().xt.slots[0].id = pet;
        assert!(s.entity.clients[&other].xt.has(pet));
        s.melee_swing(pet, other, eq_formulas::combat::SLOT_PRIMARY)
            .await;
        assert!(!s.entity.clients[&other].xt.has(pet), "RemoveXTarget");
    }

    /// `ReplaceWithTarget(old, new)` of the entity list (entity.cpp:1488-1500) is `RemoveFromHateList(old)` of every AI mob and, for one that
    /// had it, the whole `AddToHateList(new, 1, 0)`. The removal moves the target and runs the emptied list's `ResetAssistCap`, and a
    /// locked swarm pet that had `old` leaves; the new mob does not put itself on its own list. The quest call, a client's charm
    /// ending and an NPC's charm ending all go through it.
    #[tokio::test]
    async fn replace_with_target_removes_then_adds_the_whole_hate() {
        use eq_quest_lua::ListOp;
        for site in 0..3 {
            let (mut s, client, _npc) = zone_fixture();
            let owner_npc = hate_test_npc(&mut s, "", None);
            let charmed = hate_test_npc(&mut s, "", None);
            let (old, new) = match site {
                0 => (client, owner_npc),
                // a client that an NPC charmed
                1 => {
                    s.entity.clients.get_mut(&client).unwrap().charmed_by = Some(owner_npc);
                    (client, owner_npc)
                }
                // an NPC that a client charmed
                _ => {
                    s.entity.npcs.get_mut(&charmed).unwrap().pet =
                        Some(crate::pets::PetState::new(
                            client,
                            b"Owner".to_vec(),
                            crate::pets::pet_type::CHARMED,
                            0,
                            0,
                        ));
                    (charmed, client)
                }
            };
            let pet = locked_pet_on(&mut s, old, "");
            let hater = hate_test_npc(&mut s, "", None);
            for id in [hater, owner_npc] {
                if id != old && id != new || id == new && id != old && site < 2 {
                    let n = s.entity.npcs.get_mut(&id).unwrap();
                    n.combat.hate.add(old, 7, 0);
                    n.combat.target = Some(old);
                    n.ai.assist_cap = 4;
                }
            }
            // the ones that must not move with it: one that does not hate `old` gains no `new` (a `RemoveFromHateList` that finds nothing
            // adds nothing), one that targets `old` without hating it takes its top hater, one that hates `old` and others but targets
            // another mob keeps that target, and one whose list `old` empties keeps a target that is not `old`
            let (top, low) = (
                hate_test_npc(&mut s, "", None),
                hate_test_npc(&mut s, "", None),
            );
            let (stranger, tracker, elsewhere, solo) = (
                hate_test_npc(&mut s, "", None),
                hate_test_npc(&mut s, "", None),
                hate_test_npc(&mut s, "", None),
                hate_test_npc(&mut s, "", None),
            );
            for (id, hates, target) in [
                (stranger, vec![(top, 9)], None),
                (tracker, vec![(top, 9)], Some(old)),
                (elsewhere, vec![(old, 7), (top, 40), (low, 5)], Some(low)),
                (solo, vec![(old, 7)], Some(low)),
            ] {
                let n = s.entity.npcs.get_mut(&id).unwrap();
                for (who, amount) in hates {
                    n.combat.hate.add(who, amount, 0);
                }
                n.combat.target = target;
            }
            s.rules.set("Aggro:InitialAggroBonus", "100");
            match site {
                0 => {
                    s.quest_list_op(ListOp::ReplaceWithTarget {
                        old: u32::from(old),
                        new: u32::from(new),
                    })
                    .await
                }
                _ => s.charm_faded(old),
            }
            let n = &s.entity.npcs[&hater];
            assert!(!n.combat.hate.contains(old), "site {site}: the old mob");
            assert_eq!(n.combat.target, None, "site {site}: SetTarget moved");
            assert_eq!(n.ai.assist_cap, 0, "site {site}: ResetAssistCap");
            // (the one that is hated for: AddToHateList's hate and the initial aggro bonus)
            assert_eq!(n.combat.hate.hate_of(new), 101, "site {site}: the new mob");
            assert!(n.ai.primary_aggro, "site {site}: AddToHateList's yell");
            assert!(s.entity.npcs[&pet].p_depop, "site {site}: its lock went");
            let npc = |id: u16| &s.entity.npcs[&id];
            assert!(!npc(stranger).combat.hate.contains(new), "site {site}");
            assert_eq!(npc(tracker).combat.target, Some(top), "site {site}");
            assert!(!npc(tracker).combat.hate.contains(new), "site {site}");
            assert_eq!(npc(elsewhere).combat.target, Some(low), "site {site}");
            assert!(npc(elsewhere).combat.hate.contains(new), "site {site}");
            assert!(!npc(elsewhere).combat.hate.contains(old), "site {site}");
            assert_eq!(
                npc(solo).combat.target,
                Some(low),
                "site {site}: C++ keeps it"
            );
            if site < 2 {
                let o = &s.entity.npcs[&owner_npc].combat.hate;
                assert!(!o.contains(owner_npc) && !o.contains(old), "site {site}");
            }
        }
    }

    /// A quest's `AddToHateList` has the refusals of `Mob::AddToHateList` (attack.cpp:3126): an NPC with AggroImmunity hates nobody.
    #[tokio::test]
    async fn a_quests_add_to_hate_list_honours_aggro_immunity() {
        use eq_quest_lua::HostAction;
        let (mut s, client, _npc) = zone_fixture();
        let plain = hate_test_npc(&mut s, "", None);
        let immune = hate_test_npc(&mut s, "24,1", None);
        for npc in [plain, immune] {
            s.quest_do(HostAction::AddToHateList {
                npc: u32::from(npc),
                target: u32::from(client),
                hate: 50,
                damage: 0,
                yell: true,
            })
            .await;
        }
        assert!(s.entity.npcs[&plain].combat.hate.contains(client));
        assert!(!s.entity.npcs[&immune].combat.hate.contains(client));
    }

    /// A locked swarm pet whose target is taken off its hate list (a feigning client: `SetTarget(nullptr)`, mob.cpp:4945-4963) leaves
    /// (`TryDepopTargetLockedPets` for no target, npc.cpp:533-538); one whose first mark was refused never had a target, and stays,
    /// whatever happens to the locked target. (The pets' targets are set by hand: the AI of a pass is not run.)
    #[tokio::test]
    async fn a_locked_swarm_pet_leaves_when_its_target_is_taken_off_its_list() {
        let (mut s, client, _npc) = zone_fixture();
        let other_owner = hate_test_npc(&mut s, "", None);
        let make = |s: &mut Server, owner: u16| {
            let made = hate_test_npc(s, "", None);
            let mut npc = s.entity.npcs.remove(&made).unwrap();
            npc.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            s.swarm_pet_first_mark(&mut npc, owner, client, 1000, true);
            s.add_npc(npc)
        };
        // the one that took the client on, and the one whose owner the client is (refused: no hate)
        let (engaged, idle) = (make(&mut s, other_owner), make(&mut s, client));
        assert!(s.entity.npcs[&engaged].combat.hate.contains(client));
        assert!(!s.entity.npcs[&idle].combat.hate.contains(client));
        s.entity.npcs.get_mut(&engaged).unwrap().combat.target = Some(client);
        s.pets_tick();
        s.clear_feign_aggro(client);
        assert_eq!(s.entity.npcs[&engaged].combat.target, None);
        s.pets_tick();
        assert!(
            s.entity.npcs[&engaged].p_depop,
            "it had the target, and lost it"
        );
        assert!(!s.entity.npcs[&idle].p_depop, "it never had one");
        // the locked target going: `SetTarget` is only called for the pets that had it as their target
        s.clear_combat_target(client);
        assert!(!s.entity.npcs[&idle].p_depop, "it never had one, and stays");
    }

    /// A memory blur clears the hate list of a locked swarm pet (WipeHateList, mob.cpp:4968-4977), which keeps its target but does not
    /// fight: the pet stays. The zone forgetting its target (`RemoveFromHateLists`) is a `SetTarget`, and it leaves.
    #[tokio::test]
    async fn a_memory_blurred_locked_swarm_pet_stays_and_one_forgotten_by_the_zone_leaves() {
        let (mut s, client, _npc) = zone_fixture();
        let make = |s: &mut Server| {
            let made = hate_test_npc(s, "", None);
            let mut npc = s.entity.npcs.remove(&made).unwrap();
            npc.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: made,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            let other_owner = made.wrapping_add(1000);
            s.swarm_pet_first_mark(&mut npc, other_owner, client, 1000, true);
            npc.combat.target = Some(client);
            s.add_npc(npc)
        };
        let (blurred, forgotten) = (make(&mut s), make(&mut s));
        s.pets_tick();
        s.wipe_hate_effect(client, blurred, 100);
        assert_eq!(s.entity.npcs[&blurred].combat.target, None, "it forgot");
        s.pets_tick();
        assert!(!s.entity.npcs[&blurred].p_depop, "a blur sets no target");
        s.remove_from_hate_lists(client);
        assert!(
            s.entity.npcs[&forgotten].p_depop,
            "the zone forgot its target"
        );
        // the target going leaves the blurred pet too: it had engaged it, and only forgot to fight
        s.clear_combat_target(client);
        assert!(
            s.entity.npcs[&blurred].p_depop,
            "it had the target all along"
        );
    }

    /// The first mark of a swarm pet is an `AddToHateList` for a target not on its list: `Aggro:InitialAggroBonus` on top of the hate
    /// (attack.cpp:3097-3101), and the damage is at most the pet's hit points (:3172-3173).
    #[tokio::test]
    async fn the_first_mark_of_a_swarm_pet_has_the_initial_bonus_and_caps_the_damage() {
        let (mut s, client, _npc) = zone_fixture();
        s.rules.set("Aggro:InitialAggroBonus", "100");
        let foe = hate_test_npc(&mut s, "", None);
        let made = hate_test_npc(&mut s, "", None);
        let mut npc = s.entity.npcs.remove(&made).unwrap();
        npc.current_hp = 300;
        npc.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: client,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.swarm_pet_first_mark(&mut npc, client, foe, 1000, false);
        let e = npc.combat.hate.entries().find(|e| e.0 == foe).unwrap();
        // (id, damage, hate)
        assert_eq!(e.2, 1100, "hate with the bonus");
        assert_eq!(e.1, 300, "damage capped at the pet's hit points");
    }

    /// `AddToHateList` tells the target's own pet (a familiar and an immune one excepted), else its owner when it is a pet of an
    /// NPC, and its swarm pets (attack.cpp:3250-3290, entity.cpp:4340). Before, nobody was told.
    #[tokio::test]
    async fn a_spells_hate_is_told_to_the_pet_the_owner_and_the_swarm_pets_of_the_target() {
        use crate::pets::pet_type;
        // the target's pet, then a familiar and an immune pet
        for (kind, abilities, told) in [
            (pet_type::NORMAL, "", true),
            (pet_type::FAMILIAR, "", false),
            (pet_type::NORMAL, "24,1", false),
            (pet_type::NORMAL, "50,1", false),
        ] {
            let (mut s, caster, _npc) = zone_fixture();
            let target = hate_test_npc(&mut s, "", None);
            let pet = hate_test_npc(&mut s, abilities, Some((target, kind)));
            s.spell_hate(caster, target, 10, 0);
            assert_eq!(
                s.entity.npcs[&pet].combat.hate.contains(caster),
                told,
                "pet kind {kind} abilities {abilities:?}"
            );
        }
        // the target is a pet of an NPC: its owner is told
        let (mut s, caster, _npc) = zone_fixture();
        let owner = hate_test_npc(&mut s, "", None);
        let target = hate_test_npc(&mut s, "", Some((owner, pet_type::NORMAL)));
        s.spell_hate(caster, target, 10, 0);
        assert!(
            s.entity.npcs[&owner].combat.hate.contains(caster),
            "the owner of a pet"
        );
        // the target is a swarm pet of an NPC: `GetOwner()` is its swarm owner, which is told too
        let (mut s, caster, _npc) = zone_fixture();
        let owner = hate_test_npc(&mut s, "", None);
        let target = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&target).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        s.spell_hate(caster, target, 10, 0);
        assert!(
            s.entity.npcs[&owner].combat.hate.contains(caster),
            "the owner of a swarm pet"
        );
        // the target's swarm pets, but not an immune one
        for (abilities, told) in [("", true), ("24,1", false), ("49,1", false)] {
            let (mut s, caster, _npc) = zone_fixture();
            let target = hate_test_npc(&mut s, "", None);
            let swarm = hate_test_npc(&mut s, abilities, None);
            s.entity.npcs.get_mut(&swarm).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: target,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            s.spell_hate(caster, target, 10, 0);
            assert_eq!(
                s.entity.npcs[&swarm].combat.hate.contains(caster),
                told,
                "swarm pet abilities {abilities:?}"
            );
        }
    }

    /// `Mob::AddToHateList` returns when the one to be hated has BeingAggroImmunity, for the other hate paths too (a call for help).
    #[tokio::test]
    async fn an_npc_never_hates_a_mob_with_being_aggro_immunity() {
        for immune in [false, true] {
            let (mut s, _owner, npc) = zone_fixture();
            let other = s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(Default::default()),
                0,
                [0.0; 4],
                None,
            ));
            s.entity.npcs.get_mut(&other).unwrap().ai.special[crate::aggro::BEING_AGGRO_IMMUNITY] =
                i32::from(immune);
            s.npc_add_to_hate_list(npc, other, 10, true);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(other),
                !immune,
                "immune {immune}"
            );
        }
    }

    /// BotAggroImmunity (56) keeps a bot off an NPC's hate list and NPCAggroImmunity (50) does not: a bot is not an NPC to
    /// `AddToHateList`, on the NPC's own hate path and in a melee hit's.
    #[tokio::test]
    async fn bot_aggro_immunity_refuses_a_bot_and_npc_aggro_immunity_does_not() {
        for (ability, hated) in [(56, false), (50, true)] {
            let (mut s, _owner, npc) = zone_fixture();
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 7,
                owner_id: 1,
                name: "Botty".into(),
                race: 1,
                class_: 1,
                level: 60,
                ..Default::default()
            };
            let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
            s.entity.npcs.get_mut(&npc).unwrap().ai.special[ability] = 1;
            s.npc_add_to_hate_list(npc, bot, 10, true);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(bot),
                hated,
                "ability {ability}"
            );
            let (mut a, mut d) = (
                eq_formulas::mob::Mob::default(),
                eq_formulas::mob::Mob::default(),
            );
            a.is_bot = true;
            d.special[ability] = 1;
            assert_eq!(
                crate::combat::aggro_immune(&a, &d),
                !hated,
                "melee, ability {ability}"
            );
        }
    }

    /// SE_SkillAttack: the caster attacks with the spell's skill and hates the target for the damage.
    #[tokio::test]
    async fn skill_attack_puts_hate_on_the_target() {
        let (mut s, caster, npc) = zone_fixture();
        let mut kick = spell(310, 193, 10, 0, true);
        kick.formula.skill = 30;
        s.spells.insert_for_test(kick.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc, &mob, &kick).await;
        assert!(s.entity.npcs[&npc].combat.hate.hate_of(caster) > 0);
    }

    /// SE_CurrentEndurance on a client, SE_Levitate (and its fade) and SE_ModelSize.
    #[tokio::test]
    async fn endurance_levitate_and_model_size() {
        let (mut s, caster, npc) = zone_fixture();
        // SE 343 is interrupt casting; 193 (skill attack) must not be
        assert_eq!(INTERRUPT_CASTING, 343);
        s.entity.clients.get_mut(&caster).unwrap().max_end = 100;
        let mob = s.spell_mob(caster).unwrap();
        let end = spell(320, 189, 40, 0, false);
        s.spells.insert_for_test(end.clone());
        s.land_spell(caster, caster, &mob, &end).await;
        assert_eq!(s.entity.clients[&caster].endurance, 40);
        // levitate: a flag-less buff that sends the fly mode and takes it back
        let lev = spell(321, 57, 0, 100, false);
        s.spells.insert_for_test(lev.clone());
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, caster, &mob, &lev).await;
        let fly = |s: &Server, v: u32| {
            s.entity.clients[&caster].outbox.iter().any(|(op, d)| {
                *op == OP_SpawnAppearance
                    && u16::from_le_bytes([d[2], d[3]]) == 19
                    && u32::from_le_bytes([d[4], d[5], d[6], d[7]]) == v
            })
        };
        assert!(fly(&s, 2));
        s.fade_spell_buff(caster, 0);
        assert!(fly(&s, 0));
        // a limit value of 1 is GravityBehavior::LevitateWhileRunning, 5 (3 is Water)
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.levitate_effect(caster, 1);
        assert!(fly(&s, 5) && !fly(&s, 3));
        // shrink (SE 89 at 50 percent) on an NPC of size 6
        s.entity.npcs.get_mut(&npc).unwrap().size = 6.0;
        s.entity.npcs.get_mut(&npc).unwrap().npc_type = Arc::new({
            let mut t = (*s.entity.npcs[&npc].npc_type).clone();
            t.size = 6.0;
            t
        });
        let shrink = spell(322, 89, 50, 100, true);
        s.spells.insert_for_test(shrink.clone());
        s.land_spell(caster, npc, &mob, &shrink).await;
        assert_eq!(s.entity.npcs[&npc].size, 3.0);
    }

    /// `Mob::AddToHateList` scales the hate by `100 + spellbonuses.hatemod + itembonuses.hatemod + aabonuses.hatemod`.
    /// Before, only the spell bonus counted and an AA such as Silent Casting's hate reduction did nothing.
    #[tokio::test]
    async fn the_hate_modifier_counts_the_aa_bonus_too() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity
            .clients
            .get_mut(&caster)
            .unwrap()
            .aa
            .bonuses
            .hatemod = -30;
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(caster, 10, 0);
        s.spell_hate(caster, npc, 100, 0);
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(caster), 80);
    }

    /// SE_ChangeAggro (hate modifier buff): once on the list the caster's hate is scaled.
    #[tokio::test]
    async fn the_hate_modifier_scales_hate_once_on_the_list() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let tame = spell(330, 114, -50, 100, false);
        s.spells.insert_for_test(tame.clone());
        s.land_spell(caster, caster, &mob, &tame).await;
        assert_eq!(s.entity.clients[&caster].buffs.stats.hatemod, -50);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(caster, 10, 0);
        s.spell_hate(caster, npc, 100, 0);
        assert_eq!(s.entity.npcs[&npc].combat.hate.hate_of(caster), 60);
    }

    /// SE_HundredHands: the strongest change of the weapon delay wins, in either direction.
    #[test]
    fn hundred_hands_keeps_the_strongest() {
        use crate::spell_bonuses::{BonusMob, Fx, apply_spell_bonus};
        let mut b = eq_formulas::StatBonuses::default();
        let m = BonusMob {
            ..Default::default()
        };
        for v in [30, 80, -20, -60, 50] {
            apply_spell_bonus(
                &mut b,
                &m,
                &Fx {
                    id: 182,
                    value: v,
                    base: v,
                    ..Default::default()
                },
            );
        }
        // kept: a positive value beats any lower current one, a negative any higher one
        assert_eq!(b.hundred_hands, 50);
    }

    /// EVENT_CAST_ON (spells.cpp SpellOnTarget): the player script of a client that a spell lands on
    /// and the script of an NPC it lands on both hear it, with the spell, the caster and its level.
    /// A direct SpellFinished raises no EVENT_CAST.
    #[tokio::test]
    async fn cast_on_reaches_a_player_script_and_an_npc_script() {
        let (mut s, caster, npc) = zone_fixture();
        let heal = spell(4000, se::CURRENT_HP, 5, 0, false);
        s.spells.insert_for_test(heal.clone());
        let dir = std::env::temp_dir().join(format!("zz_cast_on_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("qeynos2")).unwrap();
        std::fs::write(
            dir.join("qeynos2/player.lua"),
            "function event_cast_on(e) e.self:Message(15, 'player ' .. e.caster_id .. ' ' .. e.caster_level .. ' ' .. e.target_id) end
             function event_cast(e) e.self:Message(15, 'cast ' .. e.caster_level .. ' ' .. e.target_id) end",
        )
        .unwrap();
        s.entity.npcs.get_mut(&npc).unwrap().npc_type = Arc::new(NpcType {
            npc_id: 77,
            name: "Cast_Target".into(),
            class_: 1,
            level: 10,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        });
        std::fs::write(
            dir.join("qeynos2/Cast_Target.lua"),
            "function event_cast_on(e) eq.get_entity_list():GetClientByID(e.caster_id):Message(15, 'npc ' .. e.caster_id .. ' ' .. e.target_id) end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let mob = s.spell_mob(caster).unwrap();
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.land_spell(caster, caster, &mob, &heal).await;
        s.land_spell(caster, npc, &mob, &heal).await;
        let entry = s.spells.get(4000).cloned().unwrap();
        s.spell_finished(caster, npc, &entry).await;
        s.quest_flush().await;
        let has = |s: &Server, text: &str| {
            s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        };
        assert!(has(&s, &format!("player {caster} 10 {caster}")));
        assert!(has(&s, &format!("npc {caster} {npc}")));
        // (a direct SpellFinished is no cast: EVENT_CAST of the caster is CastedSpellFinished's, spells.cpp:1781)
        assert!(
            !has(&s, "cast 10 "),
            "SpellFinished raises no EVENT_CAST of the caster"
        );
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// SE_Fear on an NPC makes it run from fear point to fear point until the buff fades; blind does the
    /// same; a client's buff is capped at `MaxFearDurationForPlayerCharacter` tics.
    #[tokio::test]
    async fn fear_and_blind_send_an_npc_running_until_they_fade() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let fear = spell(340, 23, 0, 100, true);
        s.spells.insert_for_test(fear.clone());
        s.land_spell(caster, npc, &mob, &fear).await;
        assert!(s.entity.npcs[&npc].buffs.feared);
        assert!(s.entity.npcs[&npc].ai.currently_fleeing);
        s.fade_spell_buff(npc, 0);
        assert!(!s.entity.npcs[&npc].ai.currently_fleeing);
        // a client's fear buff is cut to the rule
        let on_client = spell(341, 23, 0, 100, true);
        s.spells.insert_for_test(on_client.clone());
        let buff = Buff {
            row: CharacterBuffs {
                spell_id: 341,
                caster_level: 10,
                ticsremaining: 100,
                ..Default::default()
            },
            caster: npc,
        };
        let slot = s.add_spell_buff(caster, &on_client, buff).unwrap();
        s.fear_effect(npc, caster, &on_client, 23, slot as i32);
        let left = s.entity.clients[&caster].buffs.slots[slot]
            .as_ref()
            .map(|b| b.row.ticsremaining);
        assert_eq!(left, Some(4));
    }

    /// `IsPermaRooted` / `IsPseudoRooted` (spells.cpp:4656-4657): an NPC with no run speed, or one that stands off to
    /// shoot, is not pushed. Before, every nuke with a pushback moved it, and a stationary NPC, which never walks back,
    /// drifted out of its attacker's reach.
    #[tokio::test]
    async fn a_pushing_spell_leaves_a_rooted_npc_where_it_stands() {
        // a root spell's root is neither: that NPC is pushed
        for (perma, pseudo, rooted) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let (mut s, caster, npc) = zone_fixture();
            let mob = s.spell_mob(caster).unwrap();
            let mut push = spell(343, 0, 0, 0, false);
            push.push_back = 2.0;
            s.spells.insert_for_test(push.clone());
            s.rules.set("Spells:NPCSpellPush", "true");
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            (n.perma_rooted, n.pseudo_rooted, n.buffs.rooted) = (perma, pseudo, rooted);
            s.land_spell(caster, npc, &mob, &push).await;
            assert_eq!(
                s.entity.npcs[&npc].forced_movement,
                if rooted { 6 } else { 0 },
                "{perma} {pseudo} {rooted}"
            );
        }
    }

    /// A spell with `pushback` / `pushup` shoves an NPC when `Spells:NPCSpellPush` is on (ForcedMovement 6) and
    /// always carries the force in the action packet.
    #[tokio::test]
    async fn a_pushing_spell_shoves_an_npc_only_under_the_rule() {
        let (mut s, caster, npc) = zone_fixture();
        let mob = s.spell_mob(caster).unwrap();
        let mut push = spell(343, 0, 0, 0, false);
        push.push_back = 2.0;
        push.push_up = 1.0;
        s.spells.insert_for_test(push.clone());
        s.land_spell(caster, npc, &mob, &push).await;
        assert_eq!(s.entity.npcs[&npc].forced_movement, 0);
        s.rules.set("Spells:NPCSpellPush", "true");
        s.land_spell(caster, npc, &mob, &push).await;
        let n = &s.entity.npcs[&npc];
        assert_eq!(n.forced_movement, 6);
        assert_eq!(n.forced_delta[2], 1.0);
    }

    /// `Combat:MeleePush`: a bash hit sends a force of 0.3 (0.03 against an NPC, which is pushed for 3 passes)
    /// and a rooted target or a NPC-to-NPC hit gets none.
    #[tokio::test]
    async fn a_melee_hit_pushes_by_its_skill() {
        let (mut s, caster, npc) = zone_fixture();
        s.rules.set("Combat:MeleePushChance", "100");
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 10,
            skill: 10,
            ..Default::default()
        };
        assert_eq!(s.melee_push(caster, caster, &hit, 0.0), 0.3);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .melee_push_timer
            .trigger();
        let f = s.melee_push(caster, npc, &hit, 128.0);
        assert!((f - 0.03).abs() < 1e-6);
        let n = &s.entity.npcs[&npc];
        assert_eq!(n.forced_movement, 3);
        assert!((n.forced_delta[0] - 0.03).abs() < 1e-6);
        // an NPC attacker does not push an NPC
        assert_eq!(s.melee_push(npc, npc, &hit, 0.0), 0.0);
    }

    /// SE_ProcOnKillShot (360), SE_ProcOnSpellKillShot (365) and SE_SpellOnDeath (361): the spell is cast on the
    /// killer / the dying mob itself.
    #[tokio::test]
    async fn kill_shot_and_death_procs_cast_on_the_owner() {
        let (mut s, caster, npc) = zone_fixture();
        let reward = spell(346, 1, 10, 100, false);
        s.spells.insert_for_test(reward.clone());
        let mut kill = spell(345, 360, 100, 100, false);
        kill.limit_value[0] = 346;
        s.spells.insert_for_test(kill.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &mob, &kill).await;
        let has = |s: &Server| {
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 346)
        };
        assert!(!has(&s));
        // a kill of a level below the minimum (0 here) always counts
        s.try_spell_on_kill(caster, 5, None).await;
        assert!(has(&s), "the kill shot spell landed on the killer");
        s.fade_spell_buff(
            caster,
            s.entity.clients[&caster]
                .buffs
                .slots
                .iter()
                .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 346))
                .unwrap(),
        );
        assert!(!has(&s));
        // the killing spell's own kill shot
        let mut shot = spell(347, 365, 100, 0, true);
        shot.limit_value[0] = 346;
        s.spells.insert_for_test(shot);
        s.try_spell_on_kill(caster, 5, Some(347)).await;
        assert!(has(&s));
        // a death spell of a buff: (limit = spell, base = chance)
        let slot = s.entity.clients[&caster]
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 346))
            .unwrap();
        s.fade_spell_buff(caster, slot);
        let mut death = spell(348, 361, 100, 100, false);
        death.limit_value[0] = 346;
        s.spells.insert_for_test(death.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, caster, &mob, &death).await;
        s.try_spell_on_death(caster).await;
        // BuffsFadeOnDeath takes the buffs after the spell fired
        assert!(
            !has(&s),
            "BuffsFadeOnDeath took the buffs after the spell fired"
        );
        let _ = npc;
    }

    /// A global NPC script of `body`, started for the zone (the directory is the caller's to remove).
    fn death_script(s: &mut Server, tag: &str, body: &str) -> std::path::PathBuf {
        death_scripts(s, tag, body, "")
    }

    /// [`death_script`] with a global player script too.
    fn death_scripts(s: &mut Server, tag: &str, body: &str, player: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("zz_death_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(dir.join("global/global_npc.lua"), body).unwrap();
        std::fs::write(dir.join("global/player.lua"), player).unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        dir
    }

    fn has_buff(s: &Server, id: u16, spell: u16) -> bool {
        s.mob_ref(id).is_some_and(|m| {
            m.buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == spell)
        })
    }

    /// The hero (the killer) with the kill shot of spell 345: spell 346 lands on it at a kill. Its name is `Hero`.
    async fn kill_shot_hero(s: &mut Server, hero: u16) {
        s.rules.set("Spells:BuffsFadeOnDeath", "false");
        s.entity.clients.get_mut(&hero).unwrap().name = b"Hero".to_vec();
        s.spells.insert_for_test(spell(346, 1, 10, 100, false));
        let mut kill = spell(345, 360, 100, 100, false);
        kill.limit_value[0] = 346;
        s.spells.insert_for_test(kill.clone());
        let mob = s.spell_mob(hero).unwrap();
        s.land_spell(hero, hero, &mob, &kill).await;
        assert!(!has_buff(s, hero, 346));
    }

    /// What the script of `death_script` notes on the hero: whether it has the kill spell at EVENT_DEATH (`log`), EVENT_KILLED_MERIT
    /// (`merit`) and EVENT_DEATH_COMPLETE (`done`).
    fn death_notes(extra: &str) -> String {
        let note = |var: &str| {
            format!(
                "local c = eq.get_entity_list():GetClientByName('Hero')\n\
                 c:SetEntityVariable('{var}', c:FindBuff(346) and 'K' or '-')\n"
            )
        };
        format!(
            "function event_death(e)\n{}{extra}\nend\n\
             function event_killed_merit(e)\n{}end\n\
             function event_death_complete(e)\n{}end\n",
            note("log"),
            note("merit"),
            note("done"),
        )
    }

    fn note_of(s: &Server, hero: u16, var: &str) -> Option<String> {
        s.quest_prox.npc_vars.get(&(hero, var.to_string())).cloned()
    }

    /// The order of an NPC's death (attack.cpp:2492-2504, 2946-2994): EVENT_DEATH, the resume check, and only then, after the corpse and
    /// before EVENT_KILLED_MERIT and EVENT_DEATH_COMPLETE, the killer's spell on kill, which a script's answer or a resumed NPC cancels.
    #[tokio::test]
    async fn an_npcs_death_asks_its_script_before_the_kill_spells() {
        use eq_formulas::combat::DamageHitInfo;
        // (how the NPC is kept: nothing, the script's answer, a resume from a saved zone)
        for keep in 0..3 {
            let (mut s, hero, npc) = zone_fixture();
            kill_shot_hero(&mut s, hero).await;
            if keep == 2 {
                s.entity.npcs.get_mut(&npc).unwrap().resumed_from_suspend = true;
            }
            let answer = if keep == 1 { "return 1" } else { "return 0" };
            let dir = death_script(&mut s, &format!("order{keep}"), &death_notes(answer));
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            s.apply_damage(hero, npc, &kill_hit, None, false).await;
            s.quest_flush().await;
            let _ = std::fs::remove_dir_all(&dir);
            // the kill spell not yet at EVENT_DEATH
            assert_eq!(
                note_of(&s, hero, "log").as_deref(),
                Some("-"),
                "keep {keep}"
            );
            if keep == 0 {
                assert!(has_buff(&s, hero, 346), "the kill spell after the death");
                // and there when EVENT_DEATH_COMPLETE is raised
                assert_eq!(note_of(&s, hero, "done").as_deref(), Some("K"));
            } else {
                assert!(s.entity.npcs.contains_key(&npc), "keep {keep}: still there");
                assert_eq!(s.entity.npcs[&npc].current_hp, 0, "keep {keep}");
                assert!(!has_buff(&s, hero, 346), "keep {keep}: no kill spell");
                assert_eq!(note_of(&s, hero, "done"), None, "keep {keep}");
            }
        }
    }

    /// Every end of `NPC::Death` casts the kill spell: an NPC with no corpse and one with (before EVENT_KILLED_MERIT and
    /// EVENT_DEATH_COMPLETE), a bot, and a merc.
    #[tokio::test]
    async fn every_end_of_an_npcs_death_casts_the_kill_spell() {
        use eq_formulas::combat::DamageHitInfo;
        // (no corpse, a corpse, a bot, a merc)
        for tail in 0..4 {
            let (mut s, hero, npc) = zone_fixture();
            kill_shot_hero(&mut s, hero).await;
            let victim = match tail {
                2 => hate_test_bot(&mut s),
                _ => npc,
            };
            if tail == 1 {
                // the hero did the most damage: its kill leaves a corpse
                s.entity
                    .npcs
                    .get_mut(&npc)
                    .unwrap()
                    .combat
                    .hate
                    .add(hero, 1, 1);
            }
            if tail == 3 {
                s.entity.npcs.get_mut(&npc).unwrap().merc =
                    Some(Box::new(crate::merc::MercState {
                        owner: hero,
                        ..Default::default()
                    }));
            }
            let dir = death_script(&mut s, &format!("tails{tail}"), &death_notes("return 0"));
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            s.apply_damage(hero, victim, &kill_hit, None, false).await;
            s.quest_flush().await;
            let _ = std::fs::remove_dir_all(&dir);
            assert!(has_buff(&s, hero, 346), "tail {tail}: the kill spell");
            if tail < 2 {
                assert_eq!(
                    s.entity.corpses.contains_key(&victim),
                    tail == 1,
                    "tail {tail}"
                );
                assert_eq!(
                    note_of(&s, hero, "done").as_deref(),
                    Some("K"),
                    "tail {tail}"
                );
                if tail == 1 {
                    assert_eq!(note_of(&s, hero, "merit").as_deref(), Some("K"));
                }
            }
        }
    }

    /// An NPC killer (or one whose owner is an NPC, the direct `GetOwnerOrSelf()`) casts its spell on kill twice, as the end of
    /// `NPC::Death` calls it for the owner that is an NPC and for the killer (attack.cpp:2946-2966); a pet of a player once.
    #[tokio::test]
    async fn an_npc_that_kills_casts_its_spell_on_kill_twice() {
        use eq_formulas::combat::DamageHitInfo;
        // (the killer: an NPC, a pet of a player, a pet of an NPC, a swarm pet of a player with and without the pet link: it has no
        // owner id) -> the heals it gets
        for (kind, heals) in [(0, 2), (1, 1), (2, 2), (3, 2), (4, 2)] {
            let (mut s, hero, victim) = zone_fixture();
            let boss = hate_test_npc(&mut s, "", None);
            let killer = match kind {
                0 => boss,
                1 => hate_test_npc(&mut s, "", Some((hero, crate::pets::pet_type::NORMAL))),
                2 => hate_test_npc(&mut s, "", Some((boss, crate::pets::pet_type::NORMAL))),
                _ => {
                    let swarm = hate_test_npc(&mut s, "", None);
                    let n = s.entity.npcs.get_mut(&swarm).unwrap();
                    n.swarm = Some(crate::pet_kinds::SwarmInfo {
                        owner: hero,
                        owner_bonus: Default::default(),
                        duration: crate::timer::Timer::new(60_000),
                        target: 0,
                    });
                    if kind == 3 {
                        n.pet = Some(crate::pets::PetState::new(
                            hero,
                            b"Owner".to_vec(),
                            crate::pets::pet_type::SWARM,
                            0,
                            0,
                        ));
                    }
                    swarm
                }
            };
            // a heal of 10 on the killer itself, from its kill shot
            s.spells
                .insert_for_test(spell(346, se::CURRENT_HP, 10, 0, false));
            let mut kill = spell(345, 360, 100, 100, false);
            kill.limit_value[0] = 346;
            s.spells.insert_for_test(kill.clone());
            let mob = s.spell_mob(killer).unwrap();
            s.land_spell(killer, killer, &mob, &kill).await;
            let n = s.entity.npcs.get_mut(&killer).unwrap();
            n.max_hp = 1000;
            n.current_hp = 500;
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            s.apply_damage(killer, victim, &kill_hit, None, false).await;
            assert_eq!(
                s.entity.npcs[&killer].current_hp,
                500 + 10 * heals,
                "kind {kind}"
            );
        }
    }

    /// An EVENT_DEATH that keeps the NPC raises only a negative hit point count to 0 (attack.cpp:2493-2495): a script's own `SetHP`
    /// stays.
    #[tokio::test]
    async fn a_script_that_keeps_an_npc_with_hit_points_leaves_them() {
        use eq_formulas::combat::DamageHitInfo;
        let (mut s, hero, npc) = zone_fixture();
        let dir = death_script(
            &mut s,
            "keep_hp",
            "function event_death(e)\n e.self:SetHP(100)\n return 1\nend\n",
        );
        let kill_hit = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(hero, npc, &kill_hit, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s.entity.npcs[&npc].current_hp, 100);
    }

    /// An NPC with a death spell (SE 361, buff 348) that lands spell 349 on it.
    async fn npc_with_death_spell(s: &mut Server, npc: u16, then: u16) {
        s.spells.insert_for_test(spell(349, 1, 10, 100, false));
        let mut death = spell(348, 361, 100, 100, false);
        death.limit_value[0] = then as i32;
        s.spells.insert_for_test(death.clone());
        let mob = s.spell_mob(npc).unwrap();
        s.land_spell(npc, npc, &mob, &death).await;
    }

    /// `TrySpellOnDeath` is `CommonDamage`'s, before `NPC::Death` (attack.cpp:4274), and `SpellOnTarget` has no hit point check: the death
    /// spell of an NPC that has just been killed lands on it, where EVENT_DEATH sees it; a `Death` called by itself (`#kill`, a quest's
    /// `Kill()`) casts none.
    #[tokio::test]
    async fn an_npcs_spell_on_death_lands_at_the_damage_call_only() {
        use eq_formulas::combat::DamageHitInfo;
        for direct in [false, true] {
            let (mut s, hero, npc) = zone_fixture();
            s.rules.set("Spells:BuffsFadeOnDeath", "false");
            s.entity.clients.get_mut(&hero).unwrap().name = b"Hero".to_vec();
            npc_with_death_spell(&mut s, npc, 349).await;
            let dir = death_script(
                &mut s,
                &format!("death_spell{direct}"),
                "function event_death(e)\n\
                   local c = eq.get_entity_list():GetClientByName('Hero')\n\
                   c:SetEntityVariable('log', e.self:FindBuff(349) and 'D' or '-')\n\
                 end\n",
            );
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            if direct {
                s.entity.npcs.get_mut(&npc).unwrap().current_hp = 0;
                s.npc_death(npc, hero, &kill_hit, None, None).await;
            } else {
                s.apply_damage(hero, npc, &kill_hit, None, false).await;
            }
            s.quest_flush().await;
            let _ = std::fs::remove_dir_all(&dir);
            let want = if direct { "-" } else { "D" };
            assert_eq!(
                note_of(&s, hero, "log").as_deref(),
                Some(want),
                "direct {direct}"
            );
        }
    }

    /// `Spells:BuffsFadeOnDeath` takes the buffs of an NPC with a death spell (mob.cpp:6626); one an EVENT_DEATH keeps shows it. And
    /// `spell_mob` has the NPC at 0 hit points but not one that is leaving.
    #[tokio::test]
    async fn the_buffs_of_an_npc_fade_at_its_death_and_a_leaving_npc_has_no_spell_mob() {
        use eq_formulas::combat::DamageHitInfo;
        for fade in [false, true] {
            let (mut s, hero, npc) = zone_fixture();
            s.rules.set(
                "Spells:BuffsFadeOnDeath",
                if fade { "true" } else { "false" },
            );
            npc_with_death_spell(&mut s, npc, 349).await;
            let dir = death_script(
                &mut s,
                &format!("fade{fade}"),
                "function event_death(e) return 1 end\n",
            );
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            s.apply_damage(hero, npc, &kill_hit, None, false).await;
            s.quest_flush().await;
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(s.entity.npcs[&npc].current_hp, 0, "kept at 0");
            assert!(s.spell_mob(npc).is_some(), "an NPC at 0 hit points");
            assert_eq!(
                has_buff(&s, npc, 348),
                !fade,
                "fade {fade}: its death spell buff"
            );
            s.entity.npcs.get_mut(&npc).unwrap().p_depop = true;
            assert!(s.spell_mob(npc).is_none(), "an NPC that is leaving");
        }
    }

    /// A death spell that hits its dying caster (a caster-centred area spell lands on it here) does not start its death again: it
    /// dies once, with one EVENT_DEATH, whether it is an NPC or a player.
    #[tokio::test]
    async fn a_death_spell_that_hits_the_dying_one_does_not_kill_it_again() {
        use eq_formulas::combat::DamageHitInfo;
        // (an NPC killed by the hero, the hero killed by an NPC)
        for player in [false, true] {
            let (mut s, hero, npc) = zone_fixture();
            s.rules.set("Spells:BuffsFadeOnDeath", "false");
            s.entity.clients.get_mut(&hero).unwrap().name = b"Hero".to_vec();
            let mut pbae = spell(351, 0, -100, 0, true);
            pbae.formula.target_type = 4;
            pbae.aoe_range = 30.0;
            s.spells.insert_for_test(pbae);
            let mut death = spell(348, 361, 100, 100, false);
            death.limit_value[0] = 351;
            s.spells.insert_for_test(death.clone());
            let dying = if player { hero } else { npc };
            let mob = s.spell_mob(dying).unwrap();
            s.land_spell(dying, dying, &mob, &death).await;
            let dir = death_script(
                &mut s,
                &format!("again{player}"),
                "function event_death(e)\n\
                   local c = eq.get_entity_list():GetClientByName('Hero')\n\
                   c:SetEntityVariable('count', tostring((tonumber(c:GetEntityVariable('count')) or 0) + 1))\n\
                 end\n",
            );
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            if player {
                s.apply_damage(npc, hero, &kill_hit, None, false).await;
            } else {
                s.apply_damage(hero, npc, &kill_hit, None, false).await;
            }
            s.quest_flush().await;
            let _ = std::fs::remove_dir_all(&dir);
            if player {
                assert!(s.entity.clients[&hero].combat.dead, "the player died");
            } else {
                assert!(!s.entity.npcs.contains_key(&npc), "the NPC died");
                assert_eq!(
                    note_of(&s, hero, "count").as_deref(),
                    Some("1"),
                    "one EVENT_DEATH"
                );
            }
        }
    }

    /// A gray kill (no TrySpellOnKill from the experience path, attack.cpp:2762) that leaves a corpse still casts the kill spell at the
    /// end of `NPC::Death` (attack.cpp:2966).
    #[tokio::test]
    async fn a_gray_kill_with_a_corpse_casts_the_kill_spell() {
        use eq_formulas::combat::DamageHitInfo;
        let (mut s, hero, npc) = zone_fixture();
        kill_shot_hero(&mut s, hero).await;
        s.entity.clients.get_mut(&hero).unwrap().level = 60;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.level = 1;
        n.combat.hate.add(hero, 1, 1);
        let kill_hit = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(hero, npc, &kill_hit, None, false).await;
        s.quest_flush().await;
        assert!(s.entity.corpses.contains_key(&npc), "a corpse");
        assert!(
            has_buff(&s, hero, 346),
            "the kill spell from the corpse tail"
        );
    }

    /// The setup of a death spell that hits its dying caster: spell 351 is a caster-centred area nuke and 348 a death spell that
    /// casts it, on the NPC `npc` or the player `hero`.
    async fn death_spell_that_hits_the_caster(s: &mut Server, who: u16) {
        s.rules.set("Spells:BuffsFadeOnDeath", "false");
        let mut pbae = spell(351, 0, -100, 0, true);
        pbae.formula.target_type = 4;
        pbae.aoe_range = 30.0;
        s.spells.insert_for_test(pbae);
        let mut death = spell(348, 361, 100, 100, false);
        death.limit_value[0] = 351;
        s.spells.insert_for_test(death.clone());
        let mob = s.spell_mob(who).unwrap();
        s.land_spell(who, who, &mob, &death).await;
    }

    /// The `dying` flag is cleared again once the death spell has been cast: an NPC that its EVENT_DEATH kept at 0 (it sees -500, the
    /// `SetHP(-500)` after the death spell, attack.cpp:4276-4283, and the script's answer raises it to 0) dies by the next hit, and a
    /// player that was killed is not left dying. The script keeps the NPC the first time only.
    #[tokio::test]
    async fn the_dying_flag_is_cleared_once_the_death_spell_has_been_cast() {
        use eq_formulas::combat::DamageHitInfo;
        let script = "function event_death(e)\n\
               local c = eq.get_entity_list():GetClientByName('Hero')\n\
               local n = (tonumber(c:GetEntityVariable('count')) or 0) + 1\n\
               c:SetEntityVariable('count', tostring(n))\n\
               c:SetEntityVariable('hp' .. n, tostring(e.self:GetHP()))\n\
               if n == 1 then return 1 end\n\
               return 0\n\
             end\n";
        let kill_hit = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        // an NPC the script keeps once
        let (mut s, hero, npc) = zone_fixture();
        s.entity.clients.get_mut(&hero).unwrap().name = b"Hero".to_vec();
        death_spell_that_hits_the_caster(&mut s, npc).await;
        let dir = death_script(&mut s, "dying_npc", script);
        s.apply_damage(hero, npc, &kill_hit, None, false).await;
        s.quest_flush().await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 0, "kept at 0");
        assert!(!s.entity.npcs[&npc].combat.dying, "not left dying");
        assert_eq!(note_of(&s, hero, "hp1").as_deref(), Some("-500"));
        // the death spell is a buff on it still: the next hit kills it, and its death spell runs again
        s.apply_damage(hero, npc, &kill_hit, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!s.entity.npcs.contains_key(&npc), "dead by the second hit");
        assert_eq!(note_of(&s, hero, "count").as_deref(), Some("2"));
        // a player that dies
        let (mut s, hero, npc) = zone_fixture();
        s.entity.clients.get_mut(&hero).unwrap().name = b"Hero".to_vec();
        death_spell_that_hits_the_caster(&mut s, hero).await;
        // (the player's EVENT_DEATH sees -500 as well, and it is kept at 0 by the script's answer)
        let dir = death_scripts(
            &mut s,
            "dying_player",
            "",
            "function event_death(e)\n\
               e.self:SetEntityVariable('php', tostring(e.self:GetHP()))\n\
               return 1\n\
             end\n",
        );
        s.apply_damage(npc, hero, &kill_hit, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!s.entity.clients[&hero].combat.dying, "not left dying");
        assert_eq!(note_of(&s, hero, "php").as_deref(), Some("-500"));
        assert_eq!(s.entity.clients[&hero].combat_hp(), 0, "kept at 0");
    }

    /// The `SetHP(-500)` after a killing hit is `Mob::SetHP`, which the combat record counts (spells.cpp:7481-7493): an NPC at 100
    /// hit for 101 has 101 + 499 received.
    #[tokio::test]
    async fn the_hit_points_set_after_a_killing_hit_count_in_the_combat_record() {
        use eq_formulas::combat::DamageHitInfo;
        let (mut s, hero, npc) = zone_fixture();
        let dir = death_script(
            &mut s,
            "set_hp_recorded",
            "function event_death(e) return 1 end\n",
        );
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_hp = 1000;
            n.current_hp = 100;
            n.combat_record.start(1);
        }
        let hit = DamageHitInfo {
            damage_done: 101,
            ..Default::default()
        };
        s.apply_damage(hero, npc, &hit, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        let n = &s.entity.npcs[&npc];
        assert_eq!((n.current_hp, n.combat_record.damage_received()), (0, 600));
    }

    /// A swarm pet of `owner`: swarm info, and with `link` the pet link of type `SWARM` a client's carries here.
    fn swarm_pet_of(s: &mut Server, owner: u16, link: bool) -> u16 {
        let swarm = hate_test_npc(s, "", None);
        let n = s.entity.npcs.get_mut(&swarm).unwrap();
        n.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        if link {
            n.pet = Some(crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                crate::pets::pet_type::SWARM,
                0,
                0,
            ));
        }
        swarm
    }

    /// A client's swarm pet has no owner id in C++ (aa.cpp never calls `SetOwnerID`): `HasOwner()` is false and `GetOwnerOrSelf()` is the
    /// pet itself, with the pet link or without it; `GetOwner()` still finds its swarm owner, and so does a pet of the swarm pet's
    /// `GetUltimateOwner()`, which stops at the swarm pet (`HasOwner()` of it is false).
    #[tokio::test]
    async fn a_clients_swarm_pet_has_no_owner_id() {
        let (mut s, hero, _npc) = zone_fixture();
        let linked = swarm_pet_of(&mut s, hero, true);
        let bare = swarm_pet_of(&mut s, hero, false);
        let pet = hate_test_npc(&mut s, "", Some((hero, crate::pets::pet_type::NORMAL)));
        for swarm in [linked, bare] {
            assert_eq!(s.owner_or_self(swarm), swarm, "GetOwnerOrSelf");
            assert!(!s.mob_has_owner(swarm), "HasOwner");
            assert_eq!(s.quest_mob_get(swarm, "HasOwner", [0.0; 2]), Some(0.0));
            assert_eq!(s.mob_owner_of(swarm), Some(hero), "GetOwner");
            let sub = hate_test_npc(&mut s, "", Some((swarm, crate::pets::pet_type::NORMAL)));
            assert_eq!(s.cpp_ultimate_owner(sub), swarm, "GetUltimateOwner");
        }
        assert_eq!(s.owner_or_self(pet), hero);
        // a bot's and a merc's owner is its owner client, a mob without one is its own
        let bot = hate_test_bot(&mut s);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(hero);
        let merc = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::new(crate::merc::MercState {
            owner: hero,
            ..Default::default()
        }));
        assert_eq!(s.owner_or_self(bot), hero, "a bot");
        assert_eq!(s.owner_or_self(merc), hero, "a merc");
        assert_eq!(s.owner_or_self(hero), hero);
        assert!(s.mob_has_owner(pet));
        assert_eq!(s.quest_mob_get(pet, "HasOwner", [0.0; 2]), Some(1.0));
    }

    /// The killer's EVENT_NPC_SLAY goes to its `GetOwnerOrSelf()` when that is an NPC (attack.cpp:2480, 2946-2949): a client's swarm pet is
    /// its own, so it gets the event, and a pet of a client does not (its owner is not an NPC).
    #[tokio::test]
    async fn a_clients_swarm_pet_gets_the_slay_event_of_its_kill() {
        use eq_formulas::combat::DamageHitInfo;
        // (the killer: a swarm pet, a pet of the client) -> the event
        for (swarm, slain) in [(true, true), (false, false)] {
            let (mut s, hero, victim) = zone_fixture();
            s.entity.clients.get_mut(&hero).unwrap().name = b"Hero".to_vec();
            let killer = if swarm {
                swarm_pet_of(&mut s, hero, true)
            } else {
                hate_test_npc(&mut s, "", Some((hero, crate::pets::pet_type::NORMAL)))
            };
            let dir = death_script(
                &mut s,
                &format!("slay{swarm}"),
                "function event_slay(e)\n\
                   eq.get_entity_list():GetClientByName('Hero'):SetEntityVariable('slain', 'x')\n\
                 end\n",
            );
            let kill_hit = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            s.apply_damage(killer, victim, &kill_hit, None, false).await;
            s.quest_flush().await;
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(note_of(&s, hero, "slain").is_some(), slain, "swarm {swarm}");
        }
    }

    /// `Aggro:PetSpellAggroMod` is for `GetOwner() && IsPet()` (aggro.cpp:1518, 1584): a swarm pet is no pet, so its spells draw full hate.
    #[tokio::test]
    async fn a_swarm_pets_spells_draw_the_hate_of_a_plain_npc() {
        let (mut s, hero, npc) = zone_fixture();
        s.rules.set("Aggro:PetSpellAggroMod", "50");
        let nuke = spell(360, se::CURRENT_HP, -100, 0, true);
        let heal = spell(361, se::CURRENT_HP, 100, 0, false);
        let swarm = swarm_pet_of(&mut s, hero, true);
        let pet = hate_test_npc(&mut s, "", Some((hero, crate::pets::pet_type::NORMAL)));
        let plain = hate_test_npc(&mut s, "", None);
        let nuked = |s: &mut Server, id: u16| s.check_aggro_amount(id, &nuke, npc, false);
        let healed = |s: &mut Server, id: u16| s.check_heal_aggro_amount(id, &heal, npc, 100);
        let (n_plain, n_swarm, n_pet) = (
            nuked(&mut s, plain),
            nuked(&mut s, swarm),
            nuked(&mut s, pet),
        );
        assert!(n_plain > 0 && n_pet < n_plain, "a pet's is halved");
        assert_eq!(n_swarm, n_plain, "a swarm pet's is not");
        let (h_plain, h_swarm, h_pet) = (
            healed(&mut s, plain),
            healed(&mut s, swarm),
            healed(&mut s, pet),
        );
        assert!(h_plain > 0 && h_pet < h_plain, "a pet's heal is halved");
        assert_eq!(h_swarm, h_plain, "a swarm pet's is not");
    }

    /// `Mob::AI_Event_Engaged` hands a pet's call for help to its owner and a swarm pet (no `IsPet()`) calls for it itself
    /// (mob_ai.cpp:1761-1770): the assist cap timer starts for the one that called.
    #[tokio::test]
    async fn a_swarm_pet_calls_for_help_and_a_pet_does_not() {
        let (mut s, hero, _npc) = zone_fixture();
        let swarm = swarm_pet_of(&mut s, hero, true);
        let pet = hate_test_npc(&mut s, "", Some((hero, crate::pets::pet_type::NORMAL)));
        for id in [swarm, pet] {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.combat.hate.add(hero, 10, 0);
            n.ai.assist_cap = 1;
            s.ai_event_engaged(id);
        }
        assert!(s.entity.npcs[&swarm].ai.assist_cap_timer.enabled(), "swarm");
        assert!(!s.entity.npcs[&pet].ai.assist_cap_timer.enabled(), "pet");
    }

    /// `NPC::GetReverseFactionCon` of a pet is its owner's (`GetOwner()`, which finds a swarm pet's swarm owner too: npc.cpp:3089-3091):
    /// a looker that scowls at the swarm pet's own faction sees it as it sees the owner.
    #[tokio::test]
    async fn a_swarm_pet_is_seen_as_its_owner_is() {
        let (mut s, hero, _npc) = zone_fixture();
        // faction lists: the looker's (npc faction 10, primary 100) scowls at faction 7, the swarm pet is of faction 7 (npc faction 20)
        {
            let cd = Arc::make_mut(&mut s.combat_data);
            cd.npc_factions.insert(10, 100);
            cd.npc_factions.insert(20, 7);
            cd.npc_faction_entries.insert(
                10,
                vec![
                    eq_db_repos::tables::npc_faction_entries::NpcFactionEntries {
                        npc_faction_id: 10,
                        faction_id: 7,
                        value: 0,
                        npc_value: -1,
                        temp: 0,
                    },
                ],
            );
        }
        let looker = hate_test_npc(&mut s, "", None);
        Arc::make_mut(&mut s.entity.npcs.get_mut(&looker).unwrap().npc_type)
            .combat
            .faction = 10;
        for link in [true, false] {
            let swarm = swarm_pet_of(&mut s, hero, link);
            Arc::make_mut(&mut s.entity.npcs.get_mut(&swarm).unwrap().npc_type)
                .combat
                .faction = 20;
            assert_eq!(
                s.reverse_faction_con(swarm, looker),
                s.reverse_faction_con(hero, looker),
                "link {link}"
            );
            assert_ne!(
                s.reverse_faction_con(swarm, looker),
                eq_formulas::faction::value::SCOWLS
            );
        }
    }

    /// The IsPet() of a client's swarm pet is false for the spawn packet (PetOnSpawn gives the swarm branch no `is_pet`, npc.cpp:2186-2224),
    /// for the melee push (`MeleePushForcePetPercent`, attack.cpp:4535) and for a script's `IsPet`, where a real pet is true and a merc
    /// is not.
    #[tokio::test]
    async fn a_swarm_pet_is_no_pet_of_the_spawn_packet_the_push_and_the_script() {
        use eq_formulas::combat::DamageHitInfo;
        let (mut s, hero, _npc) = zone_fixture();
        s.rules.set("Combat:MeleePush", "true");
        s.rules.set("Combat:MeleePushChance", "100");
        s.rules.set("Combat:MeleePushForcePetPercent", "1.0");
        let swarm = swarm_pet_of(&mut s, hero, true);
        let pet = hate_test_npc(&mut s, "", Some((hero, crate::pets::pet_type::NORMAL)));
        let plain = hate_test_npc(&mut s, "", None);
        let merc = hate_test_npc(&mut s, "", None);
        s.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::new(crate::merc::MercState {
            owner: hero,
            ..Default::default()
        }));
        // (a run speed of 0 roots an NPC for good, and a rooted one is not pushed)
        for id in [swarm, pet, plain] {
            s.entity.npcs.get_mut(&id).unwrap().perma_rooted = false;
        }
        let packet = |s: &Server, id: u16| {
            s.entity.npcs[&id]
                .create_spawn_packet(&s.rules)
                .spawn
                .is_pet
        };
        assert_eq!(
            [packet(&s, swarm), packet(&s, pet), packet(&s, plain)],
            [0, 1, 0]
        );
        // (the mob the formulas read: no pet, but a temp pet, which keeps its own offense skill)
        let mob = |s: &Server, id: u16| {
            crate::combat::npc_mob(&s.entity.npcs[&id], &s.combat_data, &s.rules)
        };
        assert_eq!(
            [
                (mob(&s, swarm).is_pet, mob(&s, swarm).is_temp_pet),
                (mob(&s, pet).is_pet, mob(&s, pet).is_temp_pet)
            ],
            [(false, true), (true, false)]
        );
        let hit = DamageHitInfo {
            damage_done: 10,
            skill: 0,
            ..Default::default()
        };
        let force = |s: &mut Server, id: u16| s.melee_push(hero, id, &hit, 128.0);
        let (f_plain, f_swarm, f_pet) = (
            force(&mut s, plain),
            force(&mut s, swarm),
            force(&mut s, pet),
        );
        assert!(f_plain > 0.0 && f_pet > f_plain, "a pet is pushed harder");
        assert_eq!(f_swarm, f_plain, "a swarm pet is not");
        // (a player's bot has an owner, and `Bot::IsPet()` is false)
        let bot = hate_test_bot(&mut s);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(hero);
        assert!(s.mob_has_owner(bot));
        let is_pet = |s: &Server, id: u16| s.npc_info(&s.entity.npcs[&id]).is_pet;
        assert_eq!(
            [
                is_pet(&s, swarm),
                is_pet(&s, pet),
                is_pet(&s, merc),
                is_pet(&s, bot)
            ],
            [false, true, false, false]
        );
    }

    /// SE_Fear on a client (`Client::AI_Start`): the zone runs it from fear point to fear point, its own
    /// position updates, casts and chat are refused, and the control comes back when the buff fades.
    #[tokio::test]
    async fn a_feared_client_is_run_by_the_zone_until_the_fear_fades() {
        let (mut s, caster, npc) = zone_fixture();
        let fear = spell(342, 23, 0, 100, true);
        s.spells.insert_for_test(fear.clone());
        let buff = Buff {
            row: CharacterBuffs {
                spell_id: 342,
                caster_level: 10,
                ticsremaining: 3,
                ..Default::default()
            },
            caster: npc,
        };
        let slot = s.add_spell_buff(caster, &fear, buff).unwrap();
        s.fear_effect(npc, caster, &fear, 23, slot as i32);
        assert!(s.client_ai_controlled(caster));
        let start = s.entity.clients[&caster].position;
        s.zone.as_mut().unwrap().spawns.frame_time = 0.1;
        for i in 1..60 {
            crate::timer::set_for_test(10_000 + i * 150);
            s.client_fear_process();
        }
        let now = s.entity.clients[&caster].position;
        assert!(
            (now[0] - start[0]).abs() + (now[1] - start[1]).abs() > 1.0,
            "the feared client ran: {start:?} -> {now:?}"
        );
        // its own position update is ignored while the zone runs it
        let mut ppu: crate::structs::emu::PlayerPositionUpdateClient_Struct = crate::pod::zeroed();
        ppu.x_pos = 9999.0;
        s.handle_client_update(caster, crate::pod::bytes(&ppu));
        assert_ne!(s.entity.clients[&caster].position[0], 9999.0);
        // the buff ends: control is back and no stand-in is left
        s.fade_spell_buff(caster, slot);
        assert!(!s.client_ai_controlled(caster));
    }

    /// SE_MeleeLifetap: a hit heals the attacker by the percent of its damage.
    #[tokio::test]
    async fn melee_lifetap_heals_the_attacker() {
        let (mut s, caster, npc) = zone_fixture();
        let _ = caster;
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.current_hp = 50;
            n.buffs.stats.melee_lifetap = 50;
        }
        s.melee_life_tap(npc, 10).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 55);
        s.melee_life_tap(npc, 0).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 55);
    }

    /// `Mob::MeleeLifeTap` sums the AA bonus too (`aabonuses.MeleeLifetap`, mob.cpp:6853): an AA lifetap with no buff heals.
    #[tokio::test]
    async fn an_aa_melee_lifetap_heals_the_attacker() {
        let (mut s, caster, _npc) = zone_fixture();
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.aa.bonuses.melee_lifetap = 50;
            c.max_hp = 1000;
            c.current_hp = 100;
        }
        s.melee_life_tap(caster, 10).await;
        assert_eq!(s.entity.clients[&caster].current_hp, 105);
    }

    /// `Mob::HealDamage` ends in `SendHPUpdate`: a heal on a client goes through `send_hp_update`, which marks the
    /// stats a fork sends after the own HP (`vitals.stats_sent`) and keeps `last_hp`. Before, a bare OP_HPUpdate
    /// went out and the whole-HP stats waited for the next regular update, so the bar lagged after a heal.
    #[tokio::test]
    async fn a_heal_on_a_client_sends_its_own_hp_the_regular_way() {
        let (mut s, caster, _npc) = zone_fixture();
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.max_hp = 1000;
            c.current_hp = 100;
            c.vitals.last_hp = 100;
            c.vitals.stats_sent = 0;
        }
        s.spell_hit_points(caster, caster, 300, 0, false).await;
        let c = &s.entity.clients[&caster];
        assert_eq!(
            c.vitals.stats_sent & crate::vitals::STATS_HP,
            crate::vitals::STATS_HP
        );
        assert_eq!(c.vitals.last_hp, c.current_hp);
    }

    /// `Mob::HealDamage` only acts `if (curhp < maxhp)` (attack.cpp, 1d9cb5c): a heal on a client at full hit points sends nothing,
    /// not even the own OP_HPUpdate of a change since the last one. Before, it sent the update (and the health bar) anyway.
    #[tokio::test]
    async fn a_heal_at_full_hit_points_sends_no_hp_update() {
        let (mut s, caster, _npc) = zone_fixture();
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.current_hp = 1_000_000_000;
            c.vitals.last_hp = 0;
            c.vitals.stats_sent = 0;
            c.outbox.clear();
        }
        s.spell_hit_points(caster, caster, 300, 0, false).await;
        let c = &s.entity.clients[&caster];
        assert_eq!(c.vitals.stats_sent & crate::vitals::STATS_HP, 0);
        assert!(
            !c.outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_HPUpdate),
            "nothing is sent at full health"
        );
    }

    /// spells.cpp:4717: a spell with a maximum hit points effect and a heal (Aegolism) ends with `SendHPUpdate(true)`: the
    /// caster is sent its hit points again after the buff and the action packet. DIFF_SPELLS.md: two OP_HPUpdate in C++, one here.
    #[tokio::test]
    async fn an_hp_buff_with_a_heal_resends_the_hp_update() {
        let (mut s, caster, npc) = zone_fixture();
        let count = |s: &mut Server, op| {
            std::mem::take(&mut s.entity.clients.get_mut(&caster).unwrap().outbox)
                .iter()
                .filter(|(o, _)| *o == op)
                .count()
        };
        let mut aegolism = spell(900, 69, 100, 0, false);
        aegolism.formula.effect_id[1] = 79;
        aegolism.formula.base_value[1] = 0;
        s.spells.insert_for_test(aegolism.clone());
        let mob = s.spell_mob(caster).unwrap();
        count(&mut s, eq_rof2::ops::OP_HPUpdate);
        // cast on another mob: it is the caster's own hit points that go out, once
        s.land_spell(caster, npc, &mob, &aegolism).await;
        assert_eq!(
            count(&mut s, eq_rof2::ops::OP_HPUpdate),
            1,
            "the forced update of the caster"
        );
        // without the heal effect nothing forces it
        let mut stamina = spell(901, 69, 100, 0, false);
        stamina.formula.effect_id[1] = 254;
        s.spells.insert_for_test(stamina.clone());
        s.land_spell(caster, npc, &mob, &stamina).await;
        assert_eq!(
            count(&mut s, eq_rof2::ops::OP_HPUpdate),
            0,
            "no heal effect, no forced update"
        );
        // an NPC caster: the forced OP_MobHealth goes to the client that targets it
        s.entity.clients.get_mut(&caster).unwrap().combat.target = Some(npc);
        let npc_mob = s.spell_mob(npc).unwrap();
        count(&mut s, eq_rof2::ops::OP_MobHealth);
        s.land_spell(npc, npc, &npc_mob, &aegolism).await;
        assert_eq!(
            count(&mut s, eq_rof2::ops::OP_MobHealth),
            1,
            "the NPC's health is sent to its targeter once"
        );
        // a client's pet: the owner, who is not targeting it, gets the health once (mob.cpp:1588)
        s.entity.clients.get_mut(&caster).unwrap().combat.target = None;
        s.entity.npcs.get_mut(&npc).unwrap().pet = Some(crate::pets::PetState::new(
            caster,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        count(&mut s, eq_rof2::ops::OP_MobHealth);
        s.land_spell(npc, npc, &npc_mob, &aegolism).await;
        assert_eq!(
            count(&mut s, eq_rof2::ops::OP_MobHealth),
            1,
            "the pet's owner gets its health once"
        );
    }

    /// mob.cpp:1588-1600 with bot.cpp `Bot::GetOwner`: a bot's forced HP update (an HP buff with a heal it cast) sends its health to its client
    /// owner, who is not targeting it and has no group, once.
    #[tokio::test]
    async fn a_bots_forced_hp_update_reaches_its_owner() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, caster, _) = zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Healbot".into(),
            race: 1,
            class_: 2,
            level: 20,
            hp: 100,
            ..Default::default()
        };
        let bot = s.add_bot(bot_from_data(&row, None));
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.mob.max_hp = 100;
            n.mob.current_hp = 50;
            n.bot.as_deref_mut().unwrap().owner = Some(caster);
        }
        s.entity.clients.get_mut(&caster).unwrap().combat.target = None;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        // the forced update SpellOnTarget ends with for a non-client caster
        s.npc_hp_update(bot, true);
        let health = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_MobHealth)
            .count();
        assert_eq!(health, 1, "the bot's owner gets its health once");
    }

    /// `Mob::HealDamage` of an NPC at full hit points does nothing: no OP_MobHealth to whoever targets it.
    #[tokio::test]
    async fn a_heal_on_a_full_health_npc_sends_no_mob_health() {
        let (mut s, caster, npc) = zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().combat.target = Some(npc);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.current_hp = n.max_hp;
            let h = n.current_hp;
            assert!(h > 0);
        }
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        s.spell_hit_points(caster, npc, 300, 0, false).await;
        assert!(
            !s.entity.clients[&caster]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_MobHealth),
            "nothing is sent for a heal at full health"
        );
    }

    /// A heal that lands with a cast calls `HealDamage(amount, caster)` upstream, with no spell, so a buff that heals once
    /// (Aegolism) says "You have healed X for N points of damage." (YOU_HEAL 9068) and not the heal over time line
    /// HOT_HEAL_SELF 12976; found by the `spfx` scenario.
    #[tokio::test]
    async fn a_heal_of_a_cast_uses_the_plain_heal_line() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, caster, _npc) = zone_fixture();
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 7001);
        sp.name = "Test Aegis".into();
        sp.formula.buff_duration = 100;
        s.spells.insert_for_test(sp);
        s.spells.records = 7002;
        {
            let c = s.entity.clients.get_mut(&caster).unwrap();
            c.max_hp = 1000;
            c.current_hp = 1;
            c.filters = [crate::live_opcodes::SHOW; crate::live_opcodes::FILTER_COUNT];
            c.outbox.clear();
        }
        s.spell_hit_points(caster, caster, 100_000, 7001, false)
            .await;
        let ids: Vec<u32> = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage)
            .map(|(_, b)| u32::from_le_bytes(b[4..8].try_into().unwrap()))
            .collect();
        assert_eq!(ids, [9068]);
    }

    /// `SpellFinished` ends with the spell's nimbus whoever calls it (spells.cpp:2745): a GM's `#castspell` shows it too.
    #[tokio::test]
    async fn a_direct_spell_finished_shows_the_nimbus() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, caster, _npc) = zone_fixture();
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 7003);
        sp.name = "Test Crown".into();
        sp.formula.target_type = 6;
        sp.formula.effect_id = [254; 12];
        sp.extra.ints.nimbus_effect = 251;
        s.spells.insert_for_test(sp);
        s.spells.records = 7004;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        let entry = s.spells.get(7003).unwrap().clone();
        s.spell_finished(caster, caster, &entry).await;
        let n = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpellEffect)
            .count();
        assert_eq!(n, 1);
    }

    /// An effect with no `case` in `Mob::SpellEffect` (307 here) falls to its `default`, which tells the target
    /// "Unknown spell effect N in spell X (id Y)" (spell_effects.cpp:3427); found by the `spfx` scenario.
    #[tokio::test]
    async fn an_effect_without_a_case_is_announced_to_the_target() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, caster, _npc) = zone_fixture();
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), 7005);
        sp.name = "Test Appraisal".into();
        sp.formula.target_type = 6;
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = 307;
        s.spells.insert_for_test(sp);
        s.spells.records = 7006;
        s.entity.clients.get_mut(&caster).unwrap().outbox.clear();
        let entry = s.spells.get(7005).unwrap().clone();
        s.spell_finished(caster, caster, &entry).await;
        let told: String = s.entity.clients[&caster]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
            .collect();
        assert!(
            told.contains("Unknown spell effect 307 in spell Test Appraisal (id 7005)"),
            "{told}"
        );
        // an effect that has its case says nothing
        assert!(SPELL_EFFECT_CASES.contains(&0) && !SPELL_EFFECT_CASES.contains(&307));
    }

    /// `GetMob` returns a dead client, and `DoBuffTic` passes no caster to a heal over time: the buff keeps its
    /// instrument mod once, the caster's focus does not multiply it again. Before, the dead caster was lost and
    /// a heal over time was multiplied by the mod twice.
    #[tokio::test]
    async fn a_dead_casters_buff_keeps_its_mod_and_a_heal_over_time_has_it_once() {
        let (mut s, caster, npc) = zone_fixture();
        let mut heal = spell(424, HEAL_OVER_TIME, 10, 10, false);
        heal.formula.good_effect = 1;
        heal.formula.skill = 70;
        s.spells.insert_for_test(heal.clone());
        // IMMUNE_AGGRO, so a beneficial spell lands on the NPC
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[38] = 1;
        s.land_spell(caster, npc, &sp_mob(&s, caster), &heal).await;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        assert_eq!(n.buffs.slots.iter().flatten().count(), 1, "landed");
        for b in n.buffs.slots.iter_mut().flatten() {
            b.row.instrument_mod = 20;
        }
        n.current_hp = 10;
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 30);
        s.entity.clients.get_mut(&caster).unwrap().combat.dead = true;
        assert_eq!(s.buff_casters(npc).len(), 1);
    }

    /// C++ multiplies the mod in int arithmetic. Before, a huge row overflowed and panicked in a debug build.
    #[tokio::test]
    async fn a_huge_value_times_the_instrument_mod_wraps() {
        let (mut s, caster, _npc) = zone_fixture();
        let mut huge = spell(425, 69, i32::MAX / 2, 10, false);
        huge.formula.skill = 70;
        let m = sp_mob(&s, caster);
        let random = s.zone.as_mut().unwrap().spawns.random.as_mut();
        let value = s.rules.f().calc_spell_effect_value(
            &m,
            &s.rules.formula,
            huge.id,
            &huge.formula,
            0,
            EffectArgs {
                caster_level: 10,
                instrument_mod: 30,
                caster: None,
                buff_caster: None,
                ticsremaining: 0,
            },
            &mut FormulaRandom(random),
        );
        assert_eq!(value, i64::from((i32::MAX / 2).wrapping_mul(30) / 10));
    }
}
