//! `HostAction::Act`: the movement, damage and buff calls of `act_api.rs` (W4f).

use eq_quest_lua::ActOp;

use crate::Server;

/// `PERMANENT_BUFF_DURATION` (common/spdat.h): the tick count the buff tick never counts down
pub(crate) const PERMANENT_BUFF_DURATION: i32 = -1000;
/// `EQ::skills::SkillEagleStrike`
const SKILL_EAGLE_STRIKE: i32 = 23;

impl Server {
    pub(crate) async fn quest_act(&mut self, id: u16, op: ActOp) {
        match op {
            ActOp::MoveZone {
                zone,
                instance,
                pos,
                scope,
            } => self.quest_move_zone(id, &zone, instance, pos, scope).await,
            ActOp::DamageHateList {
                damage,
                distance,
                filter,
                percent,
            } => {
                self.quest_damage_hate_list(id, damage, distance, filter, percent)
                    .await
            }
            ActOp::ScaleAggro { other, double } => {
                let other = other as u16;
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && n.combat.hate.contains(other)
                {
                    let h = n.combat.hate.hate_of(other);
                    // Mob::HalveAggro / DoubleAggro: HateList::SetHateAmountOnEnt only touches an entry
                    let new = if double {
                        if h != 0 { h * 2 } else { 1 }
                    } else if h > 1 {
                        h / 2
                    } else {
                        1
                    };
                    n.combat.hate.set_hate(other, new);
                }
            }
            ActOp::Stun(duration) => self.stun_mob(id, duration),
            ActOp::InterruptSpell(spell) => {
                self.interrupt_spell_as(id, u16::try_from(spell).unwrap_or(0))
            }
            // Mob::SendTo: the map's best z (Map:FixPathingZOnSendTo), a flier where it is put
            ActOp::SendTo { pos, .. } => {
                let p = eq_map::Vec3::new(pos[0], pos[1], pos[2]);
                let Some(z) = self.zone.as_ref() else { return };
                let (map, water) = (z.spawns.map.as_ref(), z.spawns.water.as_ref());
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    crate::movement::send_to(map, water, &self.rules, n, p);
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    let z = crate::movement::send_to_z(map, water, &self.rules, p);
                    c.position = [pos[0], pos[1], z, c.position[3]];
                }
            }
            ActOp::ApplySpellBuff { spell, duration } => {
                let Some(entry) = u16::try_from(spell)
                    .ok()
                    .and_then(|s| self.spells.get(s).cloned())
                else {
                    return;
                };
                if entry.formula.buff_duration == 0 {
                    return;
                }
                self.spell_on_target(id, id, entry.id).await;
                if duration != 0 {
                    // SpellOnTarget(.., duration): the buff lands with all its effects, then keeps the set time
                    let d = if duration <= -1 {
                        PERMANENT_BUFF_DURATION
                    } else {
                        duration
                    };
                    let mut set = false;
                    if let Some(b) = self.buffs_mut(id) {
                        for b in b.slots.iter_mut().flatten() {
                            if b.row.spell_id == entry.id && b.row.ticsremaining != d {
                                b.row.ticsremaining = d;
                                set = true;
                            }
                        }
                    }
                    // SpellOnTarget(.., duration) lands the buff once with its duration: the buff list goes out again only when
                    // the set duration is not the one the spell gave it
                    if set {
                        self.send_buffs_to_own_client(id);
                    }
                }
            }
            // Mob::SetBuffDuration
            ActOp::SetBuffDuration {
                spell,
                duration,
                level,
            } => {
                let d = match duration {
                    0 => 0,
                    d if d < -1 => PERMANENT_BUFF_DURATION,
                    d => d,
                };
                let mut refresh = Vec::new();
                if let Some(b) = self.buffs_mut(id) {
                    for buff in b.slots.iter_mut().flatten() {
                        if spell == -1 || i32::from(buff.row.spell_id) == spell {
                            refresh.push(buff.row.spell_id);
                        }
                    }
                }
                // `SpellOnTarget(spell, this, .., level_override = level, duration_override = duration)` of each buff:
                // the spell lands on the mob again, at the level given (when one is), and the duration is set
                for s in refresh {
                    if level > 0 {
                        self.reland_buff_at_level(id, s, level.min(255) as u8).await;
                    } else if d == 0 {
                        self.spell_on_target(id, id, s).await;
                    }
                    if d != 0
                        && let Some(b) = self.buffs_mut(id)
                    {
                        for buff in b.slots.iter_mut().flatten() {
                            if buff.row.spell_id == s {
                                buff.row.ticsremaining = d;
                            }
                        }
                    }
                }
                self.send_buffs_to_own_client(id);
            }
            ActOp::Attack {
                target,
                hand,
                from_riposte,
                from_spell,
                opts,
            } => {
                // the options table of `Mob:Attack` is the `ExtraAttackOptions` of the swing
                let saved = opts.map(|o| {
                    std::mem::replace(
                        &mut self.attack_ctx,
                        crate::special_attacks::AttackCtx {
                            damage_percent: o.damage_percent,
                            damage_flat: o.damage_flat,
                            armor_pen_percent: o.armor_pen_percent,
                            armor_pen_flat: o.armor_pen_flat,
                            hate_percent: o.hate_percent,
                            hate_flat: o.hate_flat,
                            ..Default::default()
                        },
                    )
                });
                // `IsFromSpell` lets a casting player swing (attack.cpp:1578)
                let was = self
                    .entity
                    .clients
                    .get_mut(&id)
                    .map(|c| std::mem::replace(&mut c.combat.attack_from_spell, from_spell));
                self.melee_swing_ex(id, target as u16, hand, from_riposte)
                    .await;
                if let (Some(was), Some(c)) = (was, self.entity.clients.get_mut(&id)) {
                    c.combat.attack_from_spell = was;
                }
                if let Some(s) = saved {
                    self.attack_ctx = s;
                }
            }
            ActOp::RangedAttack { target, throwing } => {
                let target = target as u16;
                // NPC::RangedAttack; the base Mob does nothing, and a client's own `RangedAttack(Mob*, bool)` and
                // `ThrowingAttack(Mob*, bool)` are other overloads that the script's `Mob::RangedAttack(Mob*)` does not reach
                // (upstream 1d9cb5c lua_mob.cpp:227-235, mob.h:230-231, client.h:1210-1211)
                if !throwing && self.entity.npcs.contains_key(&id) {
                    self.npc_ranged_attack(id, target).await;
                }
            }
            ActOp::SpecialAttackDamage {
                target,
                skill,
                max_damage,
                min_damage,
                hate_override,
                reuse_time,
            } => {
                if let Ok(s) = usize::try_from(skill) {
                    self.do_special_attack_damage(
                        id,
                        target as u16,
                        s,
                        max_damage,
                        min_damage,
                        hate_override,
                        reuse_time,
                    )
                    .await;
                }
            }
            ActOp::AreaAttack {
                distance,
                slot,
                count,
                from_spell,
                rounds,
            } => {
                self.ae_attack(id, distance, slot, count, from_spell, rounds)
                    .await
            }
            ActOp::Knockback {
                caster,
                push_back,
                push_up,
            } => self.quest_knockback(id, caster as u16, push_back, push_up),
            ActOp::Spin => self.quest_spin(id),
            ActOp::Npc(o) => self.quest_act_npc(id, o).await,
            ActOp::AddArea { id, kind, bounds } => self.quest_add_area(id, kind, bounds),
            ActOp::RemoveArea(area) => self.quest_prox.areas.retain(|a| a.id != area),
            ActOp::ClearAreas => self.quest_prox.areas.clear(),
            ActOp::AreaTaunt { range, bonus_hate } => self.ae_taunt(id, range, bonus_hate).await,
            ActOp::AreaSpell {
                center,
                spell,
                affect_caster,
                max_targets,
                ..
            } => {
                self.quest_area_spell(id, center as u16, spell, affect_caster, max_targets)
                    .await
            }
            ActOp::MassGroupBuff {
                center,
                spell,
                affect_caster,
            } => {
                self.quest_mass_group_buff(id, center as u16, spell, affect_caster)
                    .await
            }
            ActOp::Mesmerize => {
                // Mob::Mesmerize: mezzed (until the buffs are summed again), the cast breaks, the path stops
                if let Some(b) = self.buffs_mut(id) {
                    b.mezzed = true;
                }
                self.interrupt_active_spell(id);
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    crate::movement::stop_navigation(n);
                }
            }
            ActOp::SetSeeInvisible { level, undead } => {
                if let Some(m) = self.entity.mob_mut(id) {
                    if undead {
                        m.see_invis_undead = level;
                    } else {
                        m.see_invis = level;
                    }
                }
            }
        }
    }

    /// `EntityList::AESpell` for a script (`is_scripted`): the spell lands, as an area spell, on the mobs around
    /// `center` whatever its own target type. Shortcut: `resist_adjust` is not applied (the spell's own resist
    /// check runs), the targets are those `spell_target_list` finds for an area spell of this spell's data.
    async fn quest_area_spell(
        &mut self,
        caster: u16,
        center: u16,
        spell: u32,
        affect_caster: bool,
        max_targets: i32,
    ) {
        let Some(entry) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            return;
        };
        let mut entry = (*entry).clone();
        entry.formula.target_type = crate::spell_targets::st::AE_TARGET;
        let mut targets = self.spell_target_list(caster, center, &entry);
        if !affect_caster {
            targets.retain(|&t| t != caster);
        }
        self.note_distance_mods(caster, center, &entry, &targets);
        if max_targets > 0 {
            targets.truncate(max_targets as usize);
        }
        for t in targets {
            self.spell_on_target(caster, t, entry.id).await;
        }
    }

    /// `EntityList::MassGroupBuff`: the clients and the pets of clients within the spell's area range of `center`
    /// (the center itself is skipped, the caster only with `affect_caster`) get a beneficial spell
    async fn quest_mass_group_buff(
        &mut self,
        caster: u16,
        center: u16,
        spell: u32,
        affect_caster: bool,
    ) {
        let Some(entry) = u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            return;
        };
        if entry.formula.detrimental {
            return;
        }
        // Mob::GetAOERange: the area range, else the range, else 10
        let mut range = entry.aoe_range;
        if range == 0.0 {
            range = entry.range;
        }
        if range == 0.0 {
            range = 10.0;
        }
        let Some(mid) = self.combat_body(center) else {
            return;
        };
        let mut ids: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.entity.npcs.iter().filter_map(|(id, n)| {
                n.pet
                    .as_ref()
                    .is_some_and(|p| self.entity.clients.contains_key(&p.owner))
                    .then_some(id)
            }))
            .copied()
            .filter(|&m| m != center && (affect_caster || m != caster))
            .filter(|&m| {
                self.combat_body(m).is_some_and(|b| {
                    (0..3).map(|k| (mid.pos[k] - b.pos[k]).powi(2)).sum::<f32>() <= range * range
                })
            })
            .collect();
        ids.sort_unstable();
        for t in ids {
            self.spell_on_target(caster, t, entry.id).await;
        }
    }

    /// `Mob::DoKnockback`: only a client is moved (an OP_ClientUpdate with the push as the delta, to every client);
    /// the C++ degrees are `heading / 256 * 360` (a 512 heading circle read as 256), kept
    fn quest_knockback(&mut self, id: u16, caster: u16, push_back: u32, push_up: u32) {
        use crate::client::{float_to_eq10, float_to_eq12, float_to_eq13, float_to_eq19};
        let Some(pos) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let Some(from) = self
            .entity
            .mob_mut(caster)
            .map(|m| [m.position[0], m.position[1]])
        else {
            return;
        };
        let mut look = eq_map::position::calculate_heading_angle_between_positions(
            from[0], from[1], pos[0], pos[1],
        ) / 256.0
            * 360.0;
        if look > 360.0 {
            look -= 360.0;
        }
        let rad = f64::from(look).to_radians();
        let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct = crate::pod::zeroed();
        u.spawn_id = id;
        u.set_x_pos(float_to_eq19(pos[0]));
        u.set_y_pos(float_to_eq19(pos[1]));
        u.set_z_pos(float_to_eq19(pos[2]));
        u.set_delta_x(float_to_eq13((f64::from(push_back) * rad.sin()) as f32));
        u.set_delta_y(float_to_eq13((f64::from(push_back) * rad.cos()) as f32));
        u.set_delta_z(float_to_eq13(push_up as f32));
        u.set_heading(float_to_eq12(pos[3]));
        u.set_animation(0);
        u.set_delta_heading(float_to_eq10(0.0));
        let bytes = crate::pod::to_vec(&u);
        self.entity
            .queue_clients(None, false, eq_rof2::ops::OP_ClientUpdate, &bytes);
    }

    /// `Mob::Spin`: a client gets the fixed OP_Action; an NPC turns 5 (a corpse or a client that is not AI
    /// controlled is only resent where it stands)
    fn quest_spin(&mut self, id: u16) {
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let mut b = vec![0u8; core::mem::size_of::<eq_rof2::structs::emu::Action_Struct>()];
            let head = [
                0x0B, 0x0A, 0x0B, 0x0A, 0xE7, 0x00, 0x4D, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xD4,
                0x43,
            ];
            let n = head.len().min(b.len());
            b[..n].copy_from_slice(&head[..n]);
            c.queue_connected(eq_rof2::ops::OP_Action, b);
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            let h = n.position[3] + 5.0;
            let p = n.position;
            crate::movement::teleport(n, p[0], p[1], p[2], h);
        }
    }

    /// `Client::MoveZone*`: the client, its group or its raid (those in this zone) go to the zone or instance
    async fn quest_move_zone(
        &mut self,
        id: u16,
        zone: &str,
        instance: u32,
        pos: [f32; 4],
        scope: u8,
    ) {
        let mut who = vec![id];
        let others = match scope {
            1 => self
                .group_id_of_client(id)
                .map(|g| self.group_zone_clients(g)),
            2 => self.raid_of_client(id).map(|r| self.raid_zone_clients(r)),
            _ => None,
        };
        if let Some(o) = others {
            who = o
                .into_iter()
                .filter(|c| self.entity.clients.contains_key(c))
                .collect();
        }
        let mode = if pos.iter().any(|v| *v != 0.0) {
            crate::client::ZoneMode::ZoneSolicited
        } else {
            crate::client::ZoneMode::ZoneToSafeCoords
        };
        for c in who {
            let (zone_id, instance_id) = if instance != 0 {
                let Some(cid) = self.entity.clients.get(&c).map(|c| c.character_id) else {
                    continue;
                };
                let inst = instance as u16;
                if !self.db.check_instance_by_char_id(inst, cid).await {
                    self.db.add_client_to_instance(inst, cid).await;
                }
                (self.db.get_instance_zone_id(inst).await, instance)
            } else {
                // ZoneID(short_name)
                let z = self
                    .store
                    .zones
                    .iter()
                    .find(|z| z.short_name.eq_ignore_ascii_case(zone))
                    .map_or(0, |z| z.zoneidnumber as u32);
                (z, 0)
            };
            if zone_id == 0 {
                continue;
            }
            self.move_pc_mode(c, zone_id, instance_id, pos, mode);
            if let Some(cl) = self.entity.clients.get_mut(&c) {
                cl.zonesummon_ignorerestrictions = 3;
            }
        }
    }

    /// `HateList::DamageHateList`: every mob on the NPC's hate list (kind and distance filtered) is hit
    async fn quest_damage_hate_list(
        &mut self,
        id: u16,
        damage: i64,
        distance: u32,
        filter: u8,
        percent: bool,
    ) {
        if damage <= 0 {
            return;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let me = n.position;
        let list: Vec<u16> = n.combat.hate.ids().collect();
        let d = f64::from(distance);
        for t in list {
            let Some(p) = self.entity.mob_ref(t).map(|m| m.position) else {
                continue;
            };
            let is_client = self.entity.clients.contains_key(&t);
            // `Bot::IsNPC` is false upstream: the NPC filter leaves bots out, the bot filter takes only them
            let is_bot = self.entity.npcs.get(&t).is_some_and(|n| n.bot.is_some());
            if (distance != 0 && f64::from((p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2)) > d * d)
                || (filter == 1 && !is_client)
                || (filter == 2 && (is_client || is_bot))
                || (filter == 3 && !is_bot)
            {
                continue;
            }
            let amount = if percent {
                self.mob_hp(t)
                    .map_or(0, |(_, max)| (max / 100) * damage.clamp(1, 100))
            } else {
                damage
            };
            Box::pin(self.quest_damage(id, t, amount, 0xFFFF, SKILL_EAGLE_STRIKE)).await;
        }
    }
}

