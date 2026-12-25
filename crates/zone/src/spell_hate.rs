//! `Mob::CheckAggroAmount` (aggro.cpp): the hate a detrimental spell puts on an NPC, from what its effects do,
//! and the hate `Mob::SpellOnTarget` adds with it. The hate focus (SE_SpellHateMod) is not applied.

use crate::Server;
use crate::spell_data::SpellData;
use crate::spell_mods::FocusKind;

/// `SpellEffect::` ids named by `CheckAggroAmount`
mod e {
    pub const CURRENT_HP: i32 = 0;
    pub const AC: i32 = 1;
    pub const MOVEMENT_SPEED: i32 = 3;
    pub const STUN: i32 = 21;
    pub const BLIND: i32 = 20;
    pub const CHARM: i32 = 22;
    pub const FEAR: i32 = 23;
    pub const MEZ: i32 = 31;
    pub const ROOT: i32 = 99;
    pub const ATTACK_SPEED: i32 = 11;
    pub const ATTACK_SPEED2: i32 = 98;
    pub const ATTACK_SPEED3: i32 = 119;
    pub const CURRENT_HP_ONCE: i32 = 79;
    pub const ALL_STATS: i32 = 159;
    pub const RESIST_ALL: i32 = 111;
    pub const BARD_AE_DOT: i32 = 334;
    pub const SPIN_TARGET: i32 = 64;
    pub const AMNESIA: i32 = 191;
    pub const SILENCE: i32 = 96;
    pub const DESTROY: i32 = 41;
    pub const CURRENT_MANA: i32 = 15;
    pub const MANA_REGEN_V2: i32 = 417;
    pub const MANA_POOL: i32 = 97;
    pub const CURRENT_ENDURANCE: i32 = 189;
    pub const CANCEL_MAGIC: i32 = 27;
    pub const DISPEL_DETRIMENTAL: i32 = 154;
    pub const DISPEL_BENEFICIAL: i32 = 209;
    pub const REDUCE_HATE: i32 = 321;
    pub const INSTANT_HATE: i32 = 92;
    pub const FEARSTUN: i32 = 502;
    pub const ACV2: i32 = 416;
    pub const HARMONY: i32 = 86;
    pub const CHANGE_FRENZY_RAD: i32 = 30;
    pub const LULL: i32 = 18;
    /// ATK, the stats (4..=10) and the resists (46..=50)
    pub const STAT_LIKE: [i32; 13] = [2, 4, 5, 6, 7, 8, 9, 10, 46, 47, 48, 49, 50];
    /// the "unsure" group, `mob_level * 2`: Harmony, CastingLevel, MeleeMitigation, CriticalHitChance,
    /// AvoidMeleeChance, Riposte, Dodge, Parry, DualWield, DoubleAttack, MeleeSkillCheck, HitChance,
    /// DamageModifier, MinDamageModifier, IncreaseBlockChance, Accuracy, DamageShield,
    /// SpellDamageShield, ReverseDS
    pub const LEVEL_TWO: [i32; 19] = [
        86, 112, 168, 169, 172, 173, 174, 175, 176, 177, 183, 184, 185, 186, 188, 216, 59, 157, 121,
    ];
}

/// `IsHarmonySpell`
pub(crate) fn is_harmony_spell(s: &SpellData) -> bool {
    s.formula
        .effect_id
        .iter()
        .any(|&x| matches!(x, e::CHANGE_FRENZY_RAD | e::HARMONY | e::LULL))
}

