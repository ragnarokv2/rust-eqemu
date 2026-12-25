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
pub(crate) mod tests;