impl Server {
    /// `SpellOnTarget(spell, mob, .., level_override)` on the mob itself: the spell lands again with its caster level set
    async fn reland_buff_at_level(&mut self, id: u16, spell: u16, level: u8) {
        let Some(entry) = self.spells.get(spell).cloned() else {
            return;
        };
        let Some(mut m) = self.spell_mob_for(id, &entry) else {
            return;
        };
        m.level = level;
        self.land_spell(id, id, &m, &entry).await;
    }

    /// `parse->EventMob(event, mob, init, ...)`: a client's player script or an NPC's script
    pub(crate) fn quest_event_mob(
        &mut self,
        event: crate::quest::Event,
        mob: u16,
        init: u16,
        data: &str,
    ) {
        let init = self.mob_entref(init);
        if self.entity.clients.contains_key(&mob) {
            self.quest_event_player_ex(event, mob, data, 0, None, init);
        } else if self.entity.npcs.contains_key(&mob) {
            self.quest_event_npc(event, mob, init, data, 0, &[]);
        }
    }

    /// EVENT_SPELL_BLOCKED of `Mob::AddBuff`: "blocking spell, spell", for the caster's script (the target is the
    /// initiator) and, when they differ, the target's script (the caster is the initiator)
    pub(crate) fn quest_spell_blocked(
        &mut self,
        target: u16,
        caster: u16,
        blocking: u16,
        spell: u16,
    ) {
        if !self
            .quests
            .as_ref()
            .is_some_and(|q| q.event_mentioned("event_spell_blocked"))
        {
            return;
        }
        let data = format!("{blocking} {spell}");
        self.quest_event_mob(crate::quest::Event::SpellBlocked, caster, target, &data);
        if caster != target {
            self.quest_event_mob(crate::quest::Event::SpellBlocked, target, caster, &data);
        }
    }

