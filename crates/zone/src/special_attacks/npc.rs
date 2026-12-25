use super::*;

impl Server {
    // ---------------------------------------------------------------------------------------
    // NPC special abilities (mob_ai.cpp)
    // ---------------------------------------------------------------------------------------

    fn enrages_live_like(&self, id: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&id) else {
            return false;
        };
        let pet = n.pet.as_ref();
        let pet = pet.filter(|p| p.pet_type != crate::pets::pet_type::CHARMED);
        pet.is_some_and(|p| self.is_of_client_bot(p.owner))
            || n.swarm
                .as_ref()
                .is_some_and(|s| self.is_of_client_bot(s.owner))
    }

    /// `Mob::StartEnrage`
    fn start_enrage(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.combat.enraged {
            return;
        }
        // what `npc_mob` puts in `special`, without the rest of the `Mob` (this runs every pass)
        let (enrage, p) = crate::combat_data::ability(&n.npc_type.special_abilities, spec::ENRAGE);
        if enrage == 0 {
            return;
        }
        let ratio = if p[0] > 0 {
            p[0]
        } else {
            self.rules.i("NPC:StartEnrageValue")
        };
        if hp_ratio(n.current_hp, n.max_hp) > ratio as f32 {
            return;
        }
        // NPC:LiveLikeEnrage (mob_ai.cpp:1945): only the pet (not charmed) or the swarm pet of a
        // client or bot enrages
        if self.rules.b("NPC:LiveLikeEnrage") && !self.enrages_live_like(id) {
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // a running timer (enraged cooldown) blocks it
        if n.combat.enrage.active() {
            return;
        }
        let duration = if p[1] > 0 { p[1] } else { ENRAGED_DURATION_MS };
        n.combat.enrage.start(duration);
        n.combat.enraged = true;
        let name = n.name.clone();
        let from = Body::from(&*n);
        self.message_close_string(
            from,
            200.0,
            CHAT_NPC_ENRAGE,
            NPC_ENRAGE_START,
            &[&clean_name(&name)],
        );
    }

    /// `Mob::ProcessEnrage`
    fn process_enrage(&mut self, id: u16) {
        let Some(m) = self.fighter(id) else { return };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if !n.combat.enraged || n.combat.enrage.active() {
            return;
        }
        let cooldown = m.special_param[spec::ENRAGE][2];
        n.combat.enrage.start(if cooldown > 0 {
            cooldown
        } else {
            ENRAGED_TIMER_MS
        });
        n.combat.enraged = false;
        let name = n.name.clone();
        let from = Body::from(&*n);
        self.message_close_string(
            from,
            200.0,
            CHAT_NPC_ENRAGE,
            NPC_ENRAGE_END,
            &[&clean_name(&name)],
        );
    }

    /// `Mob::HateSummon`: true when a client was pulled (summon level 1) so the NPC stays put.
    pub(crate) fn hate_summon(&mut self, id: u16) -> bool {
        let Some(m) = self.fighter(id) else {
            return false;
        };
        let level = m.special[spec::SUMMON];
        if !matches!(level, 1 | 2) {
            return false;
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        // `if (IsCharmed()) return false;` comes first (mob.cpp:4824)
        if n.pet
            .as_ref()
            .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
        {
            return false;
        }
        if n.combat.target.is_none() {
            return false;
        }
        let p = m.special_param[spec::SUMMON];
        let ratio = if p[1] > 0 { p[1] } else { 97 };
        if hp_ratio(n.current_hp, n.max_hp) > ratio as f32 {
            return false;
        }
        let duration = if p[0] > 0 { p[0] as u32 } else { 6000 };
        // Mob::StartSpecialAbilityTimer(Summon, duration): a new timer or a restart
        match n.combat.summon.as_mut() {
            None => n.combat.summon = Some(crate::timer::Timer::new(duration)),
            Some(t) => {
                if !t.check() {
                    return false;
                }
                t.start(duration);
            }
        }
        let Some(top) = n.combat.hate.target() else {
            n.combat.target = None;
            n.try_depop_target_locked();
            return false;
        };
        // (`SetTarget` does nothing for the target the mob has already, npc.cpp:534-535)
        let changed = n.combat.target != Some(top);
        n.combat.target = Some(top);
        if changed {
            n.try_depop_target_locked();
        }
        let (name, pos) = (clean_name(&n.name), n.position);
        // the summon immunity of a client (Combat:SummonImmunitySeconds): no second pull while it runs
        let immunity = self.hooks.summon_immunity_seconds(self);
        if immunity > 0
            && let Some(c) = self.entity.clients.get_mut(&top)
        {
            if c.summon_immunity.duration() != 0 && !c.summon_immunity.check_reset(false) {
                return false;
            }
            c.summon_immunity.start(immunity.saturating_mul(1000));
        }
        let Some(tname) = self.mob_name(top) else {
            return false;
        };
        let from = self.combat_body(id);
        if let Some(from) = from {
            // the level 1 line ends in a space, the level 2 one does not (mob.cpp:4851, :4895)
            let msg = format!(
                "{} says 'You will not evade me, {}!'{}",
                String::from_utf8_lossy(&name),
                String::from_utf8_lossy(&tname),
                if level == 1 { " " } else { "" }
            );
            for c in self.entity.clients.values_mut() {
                if dist_squared((&*c).into(), from) <= 500.0 * 500.0 {
                    c.message(8, &msg);
                }
            }
        }
        if level == 1 {
            let Some(theading) = self.combat_body(top).map(|b| b.pos[3]) else {
                return false;
            };
            // new position: 5 units along from the NPC's place, facing the target's heading
            let mut np = pos;
            np[3] = theading;
            let angle = (pos[3] - theading) * 360.0 / 512.0;
            let rad = angle.to_radians();
            np[0] += 5.0 * rad.sin();
            np[1] += 5.0 * rad.cos();
            if self.entity.clients.contains_key(&top) {
                self.move_pc_mode(top, 0, 0, np, crate::client::ZoneMode::SummonPC);
            } else {
                // `set_new_guard_spot = !(IsNPC() && target_is_client_pet)`: a client's pet keeps its guard spot (a swarm pet is
                // no `IsPet()`, mob.cpp:4888-4892)
                let client_pet = self
                    .entity
                    .npcs
                    .get(&top)
                    .and_then(|t| t.pet.as_ref())
                    .filter(|p| p.pet_type != crate::pets::pet_type::SWARM)
                    .is_some_and(|p| {
                        self.entity.clients.contains_key(&p.owner)
                            || self
                                .entity
                                .npcs
                                .get(&p.owner)
                                .is_some_and(|o| o.bot.is_some())
                    });
                self.gm_move_mob(top, np);
                if !client_pet && let Some(t) = self.entity.npcs.get_mut(&top) {
                    t.save_guard_spot(np);
                }
            }
            return true;
        } else {
            // `GMMove(x, y, z)`: heading 0.01, and the guard spot is saved
            let to = self
                .combat_body(top)
                .map_or(pos, |b| [b.pos[0], b.pos[1], b.pos[2], 0.01]);
            self.gm_move_mob(id, to);
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.save_guard_spot(to);
            }
        }
        false
    }

    pub(crate) fn mob_name(&self, id: u16) -> Option<Vec<u8>> {
        self.entity
            .clients
            .get(&id)
            .map(|c| clean_name(&c.name))
            .or_else(|| self.entity.npcs.get(&id).map(|n| clean_name(&n.name)))
    }

    /// `Mob::GMMove` for an NPC (position update to everyone); clients are not moved here.
    pub(crate) fn gm_move_mob(&mut self, id: u16, to: [f32; 4]) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // `Mob::GMMove` only places and tells: a queued run goes on from here (mob.cpp:3621)
        n.position = to;
        let p = crate::zone_npcs::npc_position_update(n);
        self.entity
            .queue_clients(None, false, OP_ClientUpdate, crate::pod::bytes(&p));
    }

    /// `Mob::Flurry`
    async fn npc_flurry(&mut self, id: u16, target: u16, ctx: AttackCtx, params: [i32; 9]) {
        let pet = self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some());
        if let (Some(from), Some(n), Some(t)) = (
            self.combat_body(id),
            self.mob_name(id),
            self.mob_name(target),
        ) {
            let typ = if pet {
                CHAT_PET_FLURRY
            } else {
                CHAT_NPC_FLURRY
            };
            self.message_close_string(from, 200.0, typ, NPC_FLURRY, &[&n, &t]);
        }
        let n = if params[1] > 0 {
            params[1]
        } else {
            self.rules.i("Combat:MaxFlurryHits")
        };
        let saved = std::mem::replace(&mut self.attack_ctx, ctx);
        for _ in 0..n {
            Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
        }
        self.attack_ctx = saved;
    }

    /// `ProcessAttackRounds(target, opts, rampage)` for an NPC.
    pub(crate) async fn npc_attack_rounds(
        &mut self,
        id: u16,
        target: u16,
        ctx: AttackCtx,
        rampage: bool,
    ) {
        let saved = std::mem::replace(&mut self.attack_ctx, ctx);
        Box::pin(self.npc_main_hand_rounds(id, target, rampage)).await;
        let Some(m) = self.fighter(id) else {
            self.attack_ctx = saved;
            return;
        };
        let live = self.rules.b("Combat:UseLiveCombatRounds");
        let dual = m.get_skill(skill::DUAL_WIELD) > 0
            && self
                .entity
                .npcs
                .get(&id)
                .is_some_and(|n| crate::combat::npc_dual_wields(n, &m, live));
        if dual
            && self.rules.f().check_dual_wield(
                &m,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            )
        {
            Box::pin(self.melee_swing(id, target, eq_formulas::combat::SLOT_SECONDARY)).await;
            if m.level > 35 && self.rules.f().can_this_class_double_attack(&m) && !rampage {
                let d = self.rules.f().check_double_attack(
                    &m,
                    &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
                );
                if d {
                    Box::pin(self.melee_swing(id, target, eq_formulas::combat::SLOT_SECONDARY))
                        .await;
                    Box::pin(self.pet_double_attack_flurry(id)).await;
                }
            }
        }
        self.attack_ctx = saved;
    }

    /// `Mob::Rampage`
    async fn npc_rampage(&mut self, id: u16, params: [i32; 9]) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let (target, list) = (n.combat.target, n.combat.rampage.clone());
        let Some(from) = self.combat_body(id) else {
            return;
        };
        if let Some(name) = self.mob_name(id) {
            let pet = self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some());
            let typ = if pet {
                CHAT_PET_FLURRY
            } else {
                CHAT_NPC_RAMPAGE
            };
            self.message_close_string(from, 200.0, typ, NPC_RAMPAGE, &[&name]);
        }
        let mut targets = params[1];
        if targets == 0 {
            targets = self.rules.i("Combat:DefaultRampageTargets");
        }
        targets = targets.min(self.rules.i("Combat:MaxRampageTargets"));
        let ctx = extra_options(&params, false, Special::Rampage);
        let mut index_hit = 0;
        for &t in &list {
            if index_hit >= targets {
                break;
            }
            if Some(t) == target
                || !self.entity.clients.contains_key(&t) && !self.entity.npcs.contains_key(&t)
            {
                continue;
            }
            let Some(b) = self.combat_body(t) else {
                continue;
            };
            if self.corpse_or_gone(t) {
                // a corpse on the list: RemoveFromRampageList(m_target, true) (`IsCorpse()` only, mob_ai.cpp:2097-2099)
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.combat.rampage.retain(|&x| x != t);
                }
                continue;
            }
            let (dx, dy) = (from.pos[0] - b.pos[0], from.pos[1] - b.pos[1]);
            if dx * dx + dy * dy <= NPC_RAMPAGE_RANGE2 {
                Box::pin(self.npc_attack_rounds_ctx(id, t, ctx, true)).await;
                index_hit += 1;
            }
        }
        if self.rules.b("Combat:RampageHitsTarget") {
            if index_hit < targets
                && let Some(t) = target
            {
                Box::pin(self.npc_attack_rounds_ctx(id, t, ctx, true)).await;
            }
        } else if index_hit < targets {
            // the correct behavior: the list in reverse order, no range check
            for &t in list.iter().rev() {
                if index_hit >= targets {
                    break;
                }
                if Some(t) != target && !self.corpse_or_gone(t) {
                    Box::pin(self.npc_attack_rounds_ctx(id, t, ctx, true)).await;
                    index_hit += 1;
                }
            }
        }
    }

    async fn npc_attack_rounds_ctx(&mut self, id: u16, t: u16, ctx: AttackCtx, rampage: bool) {
        Box::pin(self.npc_attack_rounds(id, t, ctx, rampage)).await;
    }

    /// `Mob::AreaRampage` through `HateList::AreaRampage`
    pub(super) async fn npc_area_rampage(&mut self, id: u16, params: [i32; 9]) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let Some(target) = n.combat.target else {
            return;
        };
        let ids: Vec<u16> = n.combat.hate.ids().collect();
        let Some(from) = self.combat_body(id) else {
            return;
        };
        if let Some(name) = self.mob_name(id) {
            let pet = self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some());
            let typ = if pet {
                CHAT_PET_FLURRY
            } else {
                CHAT_NPC_RAMPAGE
            };
            self.message_close_string(from, 200.0, typ, AE_RAMPAGE, &[&name]);
        }
        let count = if params[1] > 0 { params[1] } else { -1 };
        let ctx = extra_options(&params, false, Special::AreaRampage);
        if ids.len() == 1 {
            // the tank is hit only when alone on the list
            Box::pin(self.npc_attack_rounds(id, target, ctx, false)).await;
            return;
        }
        let mut hit_list = Vec::new();
        for &t in &ids {
            if t != id
                && t != target
                && let Some(b) = self.combat_body(t)
                && self.ae_rampage_in_range(from, b, params[8])
            {
                hit_list.push(t);
            }
            if count != -1 && hit_list.len() as i32 > count {
                break;
            }
        }
        for t in hit_list {
            if !self.corpse_or_gone(t) {
                Box::pin(self.npc_attack_rounds(id, t, ctx, false)).await;
            }
        }
    }

    /// `CombatRange(other, 1.0, aeRampage = true, opts)`: the squared distance against the reach
    /// box scaled by `AERampageMaxDistance` percent (or the ability's `range_percent`).
    fn ae_rampage_in_range(&self, from: Body, to: Body, range_percent: i32) -> bool {
        let mut size = self.rules.r("Combat:AERampageMaxDistance");
        if range_percent > 0 {
            size = range_percent as f32;
        }
        size = if size <= 0.0 { 0.9 } else { size / 100.0 };
        let reach = crate::combat::reach_limit(from, to, self.rules.r("Combat:HitBoxMod"));
        let (dx, dy) = (from.pos[0] - to.pos[0], from.pos[1] - to.pos[1]);
        dx * dx + dy * dy <= reach * size
    }

    /// `Mob::DoMainHandAttackRounds` for an NPC.
    pub(crate) async fn npc_main_hand_rounds(&mut self, id: u16, target: u16, rampage: bool) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let atk_count = n.npc_type.combat.attack_count.max(1);
        let Some(m) = self.fighter(id) else { return };
        let live = self.rules.b("Combat:UseLiveCombatRounds");
        let doubles = self.rules.f().can_this_class_double_attack(&m);
        if live {
            Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
            if doubles
                && self.rules.f().check_double_attack(
                    &m,
                    &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
                )
            {
                Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
                Box::pin(self.pet_double_attack_flurry(id)).await;
            }
            return;
        }
        let rounds = if atk_count <= 1 || rampage {
            1
        } else {
            atk_count
        };
        for _ in 0..rounds {
            Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
        }
        let roll = self.roll_int(0, 99);
        let level = i32::from(m.level);
        let triple = m.special[spec::TRIPLE_ATTACK] != 0 || m.special[spec::QUADRUPLE_ATTACK] != 0;
        let pet = self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some());
        if (doubles || triple) && roll < level + 20 {
            Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
            if triple && !pet && roll < level {
                Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
                if m.special[spec::QUADRUPLE_ATTACK] != 0 && roll < level - 20 {
                    Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
                }
            }
        }
    }

    /// SPA 466 `PC_Pet_Flurry_Chance`: a client's pet that made a double attack (an off hand one, or the main hand of the live
    /// combat rounds) may flurry, by the chance of its own buffs.
    pub(crate) async fn pet_double_attack_flurry(&mut self, id: u16) {
        // `Mob::Flurry` hits `GetTarget()` (mob_ai.cpp:1985), in an area rampage too
        let Some(target) = self.entity.npcs.get(&id).and_then(|n| n.combat.target) else {
            return;
        };
        if self.pet_bonus_owner(id).is_none() {
            return;
        }
        let chance = self.pc_pet_flurry_chance(id);
        if chance != 0 && self.roll(chance) {
            let ctx = extra_options(&[0; 9], true, Special::None);
            Box::pin(self.npc_flurry(id, target, ctx, [0; 9])).await;
        }
    }

    /// The special attacks an NPC makes after its main hand round (once per round): flurry, then
    /// rampage, then area rampage.
    pub(crate) async fn npc_special_round(&mut self, id: u16, target: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        // three abilities of the type, as `npc_mob` reads them: no formula snapshot for them
        let ability = |a| crate::combat_data::ability(&n.npc_type.special_abilities, a);
        let (flurry, rampage, area) = (
            ability(spec::FLURRY),
            ability(spec::RAMPAGE),
            ability(spec::AREA_RAMPAGE),
        );
        let mut specialed = false;
        if flurry.0 != 0 {
            let p = flurry.1;
            let chance = if p[0] > 0 {
                p[0]
            } else {
                self.rules.i("Combat:NPCFlurryChance")
            };
            if self.roll(chance) {
                let ctx = extra_options(&p, true, Special::None);
                Box::pin(self.npc_flurry(id, target, ctx, p)).await;
                specialed = true;
            }
        }
        // a client's pet: the owner's SE_PetFlurry chance, then the pet's SE_PC_Pet_Rampage chance
        // (mob_ai.cpp `IsPet() || IsTempPet()`)
        if let Some(owner) = self.pet_bonus_owner(id) {
            let chance = self.pet_flurry_chance(owner);
            if chance != 0 && self.roll(chance) {
                let ctx = extra_options(&[0; 9], true, Special::None);
                Box::pin(self.npc_flurry(id, target, ctx, [0; 9])).await;
            }
            let (chance, dmg_mod) = self.pc_pet_rampage(id);
            if chance != 0 && self.roll(chance) {
                let mut p = [0; 9];
                p[2] = dmg_mod;
                Box::pin(self.npc_rampage(id, p)).await;
            }
        }
        if rampage.0 != 0 && !specialed {
            let p = rampage.1;
            let chance = if p[0] > 0 { p[0] } else { 20 };
            if self.roll(chance) {
                Box::pin(self.npc_rampage(id, p)).await;
                specialed = true;
            }
        }
        // SPA 465 on the pet (after Rampage, mob_ai.cpp:1262): the same chance roll, and the C++ calls `Rampage` for it (kept)
        if self.pet_bonus_owner(id).is_some() {
            let (chance, _) = self.pc_pet_ae_rampage(id);
            if chance != 0 && self.roll(chance) {
                Box::pin(self.npc_rampage(id, [0; 9])).await;
            }
        }
        if area.0 != 0 && !specialed {
            let mut p = area.1;
            // SPA 465 on a client's pet: its damage modifier counts when it is the larger
            if self.pet_bonus_owner(id).is_some() {
                p[2] = p[2].max(self.pc_pet_ae_rampage(id).1);
            }
            let chance = if p[0] > 0 { p[0] } else { 20 };
            if self.roll(chance) {
                Box::pin(self.npc_area_rampage(id, p)).await;
            }
        }
    }

    /// The `ka_time` part of `NPC::DoClassAttacks`: a Shadow Knight casts Harm Touch at its target, a Paladin
    /// below 20 percent casts Lay on Hands on itself; the knight timer then waits the spell's reuse time
    /// (4300 s), a minute at least a second, a Paladin that is healthy looks again in two seconds.
    pub(crate) async fn npc_knight_attack(&mut self, id: u16, target: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if !n.combat.knightattack.check_reset(false) {
            return;
        }
        let class = player_class(n.class_);
        if !matches!(class, class::SHADOW_KNIGHT | class::PALADIN)
            || !self.attack_allowed(id, target)
        {
            return;
        }
        let mut reuse = 1000;
        if class == class::SHADOW_KNIGHT {
            if let Some(spell) = self.spells.get(SPELL_NPC_HARM_TOUCH).cloned()
                && self.npc_knight_may_cast(id, target, &spell)
            {
                Box::pin(self.spell_finished(id, target, &spell)).await;
                reuse = crate::spells::KNIGHT_REUSE_SECONDS as u32 * 1000;
            }
        } else if self.fighter_hp_ratio(id) < 20.0 {
            if let Some(spell) = self.spells.get(crate::spells::SPELL_LAY_ON_HANDS).cloned()
                && self.npc_knight_may_cast(id, id, &spell)
            {
                Box::pin(self.spell_finished(id, id, &spell)).await;
                reuse = crate::spells::KNIGHT_REUSE_SECONDS as u32 * 1000;
            }
        } else {
            reuse = 2000;
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.knightattack = crate::timer::Timer::new(reuse);
        }
    }

    /// The refusals of `Mob::CastSpell` (spells.cpp:163-204) for a knight's cast: a cast in progress, the caster's state and
    /// requirement, the target's restriction. A refusal ends in `StopCastSpell`.
    fn npc_knight_may_cast(
        &mut self,
        id: u16,
        target: u16,
        spell: &crate::spell_data::SpellData,
    ) -> bool {
        let casting = self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.mob.casting.is_casting());
        let refused = casting
            || self.caster_state_stops(id, spell)
            || self.caster_requirement_fails(id, spell)
            || self.target_restriction_fails(id, target, spell);
        if refused {
            self.npc_stop_cast_spell(id);
        }
        !refused
    }

    /// The pet taunt of `NPC::DoClassAttacks`: a taunting pet (not a target lock one) with an owner taunts a
    /// non-undead NPC within `Pets:PetTauntRange`, and tells its owner so.
    pub(crate) async fn pet_taunt(&mut self, id: u16, target: u16) {
        let Some((owner, pet_type)) = self.entity.npcs.get(&id).and_then(|n| {
            n.pet
                .as_ref()
                .filter(|p| p.taunting)
                .map(|p| (p.owner, p.pet_type))
        }) else {
            return;
        };
        let Some(t) = self.entity.npcs.get(&target) else {
            return;
        };
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return;
        };
        let range = self.rules.i("Pets:PetTauntRange") as f32;
        // BodyType::Undead 3; PetType::TargetLock, 5
        if t.bodytype == 3
            || pet_type == crate::pets::pet_type::FAMILIAR
            || pet_type == crate::pets::pet_type::TARGET_LOCK
            || dist_squared(a, b) > range * range
        {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.message_string(crate::pets::PET_RESPONSE, 438);
        }
        self.taunt(id, target, false, 0, false, 0).await;
    }

    /// `NPC::DoClassAttacks`: the knight's touch (`npc_knight_attack`), the pet taunt (`pet_taunt`), then kick, bash, backstab,
    /// frenzy and the monk specials for an NPC of that class.
    pub(crate) async fn npc_class_attacks(&mut self, id: u16, target: u16) {
        Box::pin(self.npc_knight_attack(id, target)).await;
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // taunt_timer.Check(): the pet's taunt comes round whether or not the class attack does
        let taunt_time = n.pet_taunt.check();
        if taunt_time && self.attack_allowed(id, target) {
            self.pet_taunt(id, target).await;
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if !n.combat.classattack.check_reset(false) {
            return;
        }
        let Some(m) = self.fighter(id) else { return };
        if !self.attack_allowed(id, target) {
            return;
        }
        let haste_mod =
            self.rules
                .f()
                .haste(&m, &self.rules.formula, self.haste_owner_level(id)) as f32
                * 0.01;
        let level = i32::from(m.level);
        let min = self
            .entity
            .npcs
            .get(&id)
            .map_or(0, |n| crate::combat::npc_damage_values(n).1);
        let mut reuse = TAUNT_REUSE * 1000;
        let bash_kick = self.rules.i("Combat:NPCBashKickLevel");
        let weapon_ok = |s: &Self| s.slot_weapon_damage(id, target, None) > 0;
        match player_class(m.class) {
            class::ROGUE if level >= 10 => {
                reuse = BACKSTAB_REUSE * 1000;
                Box::pin(self.try_backstab(id, target, reuse)).await;
            }
            class::MONK => {
                let satype = if level > 29 {
                    sk::FLYING_KICK
                } else if level > 24 {
                    sk::DRAGON_PUNCH
                } else if level > 19 {
                    sk::EAGLE_STRIKE
                } else if level > 9 {
                    sk::TIGER_CLAW
                } else if level > 4 {
                    sk::ROUND_KICK
                } else {
                    sk::KICK
                };
                reuse = Box::pin(self.monk_special_attack(id, target, satype)).await * 1000;
            }
            class::WARRIOR if level >= bash_kick => {
                if self.roll(75) {
                    self.do_anim(id, ANIM_KICK);
                    let mut dmg = self.base_skill_damage_of(id, sk::KICK);
                    if !weapon_ok(self) {
                        dmg = DMG_INVULNERABLE;
                    }
                    reuse = (KICK_REUSE + 3) * 1000;
                    Box::pin(self.do_special_attack_damage(
                        id,
                        target,
                        sk::KICK,
                        dmg,
                        min,
                        -1,
                        reuse,
                    ))
                    .await;
                } else {
                    self.do_anim(id, ANIM_TAIL_RAKE);
                    let mut dmg = self.base_skill_damage_of(id, sk::BASH);
                    if !weapon_ok(self) {
                        dmg = DMG_INVULNERABLE;
                    }
                    reuse = (BASH_REUSE + 3) * 1000;
                    Box::pin(self.do_special_attack_damage(
                        id,
                        target,
                        sk::BASH,
                        dmg,
                        min,
                        -1,
                        reuse,
                    ))
                    .await;
                }
            }
            class::BERSERKER => {
                let mut rounds = 1;
                let max_dmg = self.base_skill_damage_of(id, sk::FRENZY);
                self.do_anim(id, ANIM_2H_SLASHING);
                let chance = level * 2 + m.get_skill(sk::FRENZY);
                // the case is shared with BerserkerGM, the extra rounds are not (special_attacks.cpp:1981)
                if m.class == class::BERSERKER {
                    for _ in 0..2 {
                        if self.roll_int(0, 449) < chance {
                            rounds += 1;
                        }
                    }
                }
                for _ in 0..rounds {
                    if self
                        .entity
                        .npcs
                        .get(&id)
                        .is_some_and(|n| n.combat.target.is_some())
                    {
                        Box::pin(self.do_special_attack_damage(
                            id,
                            target,
                            sk::FRENZY,
                            max_dmg,
                            min,
                            -1,
                            reuse,
                        ))
                        .await;
                    }
                }
            }
            class::RANGER | class::BEASTLORD if level >= bash_kick => {
                self.do_anim(id, ANIM_KICK);
                let mut dmg = self.base_skill_damage_of(id, sk::KICK);
                if !weapon_ok(self) {
                    dmg = DMG_INVULNERABLE;
                }
                reuse = (KICK_REUSE + 3) * 1000;
                Box::pin(self.do_special_attack_damage(id, target, sk::KICK, dmg, min, -1, reuse))
                    .await;
            }
            class::CLERIC | class::SHADOW_KNIGHT | class::PALADIN if level >= bash_kick => {
                self.do_anim(id, ANIM_TAIL_RAKE);
                let mut dmg = self.base_skill_damage_of(id, sk::BASH);
                if !weapon_ok(self) {
                    dmg = DMG_INVULNERABLE;
                }
                reuse = (BASH_REUSE + 3) * 1000;
                Box::pin(self.do_special_attack_damage(id, target, sk::BASH, dmg, min, -1, reuse))
                    .await;
            }
            _ => {}
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat
                .classattack
                .start((reuse as f32 / haste_mod.max(0.0001)) as u32);
        }
    }

    /// The per-tick upkeep of an engaged NPC: hate list ageing (`hate_list_cleanup_timer`),
    /// tether and leash, and the enrage timers.
    pub(crate) fn npc_engaged_upkeep(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // NPC::Process returns for a mezzed or stunned NPC before ProcessEnrage (npc.cpp)
        if n.combat.enraged && !(n.combat.stun.active() || n.buffs.mezzed) {
            self.process_enrage(id);
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // the hate list ageing, the tether and the leash come after `if (IsCasting()) return;` (mob_ai.cpp:973)
        if n.bot.is_none() && n.mob.casting.is_casting() {
            return;
        }
        if n.combat.hate.is_empty() {
            return;
        }
        // a runner returns before the engaged code unless it is rooted, or blind with its foe in reach
        // (mob_ai.cpp:992-1018). shortcut: the foe is the current target and its sight is not asked
        if n.ai.currently_fleeing && !n.is_rooted() && self.rules.b("Combat:EnableFearPathing") {
            let blind = n.mob.buffs.stats.more.is_blind;
            let (from, foe) = (crate::combat::Body::from(&*n), n.combat.target);
            let to = foe.and_then(|t| {
                self.entity
                    .clients
                    .get(&t)
                    .map(crate::combat::Body::from)
                    .or_else(|| self.entity.npcs.get(&t).map(crate::combat::Body::from))
            });
            let hitbox = self.rules.r("Combat:HitBoxMod");
            let blind_in_reach =
                blind && to.is_some_and(|to| crate::combat::in_range(from, to, hitbox, true));
            if !blind_in_reach {
                return;
            }
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let (tether, tether_param) =
            crate::combat_data::ability(&n.npc_type.special_abilities, spec::TETHER);
        let (leash, leash_param) =
            crate::combat_data::ability(&n.npc_type.special_abilities, spec::LEASH);
        let max_dist = self
            .zone
            .as_ref()
            .map_or(0.0, |z| z.newzone_data.npc_aggro_max_dist as f32);
        // Aggro:NPCAggroMaxDistanceEnabled off disables the hate list ageing (`hate_list_cleanup_timer`)
        let ageing = self.rules.b("Aggro:NPCAggroMaxDistanceEnabled");
        let tick_pulling = self.rules.b("Aggro:AllowTickPulling");
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if ageing && n.combat.hate_cleanup.check() {
            let at = n.position;
            let positions: std::collections::HashMap<u16, [f32; 2]> = n
                .combat
                .hate
                .ids()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|e| {
                    self.entity
                        .clients
                        .get(&e)
                        .map(|c| (e, [c.position[0], c.position[1]]))
                        .or_else(|| {
                            self.entity
                                .npcs
                                .get(&e)
                                .map(|x| (e, [x.position[0], x.position[1]]))
                        })
                })
                .collect();
            let n = self.entity.npcs.get_mut(&id).unwrap();
            n.combat
                .hate
                .remove_stale(600_000, max_dist * max_dist, [at[0], at[1]], |e| {
                    positions.get(&e).copied()
                });
            if n.combat.hate.is_empty() {
                n.combat.target = None;
                // an NPC that forgot everybody takes no assist cap along, unless tick pulling is allowed
                if !tick_pulling {
                    n.ai.assist_cap = 0;
                }
                return;
            }
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // `if (DivineAura()) return;` (mob_ai.cpp:1115), before the tether
        if n.buffs.divine_aura {
            return;
        }
        let aggro_range = n.aggro_range();
        let spawn = n.spawn_point;
        let pos = n.position;
        let dist2 = (pos[0] - spawn[0]).powi(2) + (pos[1] - spawn[1]).powi(2);
        let range = |p: i32| {
            let r = if p > 0 { p as f32 } else { aggro_range };
            r * r
        };
        if tether != 0 {
            if dist2 > range(tether_param[0]) {
                // `GMMove(spawn point)` saves the guard spot too
                self.gm_move_mob(id, spawn);
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.save_guard_spot(spawn);
                }
            }
        } else if leash != 0 && dist2 > range(leash_param[0]) {
            // GMMove to the spawn point, RestoreHealth (SetMaxHP, SendHPUpdate), BuffFadeAll, WipeHateList: the health comes back
            // before the buffs go, so a max HP penalty that fades leaves the NPC at the reduced health
            self.gm_move_mob(id, spawn);
            let health = self.entity.npcs.get_mut(&id).map(|n| {
                n.save_guard_spot(spawn);
                n.current_hp = n.max_hp;
                crate::combat::mob_health(id, n.current_hp, n.max_hp)
            });
            if let Some(h) = health {
                self.queue_mob_health(id, &h);
            }
            self.fade_all_buffs(id);
            self.wipe_npc_hate(id);
        }
    }

    /// `EvadeCombatCommand::Process`: BuffFadeAll, WipeHateList, RestoreHealth.
    pub(crate) fn npc_evade_combat(&mut self, id: u16) {
        self.fade_all_buffs(id);
        self.wipe_npc_hate(id);
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && n.current_hp != n.max_hp
        {
            n.current_hp = n.max_hp;
            let h = crate::combat::mob_health(id, n.current_hp, n.max_hp);
            self.queue_mob_health(id, &h);
        }
    }

    fn fade_all_buffs(&mut self, id: u16) {
        let slots = self.buffs_mut(id).map_or(0, |b| b.slots.len());
        for slot in 0..slots {
            self.fade_spell_buff(id, slot);
        }
    }

    fn wipe_npc_hate(&mut self, id: u16) {
        self.npc_wipe_hate_list(id);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.rampage.clear();
        }
    }

    /// What the engaged NPC does before the combat range check and its swings.
    pub(crate) fn npc_engaged_start(&mut self, id: u16) {
        self.start_enrage(id);
    }
}
