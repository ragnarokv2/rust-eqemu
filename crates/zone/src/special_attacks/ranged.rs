use super::*;

impl Server {
    // ---------------------------------------------------------------------------------------
    // ranged attacks
    // ---------------------------------------------------------------------------------------

    /// The ammo stack to use: the ammo slot, or (when it holds one charge) the same item in a
    /// quiver, then anywhere in the personal inventory.
    fn find_ammo(&self, id: u16, want_slot: i16, item_id: u32) -> (i16, Option<ItemView>) {
        let c = &self.entity.clients[&id];
        let mut slot = want_slot;
        let mut view = item_view(c, want_slot);
        if view.is_some_and(|v| v.charges == 1) {
            let mut found = false;
            for r in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
                let Some(bag) = c.items.inv.get(r).filter(|b| b.is_class_bag()) else {
                    continue;
                };
                if bag.item.BagType != BAG_QUIVER {
                    continue;
                }
                for i in 0..bag.item.BagSlots {
                    if bag.get(i).is_some_and(|x| x.id() == item_id) {
                        slot = InventoryProfile::calc_slot_id2(r, i);
                        view = item_view(c, slot);
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
            }
            if !found {
                let a = c.items.inv.has_item(item_id, 1, INV_WHERE_PERSONAL);
                if a != -1 {
                    slot = a;
                    view = item_view(c, a);
                }
            }
        }
        (slot, view)
    }

    /// The checks shared by the ranged attacks: the attacker's state, then the range band.
    fn ranged_ready(&mut self, id: u16, target: u16, item_range: f32, throwing: bool) -> bool {
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return false;
        };
        let range = item_range + range_size_mod(a.size, b.size);
        let dist = dist_squared(a, b);
        let min = self.rules.i("Combat:MinRangedAttackDist");
        let c = self.entity.clients.get_mut(&id).unwrap();
        if dist > range * range {
            c.message_string(CHAT_RED, TARGET_OUT_OF_RANGE);
            return false;
        }
        if dist < (min * min) as f32 {
            c.message_string(CHAT_YELLOW, RANGED_TOO_CLOSE);
            return false;
        }
        // Client::RangedAttack / ThrowingAttack (special_attacks.cpp:975-985, 1599-1605): casting (a bard may throw while it
        // sings), sitting, Divine Aura (not for a GM), stun, fear, mez and a feigning (dead) appearance stop the shot
        let casting = c.casting.is_casting() && !(throwing && c.class_ == class::BARD);
        !(casting
            || c.combat.sitting()
            || (c.buffs.divine_aura && c.pp.gm == 0)
            || c.combat.stun.active()
            || c.buffs.feared
            || c.buffs.mezzed
            || c.combat.feigned
            || c.combat.appearance == crate::npc::EA_DEAD
            || c.combat.dead)
    }

    /// `SetAttackTimer` for the range slot: the shot delay, see [`ranged_timer_ms`].
    // shortcut: `Check()` of the C++ restarts a timer with the delay the last `SetAttackTimer()` set; this works the delay out
    // again at each start, the same unless the haste or the range item changed since without a `CalcBonuses`; upgrade by keeping
    // the delay in the timer
    pub(crate) fn start_ranged_timer(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let ms = ranged_timer_ms(c, &self.combat_data, &self.rules);
        c.combat.ranged.start(ms as i32);
        c.combat.ranged_ms = ms;
    }

    /// `Client::CheckDoubleRangedAttack`: the Double Ranged Attack effect (347) of the AAs and buffs.
    pub(crate) fn check_double_ranged_attack(&mut self, id: u16) -> bool {
        let chance = self.bonus_sum_limit(id, 347, None);
        chance != 0 && self.roll(chance)
    }

    /// The client's target now: the `GetTarget()` each shot of a volley passes. A target the first shot killed is gone
    /// (`NPC::Death` clears the killer's target, upstream attack.cpp:2973-2974), and a shot at nobody does nothing
    /// (`if (!other) return` of `ThrowingAttack`, `RangedAttack`'s own check): no message for the arrow that is not there.
    fn volley_target(&self, id: u16) -> Option<u16> {
        self.entity.clients.get(&id).and_then(|c| c.combat.target)
    }

