use super::*;

impl Server {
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
    pub(super) async fn burn_effect(&mut self, caster: u16, target: u16, entry: &SpellData) {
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
    pub(super) fn click_level_override(&self, caster: u16, target: u16) -> Option<i32> {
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
                if !self.has_spell_mob(id) {
                    break;
                }
                // Mob::DoBuffTic: EVENT_SPELL_EFFECT_BUFF_TIC_CLIENT / _NPC / _BOT; a non-zero return skips
                // this tic's effects (the buff still counts down)
                let event = if self.entity.clients.contains_key(&id) {
                    crate::quest::Event::SpellEffectBuffTicClient
                } else if self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some()) {
                    crate::quest::Event::SpellEffectBuffTicBot
                } else {
                    crate::quest::Event::SpellEffectBuffTicNpc
                };
                let listens = self.quest_spell_has_sub(entry.id, event);
                // the two snapshots cost a bonus pass each: only for a buff whose quest event or effects read them
                let reads = listens
                    || entry.formula.effect_id.iter().any(|&e| {
                        matches!(
                            e,
                            crate::pet_kinds::SE_CHARM
                                | ROOT
                                | 23
                                | se::CURRENT_HP
                                | HEAL_OVER_TIME
                                | 192
                                | 334
                        )
                    });
                // boxed: they live across the tick's damage, and this future is made on every pass
                let mut target = reads.then(|| self.spell_mob(id)).flatten().map(Box::new);
                // `caster->CombatRange(this)` of ResistSpell's CastingFromRangeImmunity test
                let mut caster = reads
                    .then(|| self.buff_caster_mob(buff.caster))
                    .flatten()
                    .map(|mut m| {
                        m.in_combat_range = self.in_combat_range_of(buff.caster, id);
                        Box::new(m)
                    });
                let skip = listens && {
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
                    if let Some((chance, options)) = check
                        && let Some(target) = target.as_deref_mut()
                    {
                        let chance = self.rules.i(chance);
                        let random = self.zone.as_mut().unwrap().spawns.random.as_mut();
                        // `ResistSpell` runs only when the roll succeeds: its foci use up a charge and draw dice
                        if FormulaRandom(random).roll(chance) {
                            let owner = self.tic_resist_inputs(
                                id,
                                buff.caster,
                                &entry,
                                target,
                                caster.as_deref_mut(),
                            );
                            let mut rng =
                                FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
                            let resist = self.rules.f().resist_spell(
                                target,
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
                    let Some(target) = target.as_deref() else {
                        continue;
                    };
                    // DoBuffTic passes no caster for a heal over time or a hate tic (spell_effects.cpp:3968, 4009)
                    let tic_caster = caster
                        .as_deref()
                        .filter(|_| !matches!(effect, HEAL_OVER_TIME | 192));
                    let amount = self.rules.f().calc_spell_effect_value(
                        target,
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
                    if !self.has_spell_mob(id) {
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
