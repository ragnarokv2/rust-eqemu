use super::*;

impl Server {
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
    pub(super) fn tick_hate(&mut self, caster: u16, target: u16, hate: i64) {
        // (`AddToHateList(caster, -effect_value)`: a tic's hate is no `iBuffTic` add, it puts the caster on the list)
        if self.entity.clients.contains_key(&caster) {
            if !self.is_feigned(caster) {
                self.spell_hate(caster, target, hate, 0);
            }
        } else if !self.entity.clients.contains_key(&target) {
            self.spell_hate_of(caster, target, hate, 0);
        }
    }

    /// `Mob::CommonDamage`'s `FromDamageShield` (attack.cpp:4037): the damage skill is Abjuration (4), a damage shield's,
    /// so also every spell of that school.
    pub(crate) fn is_shield_school(&self, spell: u16) -> bool {
        self.spells
            .get(spell)
            .is_some_and(|sp| sp.formula.skill == 4)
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
        let shield = shield || self.is_shield_school(spell);
        let no_aggro = self
            .spells
            .get(spell)
            .is_some_and(|sp| sp.no_detrimental_spell_aggro);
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
}
