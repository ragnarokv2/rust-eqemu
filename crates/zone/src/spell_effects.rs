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
use crate::buffs::Buff;
use crate::combat::{FormulaRandom, mob_health};
use crate::spell_data::SpellData;

const ROOT: i32 = 99;
const STUN: i32 = 21;
const INTERRUPT_CASTING: i32 = 193;
const HEAL_OVER_TIME: i32 = 100;

fn add_bonus(bonus: &mut StatBonuses, effect: i32, amount: i64) {
    let value = amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let stat = match effect {
        1 => &mut bonus.ac,
        2 => &mut bonus.atk,
        4 => &mut bonus.str,
        5 => &mut bonus.dex,
        6 => &mut bonus.agi,
        7 => &mut bonus.sta,
        8 => &mut bonus.int,
        9 => &mut bonus.wis,
        10 => &mut bonus.cha,
        69 => {
            bonus.flat_max_hp_change = bonus.flat_max_hp_change.saturating_add(amount);
            return;
        }
        97 => {
            bonus.mana = bonus.mana.saturating_add(amount);
            return;
        }
        _ => return,
    };
    *stat = stat.saturating_add(value);
}

impl Server {
    pub(crate) fn recalculate_buffs(&mut self, id: u16) {
        let Some(mob) = self.spell_mob(id) else {
            return;
        };
        let Some(buffs) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
            return;
        };
        let mut bonus = StatBonuses::default();
        let mut mana_regen = 0i64;
        let mut rooted = false;
        let mut slow = 0i32;
        let mut fast = 0i32;
        if let Some(z) = self.zone.as_mut() {
            let mut rng = FormulaRandom(z.spawns.random.as_mut());
            for buff in buffs.slots.iter().flatten() {
                let Some(entry) = self.spells.get(buff.row.spell_id) else {
                    continue;
                };
                for (i, &effect) in entry.formula.effect_id.iter().enumerate() {
                    if !matches!(effect, 1..=10 | 15 | 69 | 97 | ROOT) {
                        continue;
                    }
                    let amount = crate::buffs::value(
                        self.rules.f(),
                        &mob,
                        &entry.formula,
                        i,
                        buff,
                        &mut rng,
                    );
                    match effect {
                        ROOT => rooted = true,
                        3 => {
                            let speed =
                                amount.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                            slow = slow.min(speed);
                            fast = fast.max(speed);
                        }
                        15 => mana_regen = mana_regen.saturating_add(amount),
                        _ => add_bonus(&mut bonus, effect, amount),
                    }
                }
            }
        }
        // NPC::ApplyAISpellEffects: the `npc_spells_effects` rows count as buff effects with their base value
        for &(effect, base, _, _) in self
            .entity
            .npcs
            .get(&id)
            .map_or(&[][..], |n| n.spell_effects.as_slice())
        {
            match i32::from(effect) {
                ROOT => rooted = true,
                3 => {
                    slow = slow.min(base);
                    fast = fast.max(base);
                }
                15 => mana_regen = mana_regen.saturating_add(i64::from(base)),
                e @ (1..=10 | 69 | 97) => add_bonus(&mut bonus, e, i64::from(base)),
                _ => {}
            }
        }
        let Some(buffs) = self.buffs_mut(id) else {
            return;
        };
        buffs.stats = bonus;
        buffs.mana_regen = mana_regen;
        buffs.rooted = rooted;
        buffs.speed = if slow < 0 { slow } else { fast };
        if rooted && let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.mob.buffs.fill_profile(&mut c.pp);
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
        let Some(defender) = self.spell_mob(target) else {
            return;
        };
        // a blocked buff of the target (or of its owner, for a pet) does not land
        if self.is_blocked_buff(target, entry.id) {
            return;
        }
        let s = &entry.formula;
        // SE_Charm: the target restrictions and the charm immunities
        if Self::is_charm_spell(entry) && !self.charm_allowed(caster, target, entry) {
            return;
        }
        let imod = self.instrument_mod(caster, entry);
        // SpellOnTarget's PVP check: a spell between players needs the flags or a duel
        // (resurrection and bind sight pass)
        if caster != target
            && !(s.detrimental && s.effect_id.contains(&81) || s.effect_id.contains(&73))
            && self.pvp_spell_allowed(caster, target, s.detrimental) == Some(false)
        {
            if s.detrimental {
                let name = self.clean_name(caster);
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message_string_args(13, 424, &[&name]); // YOU_ARE_PROTECTED
                }
            } else if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(13, 263); // SPELL_NO_HOLD
            }
            return;
        }
        if s.detrimental && self.entity.clients.get(&target).is_some_and(|c| c.gminvul) {
            return;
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
        let resist = if s.detrimental && caster != target && resist_type != 0 {
            self.rules.f().resist_spell(
                &defender,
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
                    ..Default::default()
                },
                &mut rng,
            )
        } else {
            100.0
        };
        if s.detrimental && self.entity.npcs.contains_key(&target) {
            self.spell_hate(caster, target, i64::from(entry.extra_hate.max(0)) + 1, 0);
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
            return;
        }
        let r = &self.rules.formula;
        let duration = self
            .rules
            .f()
            .calc_buff_duration(r, entry.id, s, m, &defender, 0);
        let duration = if duration > 0 {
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
                    ..Default::default()
                },
                caster,
            };
            self.init_buff_runes(&mut buff, entry, &defender);
            let Some(slot) = self.add_spell_buff(target, entry, buff) else {
                return;
            };
            buff_slot = slot as i32;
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
            // SE_TemporaryPets: swarms and wards of the caster (pet_kinds.rs)
            if effect == 152 {
                if self.entity.mob_ref(caster).is_some() {
                    // this makes the necro epic 1.5/2.0 proc work properly
                    let name = (!matches!(entry.id, 6882 | 6884)).then(|| {
                        let mut n = self.clean_name(caster);
                        n.extend_from_slice(b"`s_pet");
                        n
                    });
                    self.temporary_pets(caster, entry.id, Some(target), name, 0, true, false)
                        .await;
                }
                continue;
            }
            // SE_Charm (pet_kinds.rs)
            if effect == crate::pet_kinds::SE_CHARM {
                self.charm_effect(target, caster, entry, buff_slot, resist);
                continue;
            }
            // SE_SuspendPet (pets.rs)
            if effect == 151 {
                if self.entity.clients.contains_key(&target) {
                    self.suspend_minion(target, s.base_value[i]).await;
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
            if !matches!(effect, se::CURRENT_HP_ONCE | 358 | STUN)
                && (timed || !matches!(effect, se::CURRENT_HP | se::CURRENT_MANA))
            {
                continue;
            }
            let amount = self.rules.f().calc_spell_effect_value(
                &defender,
                &self.rules.formula,
                entry.id,
                s,
                i as i32,
                EffectArgs {
                    caster_level: i32::from(m.level),
                    instrument_mod: imod,
                    caster: Some(m),
                    buff_caster: None,
                    ticsremaining: 0,
                },
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            );
            match effect {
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
                        if hp < 0 {
                            hp = self.act_spell_damage(caster, entry, hp);
                        } else if hp > 0 {
                            hp = self.act_spell_healing(caster, entry, hp, target);
                        }
                    }
                    self.spell_hit_points(caster, target, hp, entry.id, false)
                        .await;
                }
                se::CURRENT_MANA | 358 => self.change_spell_mana(target, amount),
                STUN => self.spell_stun(target, amount, s.max_value[i], s.detrimental),
                _ => {}
            }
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
        let Some(n) = self.entity.npcs.get_mut(&target) else {
            return;
        };
        let has = |id| crate::combat_data::ability(&n.npc_type.special_abilities, id).0 != 0;
        if has(24) || has(49) {
            return;
        }
        let initial = if n.combat.hate.contains(caster) {
            0
        } else {
            i64::from(self.rules.i("Aggro:InitialAggroBonus"))
        };
        let dmg = damage.min(n.current_hp);
        n.combat.hate.add(caster, hate + initial, dmg);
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
            self.spell_hate(caster, target, damage, damage);
            self.apply_spell_damage(caster, target, damage, spell, tick)
                .await;
            if !tick {
                self.break_root_from_damage(caster, target, spell);
            }
        } else if amount > 0 {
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
        self.interrupt_active_spell(id);
        if let Some(m) = self.mob_mut(id) {
            m.combat.stun.start(duration);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let mut packet: Stun_Struct = pod::zeroed();
            packet.duration = duration as u32;
            c.queue(OP_Stun, pod::bytes(&packet).to_vec());
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
    }

    fn change_spell_mana(&mut self, id: u16, delta: i64) {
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
        let due: Vec<(u16, u32)> = self
            .entity
            .npcs
            .values_mut()
            .filter(|n| !n.p_depop)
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

    pub(crate) async fn process_spell_ticks(&mut self) {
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
                    // DoBuffTic SE_Charm: no caster or a failed charisma check breaks the charm
                    if effect == crate::pet_kinds::SE_CHARM {
                        let holds =
                            caster.is_some() && self.charm_tick_passes(id, buff.caster, &entry);
                        if !holds {
                            self.buff_fade_charm(id);
                            // the NPC is wiped from every hate list too (a hit-point-less charm break)
                            if self.entity.npcs.contains_key(&id) {
                                self.remove_from_hate_lists(id);
                                if let Some(n) = self.entity.npcs.get_mut(&id) {
                                    n.combat.hate = Default::default();
                                }
                            }
                            break;
                        }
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
                    if !matches!(effect, se::CURRENT_HP | HEAL_OVER_TIME) {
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
                    // GetActDoTDamage / GetActSpellHealing for the tick
                    let amount = if amount < 0 {
                        self.act_dot_damage(buff.caster, &entry, amount)
                    } else if amount > 0 {
                        self.act_spell_healing(buff.caster, &entry, amount, id)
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
                if let Some(buffs) = self.buffs_mut(id)
                    && let Some(b) = buffs.slots.get_mut(slot).and_then(Option::as_mut)
                {
                    b.row.ticsremaining -= 1;
                    let expired = b.row.ticsremaining < 0;
                    buffs.mark_dirty();
                    if expired {
                        self.fade_spell_buff(id, slot);
                    }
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

    fn charm_spell(id: u16, max_level: i32) -> SpellData {
        let mut sp = spell(id, 22, 1, 100, true);
        sp.formula.max_value[0] = max_level;
        // a fixed duration: no resist roll, no break check
        sp.formula.no_resist = 1;
        sp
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