    /// `RangedAttack(target) && CheckDoubleRangedAttack()` then `RangedAttack(GetTarget(), true)`.
    pub(crate) async fn ranged_volley(&mut self, id: u16, target: u16) {
        if Box::pin(self.ranged_attack(id, target, false)).await
            && self.check_double_ranged_attack(id)
            && let Some(t) = self.volley_target(id)
        {
            Box::pin(self.ranged_attack(id, t, true)).await;
        }
    }

    /// `ThrowingAttack(target)` then, with `CheckDoubleRangedAttack()`, `ThrowingAttack(GetTarget(), true)`.
    pub(crate) async fn throwing_volley(&mut self, id: u16, target: u16) {
        Box::pin(self.throwing_attack(id, target, false)).await;
        if self.check_double_ranged_attack(id)
            && let Some(t) = self.volley_target(id)
        {
            Box::pin(self.throwing_attack(id, t, true)).await;
        }
    }

    /// `Client::RangedAttack` (archery).
    pub(crate) async fn ranged_attack(&mut self, id: u16, target: u16, second: bool) -> bool {
        if id == target {
            return false;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        // the second shot of a Double Ranged Attack (CanDoubleAttack) skips the timer checks: the attack timer (the swings of the
        // auto attack) and the ranged timer must be up (upstream 1d9cb5c special_attacks.cpp:872). The check of the ranged timer
        // is `Check()`, which starts a timer that is up again: before any check of the shot's own, the next one waits a shot
        // delay (a shot held back by the attack timer does not reach it, so the auto fire tries again at the next look)
        if !second {
            if c.combat.timers.primary.waiting() || c.combat.ranged.active() {
                return false;
            }
            self.start_ranged_timer(id);
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let Some(bow) = item_view(c, invslot::slotRange) else {
            c.message(0, "Error: Rangeweapon: GetItem(0)==0, you have no bow!");
            return false;
        };
        let Some(ammo) = item_view(c, invslot::slotAmmo) else {
            c.message(0, "Error: Ammo: GetItem(0)==0, you have no ammo!");
            return false;
        };
        if bow.item_type != ITEM_BOW {
            c.message(
                0,
                &format!("Error: Rangeweapon: Item {} is not a bow.", bow.id),
            );
            return false;
        }
        if ammo.item_type != ITEM_ARROW {
            c.message(
                0,
                &format!(
                    "Error: Ammo: type {} != {ITEM_ARROW}, you have the wrong type of ammo!",
                    ammo.item_type
                ),
            );
            return false;
        }
        let (ammo_slot, used) = self.find_ammo(id, invslot::slotAmmo, ammo.id);
        let used = used.unwrap_or(ammo);
        let range = f32::from(bow.range) + f32::from(ammo.range);
        if !self.ranged_ready(id, target, range, false) || !self.attack_allowed(id, target) {
            return false;
        }
        Box::pin(self.do_archery_attack_damage(id, target, &bow, &used, ammo_slot)).await;
        // Endless Quiver (ConsumeProjectile, 100 = never uses an arrow); a bow of expendable arrows always does
        let avoid = self.bonus_sum(id, 251) as i32;
        if self.rules.b("Combat:ArcheryConsumesAmmo")
            && (bow.expendable_arrow != 0
                || avoid == 0
                || (avoid < 100 && self.roll_int(0, 99) > avoid))
        {
            Box::pin(self.delete_item_in_inventory(id, ammo_slot, 1, true, true)).await;
        }
        let trained = self.ranged_skill_slot(id, bow.id);
        self.check_increase_skill(id, trained, Some(target), -15);
        self.common_break_invisible_from_combat(id);
        Box::pin(self.flush_skill_saves()).await;
        true
    }

    /// `Mob::DoArcheryAttackDmg`
    pub(crate) async fn do_archery_attack_damage(
        &mut self,
        source: u16,
        target: u16,
        bow: &ItemView,
        ammo: &ItemView,
        ammo_slot: i16,
    ) {
        let (Some(a), Some(d)) = (self.shooter(source, bow.id), self.fighter(target)) else {
            return;
        };
        let shot = ShotItems {
            range_id: bow.id,
            ammo_id: ammo.id,
            ammo_slot,
        };
        let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        if d.special[spec::MELEE_IMMUNITY] != 0 || gm {
            return;
        }
        let w = self.weapon_damage_rolled(source, &d, Some(bow), gm);
        let am = self.weapon_damage_rolled(source, &d, Some(ammo), gm);
        // Combat:ProjectileDmgOnImpact: the arrow flies and the damage of bow and arrow is done when it arrives (a
        // shooter with all its shots in the air shoots nothing, as upstream)
        if self.rules.b("Combat:ProjectileDmgOnImpact") {
            if self
                .try_projectile_attack(source, target, sk::ARCHERY, w + am, ammo.id, 4.0)
                .await
            {
                self.set_shot_items(source, shot);
            }
            return;
        }
        self.send_item_animation(source, target, ammo_slot, sk::ARCHERY);
        Box::pin(self.ranged_hit(source, target, a, d, sk::ARCHERY, (w, am))).await;
        Box::pin(self.ranged_procs(source, target, sk::ARCHERY, shot)).await;
    }

    /// What the shooter holds in `slot` when its shot lands, if that is still the item `id` of the shot: a client's
    /// inventory, or a bot's worn items (`GetBotItem`).
    pub(crate) fn held_item(&mut self, source: u16, slot: i16, id: u32) -> Option<ItemInstance> {
        if id == 0 {
            return None;
        }
        let inst = if let Some(c) = self.entity.clients.get(&source) {
            c.items.inv.get(slot).cloned()
        } else {
            self.bot_worn_instance(source, slot)
        };
        inst.filter(|i| i.id() == id)
    }

    /// The procs of a client's or a bot's ranged hit, the tails of `Mob::DoArcheryAttackDmg` and
    /// `Mob::DoThrowingAttackDmg`: the bow's (or the thrown item's) own proc and the ranged buff procs, the
    /// arrow's proc, then the skill procs. The items are the ones in the inventory when the shot lands, if
    /// they are still those of the shot; of an arrow or a thrown item that is used up, its item data.
    pub(super) async fn ranged_procs(
        &mut self,
        source: u16,
        target: u16,
        skill: usize,
        shot: ShotItems,
    ) {
        if !self.entity.clients.contains_key(&source) && !self.entity.npcs.contains_key(&source) {
            return;
        }
        if skill == sk::ARCHERY {
            let bow = self.held_item(source, invslot::slotRange, shot.range_id);
            let ammo = self.held_item(source, shot.ammo_slot, shot.ammo_id);
            if bow.is_some() && !self.has_died(target) {
                Box::pin(self.ranged_combat_procs(source, target, bow, None)).await;
            }
            // the arrow: its weapon proc only, no spell procs
            match ammo {
                Some(a) => {
                    if !self.has_died(target) {
                        let item = a.item.clone();
                        Box::pin(self.try_weapon_proc(source, target, SLOT_RANGE, Some(&a), &item))
                            .await;
                    }
                }
                None => {
                    if let Some(d) = self.get_item(shot.ammo_id) {
                        Box::pin(self.try_weapon_proc(source, target, SLOT_RANGE, None, &d)).await;
                    }
                }
            }
        } else {
            let thrown = self.held_item(source, shot.ammo_slot, shot.range_id);
            let last = if thrown.is_none() {
                self.get_item(shot.range_id)
            } else {
                None
            };
            if !self.has_died(target) {
                Box::pin(self.ranged_combat_procs(source, target, thrown, last)).await;
            }
            Box::pin(self.try_cast_on_skill_use(source, target, skill as i32)).await;
        }
        // the skill procs try after a hit or a miss
        Box::pin(self.try_skill_proc(source, target, skill as i32, 0, false, SLOT_RANGE)).await;
        Box::pin(self.try_skill_proc(source, target, skill as i32, 0, true, SLOT_RANGE)).await;
    }

    async fn ranged_hit(
        &mut self,
        source: u16,
        target: u16,
        mut a: Box<Mob>,
        d: Box<Mob>,
        s: usize,
        (w, am): (i64, i64),
    ) {
        let (Some(from), Some(to)) = (self.combat_body(source), self.combat_body(target)) else {
            return;
        };
        a.behind = behind(from, to);
        let (hit, hate) = if w > 0 || am > 0 {
            let (w, am) = (w.max(0), am.max(0));
            let max = if w + am == 0 { 1 } else { w + am };
            (
                DamageHitInfo {
                    base_damage: max,
                    min_damage: 0,
                    skill: s,
                    hand: SLOT_RANGE,
                    ..Default::default()
                },
                w + am,
            )
        } else {
            (
                DamageHitInfo {
                    base_damage: -1,
                    skill: s,
                    hand: SLOT_RANGE,
                    ..Default::default()
                },
                0,
            )
        };
        // a feigning client adds no hate (`deliver_hit` skips a feigned attacker, as `!GetFeigned()` upstream)
        Box::pin(self.finish_special_hit(source, target, a, d, hit, hate, from, to, (0, false)))
            .await;
        Box::pin(self.try_cast_on_skill_use(source, target, s as i32)).await;
    }

    /// `Mob::ProjectileAttack` when a ranged shot arrives: `DoArcheryAttackDmg` / `DoThrowingAttackDmg` of the
    /// client with the damage the shot carried, or `NPC::DoRangedAttackDmg`.
    pub(crate) async fn land_ranged_projectile(
        &mut self,
        source: u16,
        target: u16,
        skill: usize,
        damage: i64,
        shot: ShotItems,
    ) {
        if self.entity.mob_ref(target).is_none() || !self.attack_allowed(source, target) {
            return;
        }
        if self.entity.npcs.contains_key(&source) {
            Box::pin(self.npc_ranged_damage(source, target)).await;
            return;
        }
        let range_item = if skill == sk::THROWING {
            0
        } else {
            shot.range_id
        };
        let (Some(mut a), Some(d)) = (self.shooter(source, range_item), self.fighter(target))
        else {
            return;
        };
        let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        if d.special[spec::MELEE_IMMUNITY] != 0 || gm {
            return;
        }
        if skill == sk::THROWING {
            let (Some(from), Some(to)) = (self.combat_body(source), self.combat_body(target))
            else {
                return;
            };
            a.behind = behind(from, to);
            let hit = DamageHitInfo {
                base_damage: if damage > 0 { damage } else { -1 },
                skill: sk::THROWING,
                hand: SLOT_RANGE,
                ..Default::default()
            };
            Box::pin(self.finish_special_hit(
                source,
                target,
                a,
                d,
                hit,
                damage.max(0),
                from,
                to,
                (0, false),
            ))
            .await;
        } else {
            Box::pin(self.ranged_hit(source, target, a, d, sk::ARCHERY, (damage, 0))).await;
        }
        Box::pin(self.ranged_procs(source, target, skill, shot)).await;
    }

    /// The damage half of `Mob::DoThrowingAttackDmg` for the shooter `id` (a client or a bot): false when a
    /// body is missing (the caller then ends its attack as the C++ does).
    pub(crate) async fn throwing_damage(
        &mut self,
        id: u16,
        target: u16,
        item_id: u32,
        used: &ItemView,
        slot: i16,
    ) -> bool {
        let (Some(mut a), Some(d)) = (self.fighter(id), self.fighter(target)) else {
            return false;
        };
        let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        let shot = ShotItems {
            range_id: item_id,
            ammo_id: 0,
            ammo_slot: slot,
        };
        if !(d.special[spec::MELEE_IMMUNITY] != 0 || gm) {
            let w = self.weapon_damage_rolled(id, &d, Some(used), gm);
            if self.rules.b("Combat:ProjectileDmgOnImpact") {
                // the thrown item flies and its damage is done when it arrives
                if self
                    .try_projectile_attack(id, target, sk::THROWING, w, used.id, 4.0)
                    .await
                {
                    self.set_shot_items(id, shot);
                }
            } else {
                self.send_item_animation(id, target, slot, sk::THROWING);
                // DoThrowingAttackDmg: no damage at all means an invulnerable hit and no hate
                let (Some(from), Some(to)) = (self.combat_body(id), self.combat_body(target))
                else {
                    return false;
                };
                a.behind = behind(from, to);
                let hit = DamageHitInfo {
                    base_damage: if w > 0 { w } else { -1 },
                    skill: sk::THROWING,
                    hand: SLOT_RANGE,
                    ..Default::default()
                };
                Box::pin(self.finish_special_hit(
                    id,
                    target,
                    a,
                    d,
                    hit,
                    w.max(0),
                    from,
                    to,
                    (0, false),
                ))
                .await;
                Box::pin(self.ranged_procs(id, target, sk::THROWING, shot)).await;
            }
        }
        true
    }

    /// `Client::ThrowingAttack`
    pub(crate) async fn throwing_attack(&mut self, id: u16, target: u16, second: bool) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // upstream 1d9cb5c special_attacks.cpp:1537 reads `(!CanDoubleAttack && attack timer) || ranged timer`: the second and
        // third throw wait for the ranged timer too, which the first has just started, and the attack timer is only the first
        // throw's. So a thrown double lands only when the attack timer held the first throw: that one never reached the ranged
        // timer's check, which the second then finds up
        if (!second && c.combat.timers.primary.waiting()) || c.combat.ranged.active() {
            return;
        }
        // (`ranged_timer.Check()` starts a timer that is up again, before the checks of the throw itself)
        self.start_ranged_timer(id);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some(item) = item_view(c, invslot::slotRange) else {
            c.message(
                0,
                "Error: Rangeweapon: GetItem(0)==0, you have nothing to throw!",
            );
            return;
        };
        if !matches!(item.item_type, ITEM_LARGE_THROWING | ITEM_SMALL_THROWING) {
            c.message(
                0,
                "Error: Rangeweapon: GetItem(0)==0, you have nothing useful to throw!",
            );
            return;
        }
        let mut slot = invslot::slotRange;
        let mut used = item;
        if item.charges == 1 {
            // more in the ammo slot, else anywhere in the personal inventory
            if let Some(am) = item_view(c, invslot::slotAmmo).filter(|a| a.id == item.id) {
                slot = invslot::slotAmmo;
                used = am;
            } else {
                let s = c.items.inv.has_item(item.id, 1, INV_WHERE_PERSONAL);
                if s != -1 {
                    slot = s;
                    used = item_view(c, s).unwrap_or(item);
                }
            }
        }
        if !self.ranged_ready(id, target, f32::from(item.range), true)
            || !self.attack_allowed(id, target)
        {
            return;
        }
        if !Box::pin(self.throwing_damage(id, target, item.id, &used, slot)).await {
            return;
        }
        if self.rules.b("Combat:ThrowingConsumesAmmo") {
            Box::pin(self.delete_item_in_inventory(id, slot, 1, true, true)).await;
        }
        self.check_increase_skill(id, sk::THROWING, Some(target), -15);
        self.common_break_invisible_from_combat(id);
        Box::pin(self.flush_skill_saves()).await;
    }

    /// `NPC::RangedAttack` for the ranged attack special ability.
    pub(crate) async fn npc_ranged_attack(&mut self, id: u16, target: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.combat.ranged.active() {
            return;
        }
        let delay = n.npc_type.combat.attack_delay as i32;
        let Some(m) = self.fighter(id) else { return };
        // `!HasBowAndArrowEquipped() && !GetSpecialAbility(RangedAttack)` (special_attacks.cpp:1403)
        let bow_and_arrow = self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.has_bow && n.has_arrow);
        if m.special[spec::RANGED_ATTACK] == 0 && !bow_and_arrow {
            return;
        }
        let mut p = m.special_param[spec::RANGED_ATTACK];
        if m.special[spec::RANGED_ATTACK] == 0 {
            // the attacks, the range and the minimum range are read only `if (GetSpecialAbility(RangedAttack))`
            // (special_attacks.cpp:1409-1423); the accuracy and damage parameters are not gated (:1483, :1490)
            (p[0], p[1], p[4]) = (0, 0, 0);
        }
        let (a, b) = (self.combat_body(id), self.combat_body(target));
        let (Some(a), Some(b)) = (a, b) else { return };
        if !self.melee_los(a, b) {
            return;
        }
        let attacks = if p[0] > 0 { p[0] } else { 1 };
        let max_range = if p[1] != 0 { p[1] as f32 } else { 250.0 };
        let min_range = if p[4] != 0 {
            p[4] as f32
        } else {
            self.rules.i("Combat:MinRangedAttackDist") as f32
        };
        let haste = self
            .rules
            .f()
            .haste(&m, &self.rules.formula, self.haste_owner_level(id));
        let ms = crate::combat::delay_ms(delay, haste, self.rules.i("Combat:MinHastedDelay"));
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.ranged.start(ms as i32);
            n.combat.ranged_ms = ms;
        }
        for _ in 0..attacks {
            let dist = dist_squared(a, b);
            if dist > max_range * max_range || dist < min_range * min_range {
                return;
            }
            if !self.attack_allowed(id, target) {
                return;
            }
            let Some(d) = self.fighter(target) else {
                return;
            };
            let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
            if d.special[spec::MELEE_IMMUNITY] != 0 || gm {
                return;
            }
            let skill = self.npc_ranged_skill(id);
            // Combat:ProjectileDmgOnImpact (NPC::DoRangedAttackDmg with Launch): the shot flies, the damage is
            // done when it arrives; the picture is the NPC's ammo model ("IT10")
            if self.rules.b("Combat:ProjectileDmgOnImpact") {
                self.try_projectile_attack(id, target, skill, 0, 0, 4.0)
                    .await;
                continue;
            }
            // the launch: the ammo model ("IT10") showing the item type of the NPC's ranged skill
            Box::pin(self.projectile_animation_skill(
                id,
                target,
                0,
                false,
                4.0,
                0.0,
                0.0,
                0.0,
                Some("IT10"),
                skill,
            ))
            .await;
            Box::pin(self.npc_ranged_damage(id, target)).await;
        }
    }

    /// The skill of an NPC's ranged shot: `NPC::DoRangedAttackDmg` starts from `GetRangedSkill()` (npc_types.ranged_type) and then
    /// takes its `skill` argument over it, which `NPC::RangedAttack` and the projectile that lands leave at Archery
    /// (special_attacks.cpp:1447-1461, npc.h:178), so the shot is an archery one whatever the ranged type says.
    fn npc_ranged_skill(&self, _id: u16) -> usize {
        sk::ARCHERY
    }

    /// `NPC::DoRangedAttackDmg` (the damage part): one shot of the ranged attack ability at `target`.
    async fn npc_ranged_damage(&mut self, id: u16, target: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let (base_d, min_d, _) = crate::combat::npc_damage_values(n);
        let Some(m) = self.fighter(id) else { return };
        let p = m.special_param[spec::RANGED_ATTACK];
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return;
        };
        let (Some(mut am), Some(d)) = (self.fighter(id), self.fighter(target)) else {
            return;
        };
        let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        if d.special[spec::MELEE_IMMUNITY] != 0 || gm {
            return;
        }
        let mult = f64::from(self.rules.r("Combat:ArcheryNPCMultiplier"));
        let (base, min) = ((base_d as f64 * mult) as i64, (min_d as f64 * mult) as i64);
        am.behind = behind(a, b);
        let hit = DamageHitInfo {
            base_damage: base,
            min_damage: min,
            skill: self.npc_ranged_skill(id),
            hand: SLOT_RANGE,
            ..Default::default()
        };
        // the ability's accuracy parameter (RangedAttack param 2) is the chance modifier of the hit (`GetTotalToHit(skill, chance_mod)`)
        let (hit, _) = crate::combat::resolve_chance(
            self.rules.f(),
            &mut am,
            &d,
            &self.rules.formula,
            hit,
            false,
            &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            &mut Vec::new(),
            p[2],
            None,
        );
        let mut hit = hit;
        let mut hate = 0;
        if hit.damage_done > 0 {
            hit.damage_done += hit.damage_done * i64::from(p[3]) / 100;
            hate = hit.damage_done;
        }
        Box::pin(self.deliver_hit(id, target, hit, Some(hate))).await;
    }
}