impl Server {
    /// `Mob::CheckAggroAmount(spell_id, target, is_proc)` for `caster`.
    pub(crate) fn check_aggro_amount(
        &mut self,
        caster: u16,
        spell: &SpellData,
        target: u16,
        is_proc: bool,
    ) -> i64 {
        if spell.no_detrimental_spell_aggro {
            return 0;
        }
        let Some(m) = self.spell_mob(caster) else {
            return 0;
        };
        let mob_level = i64::from(m.level);
        let on_hatelist = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.combat.hate.contains(caster));
        let proc_cap = i64::from(self.rules.i("Aggro:MaxScalingProcAggro"));
        let hate_cap = if is_proc && proc_cap != -1 {
            proc_cap
        } else {
            1200
        };
        let target_hp = self.mob_hp(target).map_or(18000, |(_, max)| max);
        let default_aggro = if target_hp >= 18000 {
            hate_cap
        } else if target_hp >= 390 {
            target_hp / 15
        } else {
            25
        };
        let f = &spell.formula;
        let mut aggro = 0i64;
        let mut non_modified = 0i64;
        let mut dispel = false;
        for o in 0..f.effect_id.len() {
            let effect = f.effect_id[o];
            // CalcSpellEffectValue_formula(formula, base, max, mob_level, spell_id)
            let value = |s: &mut Self| -> i64 {
                let mut rng =
                    crate::combat::FormulaRandom(s.zone.as_mut().unwrap().spawns.random.as_mut());
                s.rules
                    .f()
                    .calc_spell_effect_value_formula(
                        &m,
                        f.formula[o],
                        i64::from(f.base_value[o]),
                        i64::from(f.max_value[o]),
                        i32::from(m.level),
                        f,
                        0,
                        &mut rng,
                    )
                    .value
            };
            match effect {
                e::CURRENT_HP_ONCE | e::CURRENT_HP => {
                    let v = value(self);
                    if v < 0 {
                        aggro -= v;
                    }
                }
                e::MOVEMENT_SPEED | e::ACV2 | e::AC => {
                    if value(self) < 0 {
                        aggro += default_aggro;
                    }
                }
                e::ATTACK_SPEED | e::ATTACK_SPEED2 | e::ATTACK_SPEED3 => {
                    if value(self) < 100 {
                        aggro += default_aggro;
                    }
                }
                e::STUN | e::BLIND | e::MEZ | e::CHARM | e::FEAR | e::FEARSTUN => {
                    aggro += default_aggro;
                }
                e::ROOT | e::BARD_AE_DOT => aggro += 10,
                x if e::STAT_LIKE.contains(&x) => {
                    if value(self) < 0 {
                        aggro += 10;
                    }
                }
                e::RESIST_ALL => {
                    if value(self) < 0 {
                        aggro += 50;
                    }
                }
                e::ALL_STATS => {
                    if value(self) < 0 {
                        aggro += 70;
                    }
                }
                e::SPIN_TARGET | e::AMNESIA | e::SILENCE | e::DESTROY => aggro += default_aggro,
                x if e::LEVEL_TWO.contains(&x) => aggro += mob_level * 2,
                e::CURRENT_MANA | e::MANA_REGEN_V2 | e::MANA_POOL | e::CURRENT_ENDURANCE => {
                    let v = value(self);
                    if v < 0 {
                        aggro -= v * 2;
                    }
                }
                e::CANCEL_MAGIC | e::DISPEL_DETRIMENTAL | e::DISPEL_BENEFICIAL => dispel = true,
                e::REDUCE_HATE | e::INSTANT_HATE => non_modified = value(self),
                _ => {}
            }
        }
        if crate::bard::is_bard_song(spell) {
            aggro = aggro.min(i64::from(self.rules.i("Aggro:BardAggroCap")));
        }
        if dispel
            && self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.combat.hate.hate_of(caster) < 100)
        {
            aggro += 50;
        }
        if spell.hate_added != 0 {
            aggro = i64::from(spell.hate_added);
        }
        // (`GetOwner() && IsPet()`: a swarm pet is none)
        let pet = self.entity.npcs.get(&caster).is_some_and(|n| n.is_pet());
        if pet && aggro > 0 {
            aggro = aggro * i64::from(self.rules.i("Aggro:PetSpellAggroMod")) / 100;
        }
        // the hate focus (SE 130) is ignored when the caster is already on the hate list
        if !on_hatelist && aggro > 0 {
            let hate_mod = i64::from(self.rules.i("Aggro:SpellAggroMod"))
                + i64::from(self.focus_effect(caster, FocusKind::HateMod, spell));
            aggro = aggro * hate_mod / 100;
        }
        // the initial aggro bonus is added in AddToHateList
        if dispel && spell.hate_added > 0 && !on_hatelist {
            aggro -= 100;
        }
        aggro + i64::from(spell.extra_hate) + non_modified
    }

    /// `Mob::CheckHealAggroAmount`: the hate a healing or buffing spell of `caster` puts on the NPCs fighting `target`.
    pub(crate) fn check_heal_aggro_amount(
        &mut self,
        caster: u16,
        spell: &SpellData,
        target: u16,
        heal_possible: i64,
    ) -> i64 {
        let Some(m) = self.spell_mob(caster) else {
            return 0;
        };
        let target_level = self
            .entity
            .mob_ref(target)
            .map_or(1, |t| i64::from(t.level));
        let f = &spell.formula;
        let mut aggro = 0i64;
        let mut ignore_default_buff = false;
        for o in 0..f.effect_id.len() {
            let value = |s: &mut Self| -> i64 {
                let mut rng =
                    crate::combat::FormulaRandom(s.zone.as_mut().unwrap().spawns.random.as_mut());
                s.rules
                    .f()
                    .calc_spell_effect_value_formula(
                        &m,
                        f.formula[o],
                        i64::from(f.base_value[o]),
                        i64::from(f.max_value[o]),
                        i32::from(m.level),
                        f,
                        0,
                        &mut rng,
                    )
                    .value
            };
            match f.effect_id[o] {
                e::CURRENT_HP | 147 => {
                    if heal_possible == 0 {
                        aggro += 1;
                        continue;
                    }
                    let mut val = value(self);
                    if val > 0 {
                        val = val.min(heal_possible) * 2 / 3;
                        val = val.min(if target_level > 50 { 1500 } else { 800 });
                    }
                    aggro += val.max(1);
                }
                55 => {
                    aggro += value(self) * 2;
                    ignore_default_buff = true;
                }
                100 => {
                    aggro += 10;
                    ignore_default_buff = true;
                }
                _ => {}
            }
        }
        // (`GetOwner() && IsPet()`: a swarm pet is none)
        if self.entity.npcs.get(&caster).is_some_and(|n| n.is_pet()) {
            aggro = aggro * i64::from(self.rules.i("Aggro:PetSpellAggroMod")) / 100;
        }
        if !ignore_default_buff
            && (f.buff_duration != 0 || f.buff_duration_formula != 0)
            && spell.is_beneficial()
        {
            aggro = if crate::bard::is_bard_song(spell) {
                2
            } else {
                9
            };
        }
        if spell.hate_added != 0 {
            aggro = i64::from(spell.hate_added);
        }
        if aggro > 0 {
            let hate_mod = i64::from(self.rules.i("Aggro:SpellAggroMod"))
                + i64::from(self.focus_effect(caster, FocusKind::HateMod, spell));
            aggro = aggro * hate_mod / 100;
        }
        (aggro + i64::from(spell.extra_hate)).max(0)
    }

    /// `EntityList::AddHealAggro`: every NPC of the NPC list (no bots, no mercs: they are in `bot_list` and `merc_list`; a pet is
    /// skipped, a swarm pet is none; not feared) with `target` on its hate list may put `caster` on it, half of the time; a stunned
    /// or mezzed one with a fraction of `hate`.
    pub(crate) fn add_heal_aggro(&mut self, target: u16, caster: u16, hate: i64) {
        if hate == 0 {
            return;
        }
        let npcs: Vec<(u16, bool)> = self
            .entity
            .npcs
            .values_mut()
            .filter(|n| {
                // `EntityList::AddHealAggro` walks `npc_list`, which has no bots (bot_list) and no mercs (`AddMerc` puts a merc in
                // `merc_list` and `mob_list` only, entity.cpp:768-769), and skips `IsPet()` (a swarm pet is none)
                n.bot.is_none()
                    && n.merc.is_none()
                    && n.combat.hate.contains(target)
                    && !n
                        .pet
                        .as_ref()
                        .is_some_and(|p| p.pet_type != crate::pets::pet_type::SWARM)
                    && !n.ai.is_feared()
                    && !n.buffs.feared
            })
            .map(|n| (n.id, n.buffs.mezzed || n.combat.stun.active()))
            .collect();
        for (npc, disabled) in npcs {
            // the witness check placeholder
            if self.roll_percent(50) {
                continue;
            }
            let hate = if disabled && hate > 4 { hate / 4 } else { hate };
            self.spell_hate_by(caster, npc, hate);
        }
    }

    /// `AddToHateList(caster, hate)` for a spell that passed the NPC-on-NPC gate: a client is credited as `spell_hate` has it; an NPC
    /// (a bot, a pet, a plain NPC aimed at a bot) is added as it is, `spelltar->IsAIControlled()` being all the C++ asks.
    fn spell_hate_by(&mut self, caster: u16, target: u16, hate: i64) {
        if self.entity.npcs.contains_key(&caster) {
            self.spell_hate_of(caster, target, hate, 0);
        } else {
            self.spell_hate(caster, target, hate, 0);
        }
    }

    /// The whole of `SpellOnTarget`'s `spelltar->IsNPC() && IsNPC() && !(IsPet() && GetOwner()->IsClient())` (spells.cpp:4553): an NPC
    /// casting at an NPC, unless the caster is a client's pet. A bot is no NPC there (bot.h:326), a merc is. The hate of a detrimental
    /// spell and the heal aggro of a beneficial one (:4567-4583) both run only when this is false.
    pub(crate) fn npc_on_npc_spell(&self, caster: u16, target: u16) -> bool {
        let plain_npc = |n: &crate::npc::Npc| n.bot.is_none();
        self.entity.npcs.get(&target).is_some_and(|n| plain_npc(n))
            && self.entity.npcs.get(&caster).is_some_and(|n| {
                plain_npc(n)
                    // (`IsPet()` is false for a swarm pet: it has only a swarm owner, aa.cpp:159)
                    && !n.pet.as_ref().is_some_and(|p| {
                        p.pet_type != crate::pets::pet_type::SWARM
                            && self.entity.clients.contains_key(&p.owner)
                    })
            })
    }

    /// `SpellOnTarget`'s hate for a detrimental spell on an NPC: a positive amount adds hate (with the
    /// initial bonus when new), anything else lowers the caster's hate to at least 1.
    pub(crate) fn spell_aggro(&mut self, caster: u16, target: u16, spell: &SpellData) {
        if is_harmony_spell(spell) {
            return;
        }
        // an NPC does not aggro an NPC unless it is a client's pet (spells.cpp:4553)
        if self.npc_on_npc_spell(caster, target) {
            return;
        }
        // SpellOnTarget's CheckAggroAmount(spell_id, spelltar, isproc)
        let aggro = self.check_aggro_amount(caster, spell, target, self.cast_is_proc);
        if aggro > 0 {
            self.spell_hate_by(caster, target, aggro);
        } else if let Some(n) = self.entity.npcs.get_mut(&target) {
            let new = n.combat.hate.hate_of(caster) + aggro;
            n.combat.hate.set_amounts(caster, new.max(1), 0);
        }
    }

    /// `SpellOnTarget`'s hate of a fully resisted detrimental spell on an NPC: whoever the caster is, and a resisted
    /// lull too when the NPC passes no second check (`Mob::PassCharismaCheck`, aggro.cpp).
    pub(crate) fn resisted_spell_aggro(&mut self, caster: u16, target: u16, spell: &SpellData) {
        let aggro = self.check_aggro_amount(caster, spell, target, false);
        if aggro > 0 {
            if !is_harmony_spell(spell) || !self.harmony_charisma_passes(target, caster, spell) {
                self.spell_hate_by(caster, target, aggro);
            }
        } else if let Some(n) = self.entity.npcs.get_mut(&target) {
            let new = n.combat.hate.hate_of(caster) + aggro;
            n.combat.hate.set_amounts(caster, new.max(1), 0);
        }
    }

    /// `Mob::PassCharismaCheck` for a lull: a resist check with the caster's charisma, which must not resist at all.
    fn harmony_charisma_passes(&mut self, target: u16, caster: u16, spell: &SpellData) -> bool {
        let (Some(mut t), Some(mut c)) = (self.spell_mob(target), self.spell_mob(caster)) else {
            return false;
        };
        if spell.formula.resist_difficulty <= -600 {
            return true;
        }
        c.in_combat_range = self.in_combat_range_of(caster, target);
        let owner = self.tic_resist_inputs(target, caster, spell, &mut t, Some(&mut c));
        let Some(z) = self.zone.as_mut() else {
            return true;
        };
        let mut rng = crate::combat::FormulaRandom(z.spawns.random.as_mut());
        self.rules.f().resist_spell(
            &t,
            &self.rules.formula,
            spell.formula.resist_type as u8,
            spell.id,
            &spell.formula,
            Some(&c),
            owner.as_deref(),
            eq_formulas::spells::ResistOptions {
                charisma_check: true,
                ..Default::default()
            },
            &mut rng,
        ) == 100.0
    }

    /// SE_Hate (192) on `target`: a positive value adds the caster's hate (not a feigned client's), a
    /// negative one lowers it, to at least 1. A buff does this on every tic, an instant spell once.
    pub(crate) fn hate_effect(&mut self, caster: u16, target: u16, value: i64) {
        if !self.entity.npcs.contains_key(&target) {
            return;
        }
        if value > 0 {
            if !self.is_feigned(caster) {
                self.spell_hate(caster, target, value, 0);
            }
        } else if let Some(n) = self.entity.npcs.get_mut(&target) {
            let new = n.combat.hate.hate_of(caster) + value;
            n.combat.hate.set_amounts(caster, new.max(1), 0);
        }
    }

    /// SE_WipeHateList as the spell lands (spell_effects.cpp:1525-1553): the blur of a mez spell does nothing to a target
    /// that was mezzed before this spell landed (`CanMemoryBlurFromMez`, :61); Spells:EvacClearAggroInSameZone wipes a
    /// client's aggro whatever the blur then rolls. A tic of the buff (DoBuffTic, :4030) does not read the rule.
    pub(crate) fn wipe_hate_lands(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
        value: i64,
        was_mezzed: bool,
    ) {
        if was_mezzed && spell.formula.effect_id.contains(&31) {
            return;
        }
        if self.rules.b("Spells:EvacClearAggroInSameZone")
            && self.entity.clients.contains_key(&target)
        {
            self.clear_aggro(target);
        }
        self.wipe_hate_effect(caster, target, value);
    }

    /// SE_WipeHateList (63): the caster's memory blur chance (the base value plus the bonus) to make the target forget
    /// everyone
    pub(crate) fn wipe_hate_effect(&mut self, caster: u16, target: u16, value: i64) {
        if self.entity.mob_ref(caster).is_none() {
            return;
        }
        let chance = self.memory_blur_chance(caster, value);
        if !self.roll_percent(chance) {
            return;
        }
        self.npc_wipe_hate_list(target);
        if let Some(c) = self.entity.clients.get_mut(&target) {
            c.message(13, "Your mind fogs. Who are my friends? Who are my enemies?... it was all so clear a moment ago...");
        }
    }
}
