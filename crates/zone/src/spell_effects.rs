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
use eq_rof2::{ops::*, pod, structs::emu::Action_Struct};

use crate::Server;
use crate::buffs::Buff;
use crate::combat::{FormulaRandom, mob_health};
use crate::spell_data::SpellData;

const ROOT: i32 = 99;
const STUN: i32 = 21;
const HEAL_OVER_TIME: i32 = 100;
const SUMMON_PC: i32 = 82;
const MANA_REGEN_V2: i32 = 417;
/// SpecialAbility::SlowImmunity
const SLOW_IMMUNITY: usize = 12;

impl Server {
    pub(crate) fn recalculate_buffs(&mut self, id: u16) {
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let Some(buffs) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
            return;
        };
        let mut bonus = StatBonuses::default();
        let mut melee = crate::melee_bonuses::MeleeBonuses::default();
        let mut mana_regen = 0i64;
        let mut rooted = false;
        let (mut mezzed, mut feared) = (false, false);
        // divine aura, silenced, amnesia, blind
        let mut states = [false; 4];
        let (mut aggro_range, mut assist_range) = (None::<f32>, None::<f32>);
        // invisible, to the undead, to animals; see invisible
        let mut invis = [0u8; 4];
        let was_invisible = buffs.invisible;
        let mut slow = 0i32;
        let mut fast = 0i32;
        let who = crate::spell_bonuses::BonusTarget {
            slow_mitigation: self
                .entity
                .npcs
                .get(&id)
                .map_or(0.0, |n| n.npc_type.combat.slow_mitigation as f32),
            slow_immune: mob.special[SLOW_IMMUNITY] != 0,
        };
        if let Some(z) = self.zone.as_mut() {
            let mut rng = FormulaRandom(z.spawns.random.as_mut());
            for buff in buffs.slots.iter().flatten() {
                let Some(entry) = self.spells.get(buff.row.spell_id) else {
                    continue;
                };
                for (i, &effect) in entry.formula.effect_id.iter().enumerate() {
                    use crate::crowd_control::{SE_CHANGE_FRENZY_RAD, SE_FEAR, SE_HARMONY, SE_MEZ};
                    use crate::spell_states as st;
                    match effect {
                        SE_MEZ => mezzed = true,
                        SE_FEAR => feared = true,
                        st::SE_DIVINE_AURA => states[0] = true,
                        st::SE_SILENCE => states[1] = true,
                        st::SE_AMNESIA => states[2] = true,
                        st::SE_BLIND => states[3] = true,
                        _ => {}
                    }
                    use crate::invisibility as inv;
                    if !matches!(
                        effect,
                        3 | 15 | MANA_REGEN_V2 | ROOT | SE_CHANGE_FRENZY_RAD | SE_HARMONY
                    ) && !crate::spell_bonuses::is_bonus_effect(effect)
                        && !crate::melee_bonuses::is_melee_bonus_effect(effect)
                        && !inv::is_invisibility_effect(effect)
                        && effect != inv::SE_SEE_INVIS
                    {
                        continue;
                    }
                    // CalcSpellEffectValue with the buff's instrument mod and no caster
                    let amount = self.rules.f().calc_spell_effect_value(
                        &mob,
                        &self.rules.formula,
                        entry.id,
                        &entry.formula,
                        i as i32,
                        EffectArgs {
                            caster_level: i32::from(buff.row.caster_level),
                            instrument_mod: buff.row.instrument_mod as u32,
                            caster: None,
                            buff_caster: None,
                            ticsremaining: buff.row.ticsremaining,
                        },
                        &mut rng,
                    );
                    let level = amount.clamp(0, inv::MAX_INVISIBILITY_LEVEL) as u8;
                    match effect {
                        ROOT => rooted = true,
                        inv::SE_INVISIBILITY | inv::SE_INVISIBILITY2 => {
                            invis[0] = invis[0].max(level);
                        }
                        inv::SE_INVIS_VS_UNDEAD | inv::SE_INVIS_VS_UNDEAD2 => {
                            invis[1] = invis[1].max(level);
                        }
                        inv::SE_INVIS_VS_ANIMALS | inv::SE_IMPROVED_INVIS_ANIMALS => {
                            invis[2] = invis[2].max(level);
                        }
                        inv::SE_SEE_INVIS => invis[3] = invis[3].max(level),
                        // a lull or harmony: the shortest reach wins; not on a target over its level
                        SE_CHANGE_FRENZY_RAD | SE_HARMONY => {
                            let max = entry.formula.max_value[i];
                            if max == 0 || i32::from(mob.level) <= max {
                                let range = if effect == SE_HARMONY {
                                    &mut assist_range
                                } else {
                                    &mut aggro_range
                                };
                                let amount = amount as f32;
                                *range = Some(range.map_or(amount, |r| r.min(amount)));
                            }
                        }
                        3 => {
                            let speed =
                                amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                            slow = slow.min(speed);
                            fast = fast.max(speed);
                        }
                        15 | MANA_REGEN_V2 => mana_regen = mana_regen.saturating_add(amount),
                        _ if crate::melee_bonuses::is_melee_bonus_effect(effect) => {
                            crate::melee_bonuses::apply(
                                &mut melee,
                                crate::spell_bonuses::BuffEffect {
                                    id: effect,
                                    value: amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                                        as i32,
                                    base: entry.formula.base_value[i],
                                    limit: entry.limit_value[i],
                                },
                            );
                        }
                        _ => crate::spell_bonuses::apply(
                            &mut bonus,
                            &who,
                            crate::spell_bonuses::BuffEffect {
                                id: effect,
                                value: amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                                    as i32,
                                base: entry.formula.base_value[i],
                                limit: entry.limit_value[i],
                            },
                        ),
                    }
                }
            }
        }
        let Some(buffs) = self.buffs_mut(id) else {
            return;
        };
        buffs.stats = bonus;
        buffs.melee = melee;
        // "Bards do not get mana regen from spells."
        buffs.mana_regen = if mob.class == eq_formulas::mob::class::BARD {
            0
        } else {
            mana_regen
        };
        buffs.rooted = rooted;
        buffs.mezzed = mezzed;
        buffs.feared = feared;
        [
            buffs.divine_aura,
            buffs.silenced,
            buffs.amnesia,
            buffs.blind,
        ] = states;
        buffs.aggro_range = aggro_range;
        buffs.assist_range = assist_range;
        [
            buffs.invisible,
            buffs.invisible_undead,
            buffs.invisible_animals,
            buffs.see_invis,
        ] = invis;
        buffs.speed = if slow < 0 { slow } else { fast };
        if rooted && let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.mob.buffs.fill_profile(&mut c.pp);
        }
        self.invisibility_recalculated(id, was_invisible);
        // Mob::CalcBonuses ends with SetAttackTimer: a client's haste counts from its next swing
        // (an NPC's delay is worked out on every pass of its fight)
        self.refresh_client_attack_timers(id);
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
    ) {
        self.land_spell_with(caster, target, m, entry, None).await;
    }

    /// SpellOnTarget with the resist adjustment an NPC spell list entry carries.
    pub(crate) async fn land_spell_with(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        resist_adjust: Option<i32>,
    ) {
        self.land_spell_reflected(caster, target, m, entry, resist_adjust, 0)
            .await;
        // TryTriggerOnCastRequirement after the effects that take mana or endurance (15, 189, 198,
        // 401, 402 from the target; 350 and a mana tap's 15 from the caster)
        let has = |effects: &[i32]| entry.formula.effect_id.iter().any(|e| effects.contains(e));
        if has(&[15, 189, 198, 401, 402]) {
            Box::pin(self.try_trigger_on_cast_requirement(target)).await;
        }
        if has(&[15, 350]) && caster != target {
            Box::pin(self.try_trigger_on_cast_requirement(caster)).await;
        }
        // a buff whose counted hits this spell used up casts its spell (spell_triggers.rs)
        if !self.fade_casts.is_empty() {
            Box::pin(self.run_fade_casts()).await;
        }
    }

    /// CalcSpellEffectValue for effect `i` of a spell as it lands.
    fn instant_effect_value(
        &mut self,
        defender: &Mob,
        m: &Mob,
        entry: &SpellData,
        i: usize,
        imod: u32,
    ) -> i64 {
        self.rules.f().calc_spell_effect_value(
            defender,
            &self.rules.formula,
            entry.id,
            &entry.formula,
            i as i32,
            EffectArgs {
                caster_level: i32::from(m.level),
                instrument_mod: imod,
                caster: Some(m),
                buff_caster: None,
                ticsremaining: 0,
            },
            &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
        )
    }

    /// SpellOnTarget's `reflect_effectiveness`: not 0 for a spell that was reflected (it is not
    /// reflected again, and its damage is that percent of the spell's base damage).
    async fn land_spell_reflected(
        &mut self,
        caster: u16,
        target: u16,
        m: &Mob,
        entry: &SpellData,
        resist_adjust: Option<i32>,
        reflect: i32,
    ) {
        let Some(defender) = self.spell_mob(target) else {
            return;
        };
        // a blocked buff of the target (or of its owner, for a pet) does not land
        if self.is_blocked_buff(target, entry.id) {
            return;
        }
        let s = &entry.formula;
        let imod = self.instrument_mod(caster, entry);
        if s.detrimental && self.entity.clients.get(&target).is_some_and(|c| c.gminvul) {
            return;
        }
        // nothing lands on one under Divine Aura (spell_states.rs)
        if self.spell_blocked_by_divine_aura(caster, target, entry) {
            return;
        }
        // a client's charm: who has a pet charms nobody, and nobody's pet is charmed (checked when the
        // cast began; either may have changed since)
        // "CanMemoryBlurFromMez": whether the target was mesmerised before this spell
        let was_mezzed = self.is_mezzed(target);
        let charm =
            crate::charm::is_charm_spell(entry) && self.entity.clients.contains_key(&caster);
        if charm && !self.pass_charm_target_restriction(caster, target, false) {
            return;
        }
        // DoCastingChecksOnTarget: the target does not meet the spell's restriction
        // (cast_restriction.rs)
        if entry.cast_restriction != 0
            && !self.pass_cast_restriction(target, entry.cast_restriction)
        {
            self.send_cast_restriction_message(caster, entry.cast_restriction, true);
            return;
        }
        if self.already_invisible(caster, target, entry) {
            return;
        }
        // "Any detrimental spell cast on you will drop invisible"
        if s.detrimental {
            self.break_invisible_spells(target);
        }
        // a client's lull on a target over its level
        let harmony = crate::crowd_control::is_harmony_spell(entry);
        if !self.harmony_level_check(caster, target, entry) {
            return;
        }
        // a reflect effect of the target turns the spell back on its caster (spell_saves.rs)
        if reflect == 0
            && let Some((effectiveness, resist)) = self.try_reflect(caster, target, entry)
        {
            if let Some(reflector) = self.spell_mob(target) {
                Box::pin(self.land_spell_reflected(
                    target,
                    caster,
                    &reflector,
                    entry,
                    resist_adjust.map(|a| a - resist),
                    effectiveness,
                ))
                .await;
            }
            return;
        }
        // the resist check reads the caster's resist rate focus and the target's own
        // (FcResistIncoming); the buffs behind them count a hit
        let resisted_check = s.detrimental && caster != target;
        let mut resist_defender = None;
        if resisted_check && s.resist_type != 0 {
            use crate::spell_mods::FocusKind;
            self.count_focus_hit(caster, FocusKind::ResistRate, entry);
            let incoming = self.focus_effect(target, FocusKind::ResistIncoming, entry);
            if incoming != 0 {
                let mut d = defender.clone();
                d.focus[eq_formulas::spells::focus::FC_RESIST_INCOMING] = i64::from(incoming);
                resist_defender = Some(d);
            }
        }
        let r = &self.rules.formula;
        let mut rng = FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
        // a Harm Touch under the Unholy Aura discipline resists as disease
        let resist_type = if crate::spell_crit::is_harm_touch(entry.id)
            && self.entity.mob_ref(caster).is_some_and(|m| {
                m.buffs
                    .slots
                    .iter()
                    .flatten()
                    .any(|b| b.row.spell_id == DISC_UNHOLY_AURA)
            }) {
            5
        } else {
            s.resist_type
        };
        let resist = if resisted_check && resist_type != 0 {
            self.rules.f().resist_spell(
                resist_defender.as_ref().unwrap_or(&defender),
                r,
                resist_type as u8,
                entry.id,
                s,
                Some(m),
                None,
                ResistOptions {
                    is_root: s.effect_id.contains(&ROOT),
                    use_resist_override: resist_adjust.is_some(),
                    resist_override: resist_adjust.unwrap_or(0),
                    // SpellOnTarget: charisma counts in the check of a charm, a mez and a fear
                    charisma_check: crate::charm::is_charm_spell(entry)
                        || crate::crowd_control::is_mez_spell(entry)
                        || crate::crowd_control::is_fear_spell(entry),
                    ..Default::default()
                },
                &mut rng,
            )
        } else {
            100.0
        };
        // a lull earns no hate unless it is resisted and a second (charisma) check fails as well
        let hated = if harmony {
            resist <= 0.0 && !self.lull_charisma_check(&defender, m, entry)
        } else {
            true
        };
        // what the spell earns in hate, landed or resisted (spell_aggro.rs)
        if s.detrimental && hated && self.entity.npcs.contains_key(&target) {
            let aggro = self.check_aggro_amount(caster, m, target, entry, false);
            self.spell_aggro(caster, target, aggro);
        }
        // IsImmuneToSpell: an NPC that cannot be charmed, or is over the spell's level
        if charm && self.charm_immune(caster, target, entry) {
            return;
        }
        if self.crowd_control_immune(caster, target, entry) {
            return;
        }
        // SpellOnTarget: a feedbackable spell is answered by the target's spell damage shield
        if entry.feedbackable && caster != target {
            Box::pin(self.damage_shield(target, caster, true)).await;
        }
        // BreakFeignDeathWhenCastOn: a hostile spell stands a feigned player up, resisted or not
        if s.detrimental && caster != target {
            self.break_feign_death_when_cast_on(target, resist <= 0.0);
        }
        if resist <= 0.0 {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(13, "Your target resisted the spell.");
            }
            // a resisted spell is counted by the buffs that count spells
            self.count_spell_hits(caster, target);
            return;
        }
        // a beneficial spell (not a summon) earns hate from those who hate the one it lands on
        if !s.detrimental && !s.effect_id.contains(&SUMMON_PC) {
            self.spell_heal_aggro(caster, m, target, entry);
        }
        let r = &self.rules.formula;
        let duration = self
            .rules
            .f()
            .calc_buff_duration(r, entry.id, s, m, &defender, 0);
        let duration = if duration > 0 {
            self.count_focus_hit(caster, crate::spell_mods::FocusKind::Duration, entry);
            self.count_focus_hit(caster, crate::spell_mods::FocusKind::DurByTic, entry);
            self.rules.f().act_spell_duration(m, entry.id, s, duration)
        } else {
            duration
        };
        let timed = duration != 0;
        // Mob::SpellEffect's buffslot: -2 for a spell that is not a buff
        let mut buff_slot: i32 = -2;
        if timed {
            let [x, y, z, _] = self.combat_body(target).map_or([0.0; 4], |body| body.pos);
            let name = self
                .entity
                .clients
                .get(&caster)
                .map_or_else(String::new, |c| eq_db_repos::latin1_decode(&c.name));
            let mut buff = Buff {
                row: CharacterBuffs {
                    spell_id: entry.id,
                    caster_level: m.level,
                    caster_name: name,
                    ticsremaining: duration,
                    persistent: u8::from(entry.persist_death),
                    instrument_mod: imod as _,
                    caston_x: x as i32,
                    caston_y: y as i32,
                    caston_z: z as i32,
                    counters: crate::spell_instant::calculate_counters(entry),
                    ..Default::default()
                },
                caster,
            };
            self.init_buff_runes(&mut buff, entry, &defender);
            let Some(slot) = self.add_spell_buff(target, entry, buff) else {
                return;
            };
            buff_slot = slot as i32;
            // SE_DeathSave: the buff keeps its caster's Unfailing Divinity
            if s.effect_id.contains(&crate::spell_saves::SE_DEATH_SAVE) {
                let extra = self.unfailing_divinity(caster);
                if let Some(b) = self
                    .buffs_mut(target)
                    .and_then(|b| b.slots.get_mut(slot)?.as_mut())
                {
                    b.row.ExtraDIChance = extra;
                }
            }
        }

        let from = self.combat_body(caster);
        if let Some(from) = from {
            let mut action: Action_Struct = pod::zeroed();
            action.target = target;
            action.source = caster;
            action.level = u16::from(m.level);
            action.instrument_mod = imod as _;
            action.hit_heading = from.pos[3];
            action.r#type = 0xe7;
            action.spell = entry.id;
            action.spell_level = m.level;
            action.effect_flag = if timed { 4 } else { 0 };
            let area = self.combat_body(target).unwrap_or(from);
            let squared_range = (self.rules.i("Range:SpellMessages") as f32).powi(2);
            let packet = pod::bytes(&action);
            for c in self.entity.clients.values_mut() {
                let distance: f32 = c.position[..3]
                    .iter()
                    .zip(area.pos[..3].iter())
                    .map(|(x, y)| (x - y).powi(2))
                    .sum();
                if c.id == caster || c.id == target || distance < squared_range {
                    c.queue_connected(OP_Action, packet.to_vec());
                }
            }
        }

        // Mob::SpellEffect: EVENT_SPELL_EFFECT_CLIENT / _NPC; a non-zero return from the script
        // recalculates the bonuses and skips the spell's own effects
        let event = if self.entity.clients.contains_key(&target) {
            Some(crate::quest::Event::SpellEffectClient)
        } else if self.entity.npcs.contains_key(&target) {
            Some(crate::quest::Event::SpellEffectNpc)
        } else {
            None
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
                return;
            }
        }
        // the base effects focus is in the values of the instant effects
        if m.base_effect_focus {
            self.count_focus_hit(caster, crate::spell_mods::FocusKind::BaseEffects, entry);
        }
        // SummonedItem: what the spell summons, given when its effects are done
        let mut summoned = None;
        // `spell_trigger_cast_complete`: one of the spell's shared-roll triggers has cast
        let mut trigger_complete = false;
        for (i, &effect) in s.effect_id.iter().enumerate() {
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
            if matches!(effect, 33 | 106 | 108) {
                self.summon_pet_effect(target, entry).await;
                continue;
            }
            // SE_Charm: the NPC is the caster's pet while the buff holds (charm.rs)
            if effect == crate::charm::SE_CHARM {
                if charm && let Ok(slot) = usize::try_from(buff_slot) {
                    self.charm_effect(caster, target, entry, slot, resist, defender.cha);
                }
                continue;
            }
            // SE_SummonHorse: a client's mount
            if effect == crate::horse::SE_SUMMON_HORSE {
                if self.entity.clients.contains_key(&target) {
                    self.summon_horse(target, entry.id).await;
                }
                continue;
            }
            // SE_SummonItem and SE_SummonItemIntoBag (spell_items.rs)
            if matches!(
                effect,
                crate::spell_items::SE_SUMMON_ITEM | crate::spell_items::SE_SUMMON_ITEM_INTO_BAG
            ) {
                self.summon_item_effect(caster, target, entry, i, &mut summoned)
                    .await;
                continue;
            }
            // SE_Mez, SE_Fear and SE_WipeHateList (crowd_control.rs)
            match effect {
                crate::crowd_control::SE_MEZ => {
                    self.mesmerize(target);
                    continue;
                }
                crate::crowd_control::SE_FEAR => {
                    self.fear_effect(target, usize::try_from(buff_slot).ok());
                    continue;
                }
                crate::crowd_control::SE_WIPE_HATE_LIST => {
                    let value = self.instant_effect_value(&defender, m, entry, i, imod);
                    self.wipe_hate_effect(m, target, entry, value, was_mezzed);
                    continue;
                }
                _ => {}
            }
            if crate::dispels::is_dispel_effect(effect) {
                let value = self.instant_effect_value(&defender, m, entry, i, imod);
                self.dispel_effect(caster, target, m, entry, i, value);
                continue;
            }
            // the effects that move the target (spell_travel.rs)
            if crate::spell_travel::is_travel_effect(effect) {
                let value = self.instant_effect_value(&defender, m, entry, i, imod);
                self.travel_effect(caster, target, entry, i, value).await;
                continue;
            }
            // blind's cure, levitation, shadow step and the summons (spell_states.rs)
            if crate::spell_states::is_state_effect(effect) {
                let value = self.instant_effect_value(&defender, m, entry, i, imod);
                self.state_effect(caster, target, entry, i, value).await;
                continue;
            }
            // the spells this one casts as it lands (spell_triggers.rs)
            if crate::spell_triggers::is_trigger_effect(effect) {
                self.trigger_effect(caster, target, entry, i, &mut trigger_complete)
                    .await;
                continue;
            }
            // hit points, mana and endurance moved between pools (spell_pools.rs)
            if crate::spell_pools::is_pool_effect(effect) {
                self.pool_effect(caster, target, entry, i).await;
                continue;
            }
            // the effects that act once, as the spell lands (spell_instant.rs)
            if crate::spell_instant::is_instant_effect(effect) {
                let value = self.instant_effect_value(&defender, m, entry, i, imod);
                self.instant_effect(caster, target, entry, i, value, timed)
                    .await;
                continue;
            }
            // a mana tap acts as a buff too
            let mana_tap =
                effect == se::CURRENT_MANA && crate::spell_instant::is_mana_tap_spell(entry);
            if !matches!(effect, se::CURRENT_HP_ONCE | 358 | STUN)
                && !mana_tap
                && (timed || !matches!(effect, se::CURRENT_HP | se::CURRENT_MANA))
            {
                continue;
            }
            let amount = self.instant_effect_value(&defender, m, entry, i, imod);
            match effect {
                // "no messages are given on live if this fails"
                se::CURRENT_HP | se::CURRENT_HP_ONCE
                    if !self.pass_cast_restriction(target, entry.limit_value[i]) => {}
                se::CURRENT_HP | se::CURRENT_HP_ONCE => {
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
                    // GetActSpellDamage / GetActSpellHealing: focus, item amounts, criticals (a direct cast)
                    if !timed {
                        if hp < 0 && reflect != 0 {
                            // a reflected spell: its base damage, without the caster's focus
                            let base =
                                (f64::from(s.base_value[i]) * f64::from(resist) / 100.0) as i64;
                            hp = self.act_reflected_spell_damage(caster, entry, base, reflect);
                        } else if hp < 0 {
                            hp = self.act_spell_damage_on(caster, entry, hp, Some(target));
                        } else if hp > 0 {
                            hp = self.act_spell_healing(caster, entry, hp, target);
                        }
                    }
                    self.spell_hit_points(caster, target, hp, entry.id, false)
                        .await;
                }
                se::CURRENT_MANA | 358 => {
                    self.spell_mana_effect(caster, target, &defender, entry, amount);
                }
                STUN => self.spell_stun(target, amount, s.max_value[i], s.detrimental),
                _ => {}
            }
        }
        self.give_summoned_item(target, summoned).await;
        // SpellOnTarget's end: a detrimental spell that landed is counted on both sides
        if s.detrimental {
            self.count_spell_hits(caster, target);
        }
    }

    pub(crate) fn spell_hate(&mut self, caster: u16, target: u16, hate: i64, damage: i64) {
        // a client in the zone, or a client's pet (its kills are credited to the owner)
        let credited = self
            .entity
            .clients
            .get(&caster)
            .is_some_and(|c| c.in_zone() && !c.combat.dead)
            || self.entity.npcs.get(&caster).is_some_and(|n| {
                n.pet
                    .as_ref()
                    .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
            });
        if caster == 0 || caster == target || !credited {
            return;
        }
        // AddToHateList: the hate modifier of one who is on the list already
        let modified = self.hate_modified(caster, hate);
        let Some(n) = self.entity.npcs.get_mut(&target) else {
            return;
        };
        let has = |id| crate::combat_data::ability(&n.npc_type.special_abilities, id).0 != 0;
        if has(24) || has(49) {
            return;
        }
        let hate = if n.combat.hate.contains(caster) {
            modified
        } else {
            hate + i64::from(self.rules.i("Aggro:InitialAggroBonus"))
        };
        let dmg = damage.min(n.current_hp);
        n.combat.hate.add(caster, hate, dmg);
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
            // CommonDamage: the damage counts on the hate list, with no hate of its own (that is
            // SpellOnTarget's and the tick's); a feigned player's does not
            if !self.is_feigned(caster) {
                self.spell_hate(caster, target, 0, damage);
            }
            self.apply_spell_damage(caster, target, damage, spell, tick)
                .await;
            if !tick {
                self.break_root_from_damage(caster, target, spell);
            }
        } else if amount > 0 {
            self.heal_damage(target, amount);
        }
    }

    /// `Mob::HealDamage`: hit points up to the most the mob can have, and the packets that show it.
    pub(crate) fn heal_damage(&mut self, target: u16, amount: i64) {
        if amount > 0 {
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
            if let Some(m) = self.entity.mob_mut(target) {
                m.current_hp = m
                    .current_hp
                    .saturating_add(amount)
                    .min(max.max(m.current_hp));
            }
            if let Some(c) = self.entity.clients.get_mut(&target) {
                let hp = c.current_hp;
                let packet = crate::structs::emu::SpawnHPUpdate_Struct {
                    cur_hp: hp.saturating_sub(m.itembonuses.hp) as u32,
                    max_hp: (max - m.itembonuses.hp) as i32,
                    spawn_id: target as i16,
                };
                c.queue(OP_HPUpdate, crate::pod::to_vec(&packet));
            }
            let hp = self.mob_ref(target).map_or(0, |m| m.current_hp);
            let packet = mob_health(target, hp, max);
            self.queue_mob_health(target, &packet);
        }
    }

    fn break_root_from_damage(&mut self, caster: u16, target: u16, spell: u16) {
        let Some((from, to)) = self.spell_mob(caster).zip(self.spell_mob(target)) else {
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
        if !root.formula.detrimental || root.id == spell {
            return;
        }
        let scale = match i32::from(from.level) - i32::from(to.level) {
            2 => 80,
            3..=20 => 60,
            22.. => 20,
            _ => 100,
        };
        let chance = (self.rules.i("Spells:RootBreakFromSpells") * scale / 100).max(1);
        if FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()).roll(chance) {
            self.fade_spell_buff(target, slot);
        }
    }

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
        // the stun resist of items, buffs and AA ranks
        if self.spell_stun_resisted(id) {
            return;
        }
        self.stun_mob(id, duration);
    }

    pub(crate) fn change_spell_mana(&mut self, id: u16, delta: i64) {
        let Some(mob) = self.spell_mob(id).filter(|m| m.is_client) else {
            return;
        };
        let max = self
            .rules
            .f()
            .calc_max_mana(&mob, &self.rules.formula, &self.combat_data.base)
            .max
            .max(0);
        let c = self.entity.clients.get_mut(&id).unwrap();
        let previous = c.mana;
        c.mana = previous.saturating_add(delta).clamp(0, max.max(previous));
        if c.mana != previous {
            self.send_spell_mana(id, 0, -1, true);
        }
    }

    /// NPC::Process: on the 6 s `tic_timer`, EVENT_TICK for an NPC whose scripts handle it.
    pub(crate) async fn process_npc_tick_events(&mut self) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let due: Vec<(u16, u32)> = self
            .entity
            .npcs
            .values_mut()
            .filter(|n| !n.p_depop)
            .filter_map(|n| n.quest_tic.check().then_some((n.id, n.npc_type.npc_id)))
            .collect();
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

    pub(crate) async fn process_spell_ticks(&mut self) {
        // spells of buffs whose counted hits ran out outside a hit or a landing
        if !self.fade_casts.is_empty() {
            Box::pin(self.run_fade_casts()).await;
        }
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
                    .filter(|n| !n.p_depop)
                    .filter_map(|n| {
                        (!n.buffs.slots.is_empty() && n.buffs.tick.check()).then_some(n.id)
                    }),
            )
            .collect();
        for id in ids {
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
                let Some(target) = self.spell_mob(id).map(Box::new) else {
                    break;
                };
                let caster = self.spell_mob(buff.caster).map(Box::new);
                // Mob::DoBuffTic: EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT / _NPC; a non-zero return skips
                // this tic's effects (the buff still counts down)
                let event = if self.entity.clients.contains_key(&id) {
                    crate::quest::Event::SpellEffectBuffTicClient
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
                let effects: &[i32] = if skip { &[] } else { &entry.formula.effect_id };
                for (i, &effect) in effects.iter().enumerate() {
                    // DoBuffTic: the charm may break, and does when its caster is gone
                    if effect == crate::charm::SE_CHARM && self.is_charmed(id) {
                        let holds = match caster.as_deref() {
                            Some(caster) => self.pass_charisma_check(&target, caster, &entry),
                            None => false,
                        };
                        if !holds {
                            self.charm_break(id);
                            break;
                        }
                    }
                    self.invisibility_tick(id, &buff, &entry, effect, caster.as_deref(), &target);
                    // DoBuffTic: a frightened mob may shake the fear off
                    if effect == crate::crowd_control::SE_FEAR
                        && !self.fear_holds(&target, caster.as_deref(), &entry)
                    {
                        self.fade_spell_buff(id, slot);
                        break;
                    }
                    // DoBuffTic: a lasting memory blur is tried again (not the blur of a mez)
                    if effect == crate::crowd_control::SE_WIPE_HATE_LIST
                        && !crate::crowd_control::is_mez_spell(&entry)
                        && let Some(caster) = caster.as_deref()
                    {
                        let value = i64::from(entry.formula.base_value[i]);
                        self.wipe_hate_effect(caster, id, &entry, value, false);
                    }
                    if effect == ROOT {
                        let mut rng =
                            FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
                        if rng.roll(self.rules.i("Spells:RootBreakCheckChance"))
                            && self.rules.f().resist_spell(
                                &target,
                                &self.rules.formula,
                                entry.formula.resist_type as u8,
                                entry.id,
                                &entry.formula,
                                caster.as_deref(),
                                None,
                                ResistOptions {
                                    is_root: true,
                                    ..Default::default()
                                },
                                &mut rng,
                            ) < 100.0
                        {
                            self.fade_spell_buff(id, slot);
                            break;
                        }
                    }
                    // DoBuffTic: a lasting interrupt is rolled again on each tick
                    if effect == crate::spell_instant::SE_INTERRUPT_CASTING {
                        self.interrupt_casting_effect(id, entry.formula.base_value[i], true);
                    }
                    if !matches!(
                        effect,
                        se::CURRENT_HP | HEAL_OVER_TIME | crate::spell_instant::SE_HATE
                    ) {
                        continue;
                    }
                    // DoBuffTic: a tick the mob does not meet the limit's restriction for
                    if effect == se::CURRENT_HP
                        && !self.pass_cast_restriction(id, entry.limit_value[i])
                    {
                        continue;
                    }
                    let amount = self.rules.f().calc_spell_effect_value(
                        &target,
                        &self.rules.formula,
                        entry.id,
                        &entry.formula,
                        i as i32,
                        EffectArgs {
                            caster_level: i32::from(buff.row.caster_level),
                            instrument_mod: buff.row.instrument_mod as u32,
                            caster: caster.as_deref(),
                            buff_caster: caster.as_deref(),
                            ticsremaining: buff.row.ticsremaining,
                        },
                        &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
                    );
                    // DoBuffTic: the hate of a lasting hate spell, more or less of it
                    if effect == crate::spell_instant::SE_HATE {
                        if caster.is_some() {
                            self.hate_effect(buff.caster, id, amount);
                        }
                        continue;
                    }
                    // DoBuffTic: a tick of damage earns its base amount in hate (not while its
                    // caster feigns)
                    if effect == se::CURRENT_HP
                        && amount < 0
                        && caster.is_some()
                        && entry.formula.detrimental
                        && !self.is_feigned(buff.caster)
                    {
                        self.spell_hate(buff.caster, id, amount.saturating_neg(), 0);
                    }
                    // GetActDoTDamage / GetActSpellHealing for the tick
                    let amount = if amount < 0 {
                        self.act_dot_damage(buff.caster, &entry, amount, id)
                    } else if amount > 0 {
                        self.act_spell_healing_from(buff.caster, &entry, amount, id, true)
                    } else {
                        amount
                    };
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
                let suspended = self
                    .zone
                    .as_ref()
                    .is_some_and(|z| z.newzone_data.suspend_buffs != 0);
                if matches!(entry.formula.buff_duration_formula, 50 | 51)
                    || buff.row.ticsremaining == -1000
                    || (suspended && entry.suspendable)
                {
                    continue;
                }
                let mut expired = false;
                if let Some(buffs) = self.buffs_mut(id)
                    && let Some(b) = buffs.slots.get_mut(slot).and_then(Option::as_mut)
                {
                    b.row.ticsremaining -= 1;
                    expired = b.row.ticsremaining < 0;
                    buffs.mark_dirty();
                }
                if expired {
                    // BuffFadeBySlot with its CastOnFadeEffect spells
                    Box::pin(self.expire_spell_buff(id, slot)).await;
                }
            }
            if let Some(c) = self.entity.clients.get_mut(&id).filter(|c| !c.combat.dead) {
                c.mob.buffs.fill_profile(&mut c.pp);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;

    fn spell(id: u16, effect: i32, value: i32, duration: u32, detrimental: bool) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), id);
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

    fn zone_fixture() -> (Server, u16, u16) {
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
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 6;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 20;
        c.mana = 50;
        let caster = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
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
        (s, caster, npc)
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
}