    /// EVENT_CAST_BEGIN of `Mob::CastSpell` ("spell, caster, caster level, target"; the target mob as the
    /// extra): a script of a client that answers non-zero cancels the cast, and a discipline's timer is cleared on the
    /// client where any other spell gets its spell bar back (spells.cpp:255-263); an NPC's script gets the event and its
    /// answer is ignored. Raised for a client's gem, item and AA casts and an NPC's script cast. Shortcut: not for an
    /// NPC's AI casts.
    pub(crate) fn cast_begin_cancels(&mut self, caster: u16, target: u16, spell: u16) -> bool {
        let is_client = self.entity.clients.contains_key(&caster);
        if !(is_client || self.entity.npcs.contains_key(&caster))
            || !self
                .quests
                .as_ref()
                .is_some_and(|q| q.event_mentioned("cast_begin"))
        {
            return false;
        }
        // GetCasterLevel(spell_id): the level and the casting level bonuses, at least 1
        let level = self
            .spell_mob(caster)
            .map_or(1, |m| m.caster_level().max(1));
        let data = format!("{spell} {caster} {level} {target}");
        // one extra, null when the id names no mob (`args = { spell_target }`, spells.cpp:247; a script sees an invalid Mob)
        let t = self
            .mob_entref(target)
            .unwrap_or_else(eq_quest_lua::EntRef::null);
        if !is_client {
            self.quest_event_npc(crate::quest::Event::CastBegin, caster, None, &data, 0, &[t]);
            return false;
        }
        let t = Some(t);
        if self.quest_event_player_ex(crate::quest::Event::CastBegin, caster, &data, 0, None, t)
            == 0
        {
            return false;
        }
        let discipline = self
            .spells
            .get(spell)
            .filter(|s| crate::quest_spell_preds::is_discipline_spell(s))
            .map(|s| s.extra.ints.endur_timer_index as u32);
        match discipline {
            Some(timer) => self.send_discipline_timer(caster, timer, 0),
            None => self.send_spell_bar_enable(caster, i32::from(spell)),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use eq_quest_lua::ActOp;

    use crate::spell_effects::tests::zone_fixture;

    /// `Mob::InterruptSpell(spellid)`: the cast stops; a bard song named by the script gives "Your song ends
    /// abruptly." and its spell bar, an unknown id the cast's own message.
    #[tokio::test]
    async fn a_script_interrupt_goes_by_the_spell_it_names() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        let mut song = crate::spell_effects::tests::spell(4200, 0, 0, 0, false);
        song.formula.classes = [255; 16];
        song.formula.classes[7] = 1;
        s.spells.insert_for_test(song);
        let plain = std::sync::Arc::new(crate::spell_effects::tests::spell(4201, 0, 0, 0, false));
        let interrupt = |s: &mut crate::Server, spell: u16| -> Vec<u32> {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.outbox.clear();
            c.casting.active = Some(crate::spells::Cast::npc(plain.clone(), client, 3000, 0, 0));
            s.interrupt_spell_as(client, spell);
            let c = s.entity.clients.get_mut(&client).unwrap();
            assert!(c.casting.active.is_none());
            c.outbox
                .iter()
                .filter(|(o, b)| *o == eq_rof2::ops::OP_InterruptCast && b.len() == 8)
                .map(|(_, b)| u32::from_le_bytes(b[4..8].try_into().unwrap()))
                .collect()
        };
        assert_eq!(interrupt(&mut s, 4200), [12686]);
        assert_eq!(interrupt(&mut s, 0), [439]);
    }

    /// `Mob:Attack(other, hand, from_riposte, .., options)`: the swing runs with the options table as its
    /// `ExtraAttackOptions` and the attack context is back to the default afterwards.
    #[tokio::test]
    async fn a_script_attack_runs_with_its_options_and_restores_the_context() {
        let (mut s, c, n) = zone_fixture();
        s.quest_act(
            n,
            ActOp::Attack {
                target: u32::from(c),
                hand: 13,
                from_riposte: false,
                from_spell: false,
                opts: Some(eq_quest_lua::AttackOptions {
                    damage_percent: 2.0,
                    hate_percent: 3.0,
                    hate_flat: 7,
                    ..Default::default()
                }),
            },
        )
        .await;
        assert_eq!(
            s.attack_ctx,
            crate::special_attacks::AttackCtx::default(),
            "the options of the call do not outlive it"
        );
        // a plain swing leaves the context as it was too
        s.quest_act(
            c,
            ActOp::Attack {
                target: u32::from(n),
                hand: 13,
                from_riposte: false,
                from_spell: false,
                opts: None,
            },
        )
        .await;
        assert_eq!(s.attack_ctx, crate::special_attacks::AttackCtx::default());
    }

    #[tokio::test]
    async fn hate_list_damage_aggro_scaling_send_to_and_move_zone() {
        let (mut s, c, n) = zone_fixture();
        s.entity
            .npcs
            .get_mut(&n)
            .unwrap()
            .combat
            .hate
            .add(c, 100, 0);
        let hp = s.mob_hp(c).unwrap().0;
        // a hit on the list (clients only, then NPCs only: the latter hits nobody)
        let dmg = |filter| ActOp::DamageHateList {
            damage: 5,
            distance: 0,
            filter,
            percent: false,
        };
        s.quest_act(n, dmg(2)).await;
        assert_eq!(s.mob_hp(c).unwrap().0, hp);
        s.quest_act(n, dmg(1)).await;
        assert_eq!(s.mob_hp(c).unwrap().0, hp - 5);
        // HalveAggro / DoubleAggro
        s.quest_act(
            n,
            ActOp::ScaleAggro {
                other: u32::from(c),
                double: false,
            },
        )
        .await;
        assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(c), 50);
        s.quest_act(
            n,
            ActOp::ScaleAggro {
                other: u32::from(c),
                double: true,
            },
        )
        .await;
        assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(c), 100);
        // SendTo
        s.quest_act(
            n,
            ActOp::SendTo {
                pos: [7.0, 8.0, 9.0],
                fix_z: false,
            },
        )
        .await;
        assert_eq!(s.entity.npcs[&n].position[..2], [7.0, 8.0]);
        // MoveZone: the zone by short name, safe coordinates when no point is given
        s.quest_act(
            c,
            ActOp::MoveZone {
                zone: "qeynos2".into(),
                instance: 0,
                pos: [0.0; 4],
                scope: 0,
            },
        )
        .await;
        let cl = &s.entity.clients[&c];
        assert_eq!(cl.zonesummon_id, 2);
        assert!(matches!(
            cl.zone_mode,
            crate::client::ZoneMode::ZoneToSafeCoords
        ));
        s.quest_act(
            c,
            ActOp::MoveZone {
                zone: "qeynos2".into(),
                instance: 0,
                pos: [1.0, 2.0, 3.0, 0.0],
                scope: 0,
            },
        )
        .await;
        assert!(matches!(
            s.entity.clients[&c].zone_mode,
            crate::client::ZoneMode::ZoneSolicited
        ));
    }

    /// the events W4f raises: AA loss, feign death (a script keeps the aggro), use skill, cast begin (a
    /// script cancels the cast)
    #[tokio::test]
    async fn aa_loss_feign_death_use_skill_and_cast_begin_reach_the_scripts() {
        use std::sync::Arc;

        use crate::client::{Client, ClientState, ConnState};
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Hero".to_vec();
        let cid = s.entity.add_client(c);
        let nid = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let dir = std::env::temp_dir().join(format!("zz_w4f_events_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_aa_loss(e) e.self:SetEntityVariable('aaloss', tostring(e.aa_lost)) end
             function event_feign_death(e) e.self:SetEntityVariable('feign', 'p') return 0 end
             function event_use_skill(e) e.self:SetEntityVariable('skill', e.skill_id .. ':' .. e.skill_level) end
             function event_cast_begin(e) e.self:SetEntityVariable('begin', tostring(e.spell.valid) .. e.target_id) return 1 end
",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_feign_death(e) e.self:SetEntityVariable('feign', 'n') return 1 end
",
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
        let var = |s: &crate::Server, id: u16, k: &str| {
            s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned()
        };
        s.quest_mob_set_async(cid, "SetAAPoints", [5.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(cid, "SetAAPoints", [2.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_flush().await;
        assert_eq!(var(&s, cid, "aaloss").as_deref(), Some("3"));
        // the NPC script answers 1: the aggro stays
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .combat
            .hate
            .add(cid, 10, 0);
        s.clear_feign_aggro(cid);
        s.quest_flush().await;
        assert_eq!(var(&s, cid, "feign").as_deref(), Some("p"));
        assert_eq!(var(&s, nid, "feign").as_deref(), Some("n"));
        assert!(s.entity.npcs[&nid].combat.hate.contains(cid));
        s.check_increase_skill(cid, 1, None, 0);
        s.quest_flush().await;
        assert!(var(&s, cid, "skill").is_some_and(|v| v.starts_with("1:")));
        // a target that is a corpse by now ends it before the event (`IsCorpse()`, client.cpp:3047)
        s.entity.corpses.insert(
            4000,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(60_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: None,
            },
        );
        s.check_increase_skill(cid, 2, Some(4000), 0);
        s.quest_flush().await;
        assert!(var(&s, cid, "skill").is_some_and(|v| v.starts_with("1:")));
        // a player seen before the swing that killed it (its id is its corpse's now) still raises the event, and gets no skill-up
        let mut v = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        v.client_state = ClientState::Connected;
        v.conn_state = ConnState::ClientConnectFinished;
        let victim = s.entity.add_client(v);
        // (the attacker has room to rise and the roll cannot fail: only the target refuses)
        let (class_, level) = {
            let c = &s.entity.clients[&cid];
            (c.class_, c.level)
        };
        let max_level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
        caps.insert((class_, level, 3), 150);
        caps.insert((class_, max_level, 3), 150);
        s.entity.clients.get_mut(&cid).unwrap().pp.skills[3] = 100;
        s.rules
            .set("Character:SkillUpMinimumChancePercentage", "100");
        let seen = s.skill_target(victim);
        s.entity.clients.remove(&victim);
        s.entity.corpses.insert(
            victim,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(60_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: None,
            },
        );
        assert!(!s.check_increase_skill_target(cid, 3, &seen, 0));
        s.quest_flush().await;
        let skill = s.entity.clients[&cid].pp.skills[3];
        assert_eq!(skill, 100, "no skill-up");
        assert!(var(&s, cid, "skill").is_some_and(|v| v.starts_with("3:")));
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        assert!(s.cast_begin_cancels(cid, nid, 5));
        s.quest_flush().await;
        assert_eq!(
            var(&s, cid, "begin").as_deref(),
            Some(format!("false{nid}").as_str())
        );
        // a cancelled discipline clears its timer instead of enabling the spell bar (spells.cpp:258-262)
        let sent = |s: &mut crate::Server| {
            let c = s.entity.clients.get_mut(&cid).unwrap();
            c.outbox
                .drain(..)
                .map(|(op, b)| (op, b.to_vec()))
                .collect::<Vec<_>>()
        };
        assert!(
            sent(&mut s)
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ManaChange)
        );
        let mut disc = crate::spell_effects::tests::spell(4400, 0, 0, 0, false);
        disc.formula.mana = 0;
        disc.formula.endurance_cost = 10;
        disc.extra.ints.endur_timer_index = 7;
        s.spells.insert_for_test(disc);
        assert!(s.cast_begin_cancels(cid, nid, 4400));
        let timer = [7u32.to_le_bytes(), [0; 4], [0; 4]].concat();
        assert_eq!(sent(&mut s), [(eq_rof2::ops::OP_DisciplineTimer, timer)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// EVENT_CAST_BEGIN, EVENT_CAST and EVENT_CAST_ON of an NPC's script cast reach the NPC's script with the spell target as
    /// `e.target` (spells.cpp:247, :1781, :4025; `handle_npc_cast`); the begin event's answer cancels nothing for an NPC
    /// (`IsClient() && return_value != 0` only). The begin event sees the id the script gave, the cast event the caster for a
    /// spell that needs no target (`DoCastSpell`, :362-374), and it comes after the spell landed (cast-on first).
    #[tokio::test]
    async fn an_npcs_cast_events_reach_its_script_with_the_target() {
        let (mut s, client, nid) = crate::spell_effects::tests::zone_fixture();
        let mut aoe = crate::spell_effects::tests::spell(900, 0, 0, 0, false);
        aoe.formula.target_type = crate::spell_targets::st::AE_CLIENT_V1;
        s.spells.insert_for_test(aoe);
        let dir = std::env::temp_dir().join(format!("zz_npc_cast_begin_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "local function note(e, k) e.self:SetEntityVariable('order', e.self:GetEntityVariable('order') .. k) end
             function event_cast_begin(e) e.self:SetEntityVariable('begin', tostring(e.spell.valid) .. e.target_id .. ':' .. e.target:GetID()) note(e, 'b,') return 1 end
             function event_cast(e) e.self:SetEntityVariable('cast', e.target:GetID()) note(e, 'c,') end
             function event_cast_on(e) e.self:SetEntityVariable('on', e.target:GetID()) note(e, 'o,') end
",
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
        let var =
            |s: &crate::Server, k: &str| s.quest_prox.npc_vars.get(&(nid, k.to_string())).cloned();
        let reset = |s: &mut crate::Server| {
            for k in ["begin", "cast", "on"] {
                s.quest_prox.npc_vars.remove(&(nid, k.to_string()));
            }
            s.quest_prox
                .npc_vars
                .insert((nid, "order".to_string()), String::new());
        };
        let cast = |target: u16, cast_time: i32| eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(target),
            spell: 900,
            cast_time,
        };
        // spell 900 is an area spell around the caster (ST_AEClientV1): the begin and cast events carry the target id the script
        // gave, the cast-on event the NPC it landed on; the order is begin, cast-on, cast
        reset(&mut s);
        s.quest_do(cast(client, -1)).await;
        s.quest_flush().await;
        assert_eq!(var(&s, "begin"), Some(format!("false{client}:{client}")));
        assert_eq!(var(&s, "cast"), Some(client.to_string()), "EVENT_CAST");
        assert_eq!(var(&s, "on"), Some(nid.to_string()), "EVENT_CAST_ON");
        assert_eq!(var(&s, "order").as_deref(), Some("b,o,c,"));
        // a target id that names no mob is a null Mob for the script: its id is 0
        reset(&mut s);
        s.quest_do(cast(9999, -1)).await;
        s.quest_flush().await;
        assert_eq!(var(&s, "begin"), Some("false9999:0".to_string()));
        assert_eq!(var(&s, "cast"), Some("0".to_string()));
        // no target at all: the begin event sees 0, the cast event the caster (the spell needs no target)
        reset(&mut s);
        s.quest_do(cast(0, -1)).await;
        s.quest_flush().await;
        assert_eq!(var(&s, "begin"), Some("false0:0".to_string()));
        assert_eq!(var(&s, "cast"), Some(nid.to_string()));
        // a timed cast raises EVENT_CAST when it finishes, with the target id it was given
        reset(&mut s);
        s.quest_do(cast(client, 500)).await;
        assert!(s.entity.npcs[&nid].casting.is_casting());
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(2000));
        s.process_npc_spells().await;
        s.quest_flush().await;
        assert!(!s.entity.npcs[&nid].casting.is_casting(), "it finished");
        assert_eq!(var(&s, "cast"), Some(client.to_string()), "a timed cast");
        assert_eq!(var(&s, "order").as_deref(), Some("b,o,c,"));
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_BeginCast),
            "the NPC's answer does not cancel: the cast began"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A script's `SpellFinished` (and a proc, a trigger, `#castspell`) is not a cast: it never raises EVENT_CAST
    /// (`CastedSpellFinished` does, spells.cpp:1781; `SpellFinished` has no such call). So a script that calls it from `event_cast`
    /// does not call itself again, which used to go on without end.
    #[tokio::test]
    async fn a_script_spell_finished_inside_event_cast_does_not_raise_it_again() {
        let (mut s, client, nid) = crate::spell_effects::tests::zone_fixture();
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(900, 0, 0, 0, false));
        let dir = std::env::temp_dir().join(format!("zz_cast_loop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_cast(e)
               local n = (tonumber(e.self:GetEntityVariable('n')) or 0) + 1
               e.self:SetEntityVariable('n', tostring(n))
               if n < 4 then e.self:SpellFinished(900, e.self) end
             end
",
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
        let n = |s: &crate::Server| {
            s.quest_prox
                .npc_vars
                .get(&(nid, "n".to_string()))
                .cloned()
                .unwrap_or_default()
        };
        // a direct SpellFinished raises nothing
        let entry = s.spells.get(900).unwrap().clone();
        s.spell_finished(nid, nid, &entry).await;
        s.quest_flush().await;
        assert_eq!(n(&s), "", "SpellFinished: no EVENT_CAST");
        // a cast raises it once, and the SpellFinished its script calls raises nothing
        s.quest_do(eq_quest_lua::HostAction::CastSpell {
            caster: u32::from(nid),
            target: u32::from(client),
            spell: 900,
            cast_time: 0,
        })
        .await;
        s.quest_flush().await;
        assert_eq!(n(&s), "1", "once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A timed cast of a single target beneficial buff that did not take hold (here: a weak buff over a stronger one of the same
    /// effect) ends there like `SpellFinished` returning false (spells.cpp:2590): no EVENT_CAST.
    #[tokio::test]
    async fn a_timed_npc_buff_that_does_not_take_hold_raises_no_cast_event() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, client, nid) = crate::spell_effects::tests::zone_fixture();
        for (sid, value) in [(930, 10000), (931, 100)] {
            let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), sid);
            sp.formula.effect_id = [254; 12];
            sp.formula.effect_id[0] = 180;
            sp.formula.formula[0] = 100;
            sp.formula.base_value[0] = value;
            sp.formula.target_type = 5;
            sp.formula.good_effect = 1;
            sp.formula.detrimental = false;
            sp.formula.buff_duration_formula = 11;
            sp.formula.buff_duration = 3;
            sp.formula.cast_time = 500;
            sp.formula.classes = [1; 16];
            s.spells.insert_for_test(sp);
        }
        let dir = std::env::temp_dir().join(format!("zz_buff_hold_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_cast(e) e.self:SetEntityVariable('cast', tostring(e.spell.id)) end\n",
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
        for (spell, takes_hold) in [(930u32, true), (931, false)] {
            s.quest_prox.npc_vars.remove(&(nid, "cast".to_string()));
            s.quest_do(eq_quest_lua::HostAction::CastSpell {
                caster: u32::from(nid),
                target: u32::from(client),
                spell,
                cast_time: -1,
            })
            .await;
            assert!(s.entity.npcs[&nid].casting.is_casting(), "{spell}");
            crate::timer::set_for_test(crate::timer::current_time().wrapping_add(2000));
            s.process_npc_spells().await;
            s.quest_flush().await;
            let held = s.entity.clients[&client]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| u32::from(b.row.spell_id) == spell);
            assert_eq!(held, takes_hold, "the buff {spell}");
            assert_eq!(
                s.quest_prox
                    .npc_vars
                    .contains_key(&(nid, "cast".to_string())),
                takes_hold,
                "EVENT_CAST of {spell}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `Spin`, `DoKnockback`, `Mesmerize`, `Attack` and `AreaAttack` of a script reach the engines
    #[tokio::test]
    async fn spin_knockback_mesmerize_and_the_attack_calls_of_a_script() {
        use std::sync::Arc;

        use crate::client::{Client, ClientState, ConnState};
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Hero".to_vec();
        let cid = s.entity.add_client(c);
        // (an NPC with hit points: the script's Attack and DoSpecialAttackDamage kill one at 0)
        let t = NpcType {
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let nid = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 4.0, 0.0, 0.0], None));
        let dir = std::env::temp_dir().join(format!("zz_w4g_combat_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e)
               local n = eq.get_entity_list():GetNPCByID(tonumber(e.message))
               e.self:Spin()
               e.self:DoKnockback(n, 10, 2)
               n:Mesmerize()
               n:Spin()
               e.self:SetEntityVariable('attack', tostring(e.self:Attack(n)) .. tostring(e.self:Attack(e.self)))
               e.self:AreaAttack(50)
               e.self:DoSpecialAttackDamage(n, 8, 10)
               e.self:RangedAttack(n)
               e.self:ThrowingAttack(n)
             end",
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
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.quest_event_player(crate::quest::Event::Say, cid, &nid.to_string());
        s.quest_flush().await;
        let sent = |s: &crate::Server, op| {
            s.entity.clients[&cid]
                .outbox
                .iter()
                .filter(|(o, _)| *o == op)
                .count()
        };
        assert_eq!(sent(&s, eq_rof2::ops::OP_Action), 1, "Spin");
        assert_eq!(sent(&s, eq_rof2::ops::OP_ClientUpdate), 1, "DoKnockback");
        assert!(s.entity.npcs[&nid].buffs.mezzed, "Mesmerize");
        // a client with no bow and nothing to throw is told nothing: its own shots are not what `Mob:RangedAttack` runs
        assert_eq!(sent(&s, eq_rof2::ops::OP_SpecialMesg), 0, "RangedAttack");
        assert_eq!(
            s.quest_prox
                .npc_vars
                .get(&(cid, "attack".to_string()))
                .map(String::as_str),
            Some("truefalse")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// EVENT_HATE_LIST, EVENT_GROUP_CHANGE and EVENT_SPELL_BLOCKED reach the scripts
    #[tokio::test]
    async fn hate_list_group_change_and_spell_blocked_events() {
        use std::sync::Arc;

        use crate::client::{Client, ClientState, ConnState};
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Hero".to_vec();
        let cid = s.entity.add_client(c);
        let nid = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let dir = std::env::temp_dir().join(format!("zz_w4g_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_group_change(e) e.self:SetEntityVariable('grp', e.self:GetEntityVariable('grp') .. 'g') end
             function event_spell_blocked(e) e.self:SetEntityVariable('blk', e.blocking_spell_id .. ':' .. e.cast_spell_id .. ':' .. tostring(e.blocking_spell.valid)) end",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_hate_list(e) e.self:SetEntityVariable('hate', e.self:GetEntityVariable('hate') .. (e.joined and 'J' or 'L') .. e.other:GetID() .. ';') end",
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
        let var = |s: &crate::Server, id: u16, k: &str| {
            s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned()
        };
        // the first pass only switches the recording on
        s.quest_poll_state_events();
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .combat
            .hate
            .add(cid, 5, 0);
        s.quest_poll_state_events();
        s.quest_flush().await;
        assert_eq!(var(&s, nid, "hate"), Some(format!("J{cid};")));
        s.entity.npcs.get_mut(&nid).unwrap().combat.hate.remove(cid);
        s.quest_poll_state_events();
        s.quest_flush().await;
        assert_eq!(var(&s, nid, "hate"), Some(format!("J{cid};L{cid};")));
        // a group: the event comes once, and again when it goes
        let mut g = crate::groups::Group::new(5, "Hero".into());
        g.add_member("Hero".into(), 101, false);
        s.groups.groups.insert(5, g);
        s.quest_poll_state_events();
        s.quest_poll_state_events();
        s.quest_flush().await;
        assert_eq!(var(&s, cid, "grp").as_deref(), Some("g"));
        s.groups.groups.clear();
        s.quest_poll_state_events();
        s.quest_flush().await;
        assert_eq!(var(&s, cid, "grp").as_deref(), Some("gg"));
        // a blocked buff: the caster's script hears it (the C++ passes the blocking spell as the cast spell too)
        s.quest_spell_blocked(nid, cid, 5, 9);
        s.quest_flush().await;
        assert!(var(&s, cid, "blk").is_some_and(|v| v.starts_with("5:9:")));
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// `AreaSpell` and `MassGroupBuff` land a spell on the mobs around the center; `AreaTaunt` and the
    /// `EntityList` forms are bound
    #[tokio::test]
    async fn area_spell_mass_group_buff_and_area_taunt_calls() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, caster, npc) = zone_fixture();
        // a heal of 5 with a 50 unit area
        let mut heal = spell(960, 0, 5, 0, false);
        heal.aoe_range = 50.0;
        s.spells.insert_for_test(heal);
        s.entity.clients.get_mut(&caster).unwrap().max_hp = 100;
        let hp = |s: &crate::Server| s.entity.clients[&caster].current_hp;
        let before = hp(&s);
        // the caster is not hit when affect_caster is false
        s.quest_act(
            caster,
            ActOp::AreaSpell {
                center: u32::from(caster),
                spell: 960,
                affect_caster: false,
                resist_adjust: 0,
                max_targets: 0,
            },
        )
        .await;
        assert_eq!(hp(&s), before);
        s.quest_act(
            caster,
            ActOp::AreaSpell {
                center: u32::from(caster),
                spell: 960,
                affect_caster: true,
                resist_adjust: 0,
                max_targets: 0,
            },
        )
        .await;
        assert!(
            hp(&s) > before,
            "the caster is healed by its own area spell"
        );
        // MassGroupBuff skips the center
        let before = hp(&s);
        s.quest_act(
            caster,
            ActOp::MassGroupBuff {
                center: u32::from(caster),
                spell: 960,
                affect_caster: true,
            },
        )
        .await;
        assert_eq!(hp(&s), before, "the center is skipped");
        s.quest_act(
            caster,
            ActOp::MassGroupBuff {
                center: u32::from(npc),
                spell: 960,
                affect_caster: true,
            },
        )
        .await;
        assert!(hp(&s) > before, "a client in range of the center is buffed");
        // the Lua forms are bound (an unknown spell lands nothing)
        let dir = std::env::temp_dir().join(format!("zz_w4g_area_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e)
               local n = eq.get_entity_list():GetNPCByID(tonumber(e.message))
               e.self:AreaTaunt(30, 5)
               e.self:AreaSpell(n, 60000)
               e.self:MassGroupBuff(n, 60000, true)
               local l = eq.get_entity_list()
               l:AreaTaunt(e.self)
               l:AreaAttack(e.self, 10)
               l:AreaSpell(e.self, n, 60000)
               l:MassGroupBuff(e.self, n, 60000)
               e.self:SetEntityVariable('done', '1')
             end",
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
        s.quest_event_player(crate::quest::Event::Say, caster, &npc.to_string());
        s.quest_flush().await;
        assert_eq!(
            s.quest_prox
                .npc_vars
                .get(&(caster, "done".to_string()))
                .map(String::as_str),
            Some("1")
        );
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
