//! Spell damage, DoT and heal amounts with their critical hits (`effects.cpp`: GetActSpellDamage,
//! GetActDoTDamage, GetActSpellHealing, GetExtraSpellAmt).
//!
//! Direct damage: the chance is `Spells:BaseCritChance` plus SE_CriticalSpellChance (294) of the caster's
//! buffs and AAs; a Wizard of `Spells:WizCritLevel` and up also has an innate chance with a random ratio;
//! the ratio is `Spells:BaseCritRatio` plus SE_SpellCritDmgIncrease (155) and the largest limit value of
//! SE_CriticalSpellChance. A critical blast is announced ("You deliver a critical blast!"). DoT ticks crit with
//! SE_CriticalDoTChance (273), twice the damage plus SE_DotCritDmgIncrease (375), detrimental spells only.
//! Heals crit with SE_CriticalHealChance (274, instant) or SE_CriticalHealOverTime (319): double, announced
//! ("You perform an exceptional heal!"). The improved damage / improved heal focus effects, the Cleric innate
//! heal focus, the item spell damage / heal amount (`GetExtraSpellAmt`) and the target's heal rate (SE_HealRate,
//! 120) are part of the amount.
//!
//! Also as upstream: the skill damage amounts (`Spells:AllowExtraDmgSkill`, `Character:ItemExtraSkillDamageCalcAsPercent`),
//! the spell's `override_crit_chance`, Improved Harm Touch's sure critical, `Spells:UseClassicHarmTouchDamage`, the
//! legacy mana burn cap (`Spells:LegacyManaburn`, `Spells:LegacyManaburnCap`), the NPC `spellscale`, and a DoT's
//! extra damage (`Spells:DOTsScaleWithSpellDmg`, `Spells:DOTBonusDamageSplitOverDuration`) on a critical tick and a
//! plain one alike.
//!
//! The critical chances and ratios count the caster's worn and focus item effects (`crit_bonus_sum`).

use crate::Server;
use crate::spell_data::SpellData;
use crate::spell_mods::FocusKind;

/// SE_FrenziedDevastation: more spell critical chance
const FRENZIED_DEVASTATION: i32 = 212;
const CRITICAL_SPELL_CHANCE: i32 = 294;
/// SE_SpellCritChance: adds to the same `CriticalSpellChance` bonus as 294 (without its damage limit)
const SPELL_CRIT_CHANCE: i32 = 170;
const SPELL_CRIT_DMG_INCREASE: i32 = 155;
const CRITICAL_DOT_CHANCE: i32 = 273;
const DOT_CRIT_DMG_INCREASE: i32 = 375;
const CRITICAL_HEAL_CHANCE: i32 = 274;
const CRITICAL_HEAL_OVER_TIME: i32 = 319;
const HEAL_RATE: i32 = 120;
/// The focus terms of a spell damage besides the plain damage focus (positive = more damage), see `fc_damage`.
struct FcDamage {
    /// percent of the base: FcDamagePctCrit + Amplify
    pct: i64,
    /// the target's vulnerability, percent of the base
    vuln: i64,
    amt_crit: i64,
    amt: i64,
    /// `GetFcDamageAmtIncoming` of the target
    incoming: i64,
}

const YOU_CRIT_HEAL: u32 = 427;
const YOU_CRIT_BLAST: u32 = 428;
const OTHER_CRIT_HEAL: u32 = 1039;
const OTHER_CRIT_BLAST: u32 = 1040;
/// Chat::SpellCrit
const SPELL_CRIT: u32 = 302;
const CLASS_CLERIC: u8 = 2;
const CLASS_WIZARD: u8 = 12;

/// `IsHarmTouchSpell`: Harm Touch, its upgrade and Improved Harm Touch.
pub(crate) fn is_harm_touch(spell: u16) -> bool {
    matches!(
        spell,
        crate::spells::SPELL_HARM_TOUCH | crate::spells::SPELL_HARM_TOUCH2 | SPELL_IMP_HARM_TOUCH
    )
}

const SPELL_IMP_HARM_TOUCH: u16 = 2774;
const SPELL_MANA_BURN: u16 = 2751;
/// aaSpellCastingFury / aaUnholyTouch (aa.h)
const AA_SPELL_CASTING_FURY: u32 = 92;
const AA_UNHOLY_TOUCH: u32 = 646;

impl Server {
    /// The effect `effect` over the caster's buffs and AAs (`spellbonuses.* + aabonuses.*`).
    pub(crate) fn bonus_sum(&mut self, id: u16, effect: i32) -> i64 {
        self.buff_effect_sum(id, effect).0 + self.aa_effect_sum(id, effect)
    }

    /// [`bonus_sum`](Self::bonus_sum) plus `itembonuses`: a client's worn and focus item effects (the C++
    /// `itembonuses.Critical*` terms; Frenzied Devastation counts its limit value).
    fn crit_bonus_sum(&mut self, id: u16, effect: i32) -> i64 {
        let item: i64 = self.entity.clients.get(&id).map_or(0, |c| {
            c.vitals
                .worn_fx
                .iter()
                .filter(|f| f.id == effect)
                .map(|f| {
                    i64::from(if effect == FRENZIED_DEVASTATION {
                        f.limit
                    } else {
                        f.value
                    })
                })
                .sum()
        });
        self.bonus_sum(id, effect) + item
    }

    /// `Mob::GetDecayEffectValue`: the crit chance of the caster's buffs with `effect` (SE 433 to 435: base value
    /// the chance, limit value the decay per level above the buff's max value) for a spell of its level; an
    /// `int8` as in C++.
    pub(crate) fn decay_effect_value(&self, caster: u16, spell: &SpellData, effect: i32) -> i64 {
        let class = self
            .entity
            .clients
            .get(&caster)
            .map(|c| c.class_)
            .or_else(|| self.entity.npcs.get(&caster).map(|n| n.class_))
            .unwrap_or(0);
        let level = (usize::from(class) % 17)
            .checked_sub(1)
            .and_then(|i| spell.formula.classes.get(i))
            .map_or(0, |&l| i32::from(l));
        let (mut value, mut modifier) = (0i32, 100i32);
        let Some(m) = self.entity.mob_ref(caster) else {
            return 0;
        };
        for b in m.buffs.slots.iter().flatten() {
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if e != effect {
                    continue;
                }
                let chance = sd.formula.base_value[i];
                let decay = sd.limit_value[i];
                let diff = level - sd.formula.max_value[i];
                if diff > 0 && decay > 0 {
                    modifier -= decay * diff;
                    if modifier > 0 {
                        value += chance * modifier / 100;
                    }
                } else {
                    value += chance;
                }
            }
        }
        i64::from(value as i8)
    }

    /// `SpellCritDmgIncNoStack`: the largest limit value of `effect` within each source, the buffs
    /// (`spellbonuses`), the AAs (`aabonuses`) and the worn items (`itembonuses`), and the three added, as
    /// `GetActSpellDamage` adds them.
    fn bonus_limit_max(&self, id: u16, effect: i32) -> i64 {
        let mut buffs = 0i64;
        if let Some(m) = self.entity.mob_ref(id) {
            for b in m.buffs.slots.iter().flatten() {
                if let Some(sd) = self.spells.get(b.row.spell_id) {
                    for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                        if e == effect {
                            buffs = buffs.max(i64::from(sd.limit_value[i]));
                        }
                    }
                }
            }
        }
        let mut aas = 0i64;
        if let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) {
            for (&aa, &(points, _)) in &c.aa.ranks {
                if let Some((_, r)) = z.aa.ability_and_rank(aa, points as i32) {
                    for e in r.effects.iter().filter(|e| e.effect_id == effect) {
                        aas = aas.max(i64::from(e.limit_value));
                    }
                }
            }
        }
        let items = self.entity.clients.get(&id).map_or(0, |c| {
            c.vitals
                .worn_fx
                .iter()
                .filter(|f| f.id == effect)
                .map(|f| i64::from(f.limit))
                .max()
                .unwrap_or(0)
                .max(0)
        });
        buffs + aas + items
    }

    /// `GetAA(rank_id)`: the ranks of an AA the client has (0 for an NPC or none). The AA constants (aa.h) are rank
    /// ids, the client's ranks are kept by ability id: the rank's ability is looked up first (none: 0, as the C++).
    pub(crate) fn aa_ranks_of(&self, id: u16, rank_id: u32) -> i64 {
        let Some(ability) = self
            .zone
            .as_ref()
            .and_then(|z| z.aa.ability_by_rank(rank_id as i32))
            .map(|a| a.id)
        else {
            return 0;
        };
        self.entity
            .clients
            .get(&id)
            .and_then(|c| c.aa.ranks.get(&ability))
            .map_or(0, |r| i64::from(r.0))
    }

    /// The start of `GetActSpellDamage` / `GetActDoTDamage` / `GetActSpellHealing`'s sibling: an NPC caster's
    /// `spellscale` scales the value .
    pub(crate) fn npc_spell_scale(&self, caster: u16, value: i64) -> i64 {
        match self.entity.npcs.get(&caster) {
            Some(n) => {
                // SpellFocusDMG first, then the spell scale
                let value = value + value * i64::from(n.spell_focus.0) / 100;
                if n.npc_type.combat.spell_scale != 0.0 {
                    (value as f32 * n.npc_type.combat.spell_scale / 100.0) as i64
                } else {
                    value
                }
            }
            _ => value,
        }
    }

    /// The start of `GetActSpellHealing` for an NPC caster: `SpellFocusHeal`, then `healscale` (an `int` in the C++)
    pub(crate) fn npc_heal_scale(&self, caster: u16, value: i64) -> i64 {
        match self.entity.npcs.get(&caster) {
            Some(n) => {
                let value = value + value * i64::from(n.spell_focus.1) / 100;
                if n.npc_type.combat.heal_scale != 0.0 {
                    i64::from((value as f32 * n.npc_type.combat.heal_scale / 100.0) as i32)
                } else {
                    value
                }
            }
            _ => value,
        }
    }

    /// `GetSkillDmgAmt(skill)` of the caster (SE 220 and 418, all skills and the skill).
    fn skill_dmg_amt_of(&self, caster: u16, spell: &SpellData) -> i64 {
        let Some(m) = self.spell_mob(caster) else {
            return 0;
        };
        i64::from(
            self.rules
                .f()
                .skill_dmg_amt(&m, spell.formula.skill.max(0) as usize),
        )
    }

    /// `itembonuses.SpellDmg` of a client caster (0 for anyone else).
    fn caster_spell_dmg(&self, caster: u16) -> i64 {
        self.entity.clients.get(&caster).map_or(0, |c| {
            i64::from(crate::bonuses::ItemBonuses::calc(c, &self.rules).spell_dmg)
        })
    }

    /// The item spell damage a spell takes over `base`: `GetExtraSpellAmt` when the level restriction (or the
    /// rule that waives it) lets it through, else 0.
    fn extra_spell_dmg_of(&self, caster: u16, spell: &SpellData, base: i64) -> i64 {
        if !self.entity.clients.contains_key(&caster) || !self.item_amt_applies(caster, spell) {
            return 0;
        }
        let spell_dmg = self.caster_spell_dmg(caster);
        if spell_dmg > 0 {
            self.extra_spell_amt(spell, spell_dmg, base)
        } else {
            0
        }
    }

    /// `Zone::random.Roll(percent)`: a percent chance.
    pub(crate) fn roll_percent(&mut self, percent: i64) -> bool {
        self.zone
            .as_mut()
            .is_some_and(|z| (z.spawns.random.int(0, 99) as i64) < percent)
    }

    /// `Mob::GetExtraSpellAmt`: how much of an item's spell damage / heal amount applies to a spell.
    pub(crate) fn extra_spell_amt(&self, spell: &SpellData, amount: i64, base: i64) -> i64 {
        let as_percent = self.rules.b("Spells:ItemExtraSpellAmtCalcAsPercent");
        if self.rules.b("Spells:FlatItemExtraSpellAmt") {
            return if as_percent {
                base.abs() * amount / 100
            } else {
                amount
            };
        }
        let f = &spell.formula;
        let total = i64::from(f.recast_time.max(f.recovery_time)) + i64::from(f.cast_time);
        let mut amount = if total > 0 && total <= 2500 {
            amount * 25 / 100
        } else if total > 2500 && total < 7000 {
            amount * (167 * ((total - 1000) / 1000)) / 1000
        } else {
            amount * total / 7000
        };
        // confirmed with parsing: at most half of the base
        if amount * 2 > base.abs() {
            amount = base.abs() / 2;
        }
        if as_percent {
            base.abs() * amount / 100
        } else {
            amount
        }
    }

    /// `spells[spell].classes[(GetClass() % 17) - 1] >= GetLevel() - 5` or the rule that waives it.
    pub(crate) fn item_amt_applies(&self, caster: u16, spell: &SpellData) -> bool {
        if spell.no_heal_damage_item_mod {
            return false;
        }
        if self.rules.b("Spells:IgnoreSpellDmgLvlRestriction") {
            return true;
        }
        let Some(c) = self.entity.clients.get(&caster) else {
            return false;
        };
        usize::from(c.class_ % 17)
            .checked_sub(1)
            .and_then(|i| spell.formula.classes.get(i))
            .is_some_and(|&l| i32::from(l) >= i32::from(c.level) - 5)
    }

    fn crit_message(&mut self, caster: u16, heal: bool, value: i64) {
        let (you, other) = if heal {
            (YOU_CRIT_HEAL, OTHER_CRIT_HEAL)
        } else {
            (YOU_CRIT_BLAST, OTHER_CRIT_BLAST)
        };
        let shown = if heal { value } else { -value }.to_string();
        let name = self.clean_name(caster);
        let Some(from) = self.combat_body(caster) else {
            return;
        };
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string_args(SPELL_CRIT, you, &[shown.as_bytes()]);
        }
        if heal {
            for c in self.entity.clients.values_mut() {
                if c.id != caster
                    && crate::combat::dist_squared((&*c).into(), from) <= 100.0 * 100.0
                {
                    c.message_string_args(SPELL_CRIT, other, &[&name, shown.as_bytes()]);
                }
            }
        } else {
            // FilteredMessageCloseString(this, true, 100, SpellCrit, FilterSpellCrits, OTHER_CRIT_BLAST)
            self.filtered_message_close_string(
                caster,
                true,
                100.0,
                SPELL_CRIT,
                crate::filtered_msgs::F_SPELL_CRITS,
                other,
                None,
                &[&name, shown.as_bytes()],
            );
        }
    }

    /// The focus terms of `GetActSpellDamage` / `GetActDoTDamage` besides the plain damage focus. `from_tic`: a
    /// DoT tick (the numhits of the focusing buffs stay).
    fn fc_damage(&mut self, caster: u16, target: u16, spell: &SpellData, tic: bool) -> FcDamage {
        let f = |s: &mut Self, who, k| {
            // the target's foci are told who cast the spell
            i64::from(s.focus_effect_from(who, k, spell, tic, k.targeted().then_some(caster)))
        };
        // Mob::GetVulnerability
        // `GetVulnerability`: the foci stop at -99, the innate mod of the spell's resist type (else of every
        // type) is added past that
        let innate = self.entity.mob_ref(target).map_or(0, |m| {
            let v = m.vulnerability_mod;
            let r = spell.formula.resist_type;
            match if (0..10).contains(&r) {
                v[r as usize]
            } else {
                0
            } {
                0 => v[10],
                x => x,
            }
        });
        let vuln = (f(self, target, FocusKind::Vulnerability)
            + f(self, target, FocusKind::DamagePctIncomingPc))
        .max(-99)
            + i64::from(innate);
        FcDamage {
            pct: f(self, caster, FocusKind::FcDamagePctCrit)
                + f(self, caster, FocusKind::FcAmplifyMod),
            vuln,
            amt_crit: f(self, caster, FocusKind::FcDamageAmtCrit),
            amt: f(self, caster, FocusKind::FcDamageAmt)
                + f(self, caster, FocusKind::FcDamageAmt2)
                + f(self, caster, FocusKind::FcAmplifyAmt),
            incoming: f(self, target, FocusKind::DamageAmtIncoming)
                + f(self, target, FocusKind::DamageAmtIncomingPc),
        }
    }

    /// `Mob::GetActSpellDamage`: the damage (negative) of a direct spell, improved and maybe critical.
    pub(crate) fn act_spell_damage(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
    ) -> i64 {
        if spell.formula.target_type == 6 {
            // ST_Self
            return value;
        }
        let value = self.npc_spell_scale(caster, value);
        let allow_skill_dmg = self.rules.b("Spells:AllowExtraDmgSkill");
        let skill_as_percent = self.rules.b("Character:ItemExtraSkillDamageCalcAsPercent");
        let skill_amt = if allow_skill_dmg {
            self.skill_dmg_amt_of(caster, spell)
        } else {
            0
        };
        let mut value = value;
        if allow_skill_dmg && skill_as_percent && skill_amt > 0 {
            value *= (skill_amt / 100).abs();
        }
        let client_class = self
            .entity
            .clients
            .get(&caster)
            .map(|c| (c.has_class(CLASS_WIZARD), c.level));
        let base = value;
        let manaburn_cap = i64::from(self.rules.i("Spells:LegacyManaburnCap"));
        let legacy_manaburn = self.rules.b("Spells:LegacyManaburn") && spell.id == SPELL_MANA_BURN;
        let mut chance = i64::from(self.rules.i("Spells:BaseCritChance"));
        chance += self.crit_bonus_sum(caster, CRITICAL_SPELL_CHANCE);
        chance += self.crit_bonus_sum(caster, SPELL_CRIT_CHANCE);
        chance += self.crit_bonus_sum(caster, FRENZIED_DEVASTATION);
        let wizard = client_class.is_some_and(|(is_wizard, level)| {
            is_wizard && i32::from(level) >= self.rules.i("Spells:WizCritLevel")
        });
        // `(IsMerc() && GetClass() == CASTERDPS)` in the innate critical's branch (the entry test is not the merc's)
        let merc_wizard = self.entity.npcs.get(&caster).is_some_and(|n| {
            n.merc.is_some()
                && n.class_ == crate::merc_ai::CASTERDPS
                && i32::from(n.level) >= self.rules.i("Spells:WizCritLevel")
        });
        let focus = i64::from(self.focus_effect(caster, FocusKind::Damage, spell));
        let fc = self.fc_damage(caster, target, spell, false);
        let extra = self.extra_spell_dmg_of(caster, spell, base);
        if chance > 0 || wizard {
            let mut ratio = i64::from(self.rules.i("Spells:BaseCritRatio"));
            // Improved Harm Touch is a sure critical with at least one level of Spell Casting Fury and Unholy Touch
            if spell.id == SPELL_IMP_HARM_TOUCH
                && client_class.is_some()
                && self.aa_ranks_of(caster, AA_SPELL_CASTING_FURY) > 0
                && self.aa_ranks_of(caster, AA_UNHOLY_TOUCH) > 0
            {
                chance = 100;
            }
            if spell.override_crit_chance > 0 && chance > i64::from(spell.override_crit_chance) {
                chance = i64::from(spell.override_crit_chance);
            }
            let mut critical = false;
            if self.roll_percent(chance) {
                critical = true;
                ratio += self.crit_bonus_sum(caster, SPELL_CRIT_DMG_INCREASE);
                ratio += self.bonus_limit_max(caster, CRITICAL_SPELL_CHANCE);
            } else if (wizard || merc_wizard)
                && self.roll_percent(i64::from(self.rules.i("Spells:WizCritChance")))
            {
                // the Wizard innate critical: a random ratio, not a set one
                let (lo, hi) = (
                    self.rules.i("Spells:WizardCritMinimumRandomRatio"),
                    self.rules.i("Spells:WizardCritMaximumRandomRatio"),
                );
                ratio += self
                    .zone
                    .as_mut()
                    .map_or(0, |z| i64::from(z.spawns.random.int(lo, hi)));
                critical = true;
            }
            // IsOfClientBot() && Wizard: any level, not only from WizCritLevel
            if client_class.is_some_and(|(is_wizard, _)| is_wizard) {
                ratio += i64::from(self.rules.i("Spells:WizCritRatio"));
            }
            if client_class.is_some() && is_harm_touch(spell.id) {
                ratio += i64::from(self.rules.i("Spells:HarmTouchCritRatio"));
            }
            if critical {
                let mut v = base * ratio / 100;
                if self.rules.b("Spells:UseClassicHarmTouchDamage") {
                    // a Harm Touch over level 40 scales by 30 a level, not the spell file's 10; Unholy Touch adds
                    // 450 a rank to Improved Harm Touch
                    if is_harm_touch(spell.id)
                        && let Some((_, level)) = client_class
                        && level > 40
                    {
                        v -= (i64::from(level) - 40) * 20;
                    }
                    if spell.id == SPELL_IMP_HARM_TOUCH && client_class.is_some() {
                        v -= self.aa_ranks_of(caster, AA_UNHOLY_TOUCH) * 450;
                    }
                }
                v += base * focus / 100;
                v += (base * fc.pct / 100) * ratio / 100;
                v += (base * fc.vuln / 100) * ratio / 100;
                v -= fc.incoming;
                v -= fc.amt_crit * ratio / 100;
                v -= fc.amt;
                if allow_skill_dmg && !skill_as_percent {
                    v -= skill_amt * ratio / 100;
                }
                v -= extra * ratio / 100;
                // legacy mana burn can crit, but is held to the same cap
                if legacy_manaburn && v < -manaburn_cap {
                    v = -manaburn_cap;
                }
                self.crit_message(caster, false, v);
                return v;
            }
        }
        let mut v = base + base * focus / 100 + base * fc.pct / 100 + base * fc.vuln / 100
            - fc.incoming
            - fc.amt_crit
            - fc.amt
            - extra;
        if allow_skill_dmg && !skill_as_percent {
            v -= skill_amt;
        }
        if legacy_manaburn && v < -manaburn_cap {
            v = -manaburn_cap;
        }
        v
    }

    /// `Mob::GetActDoTDamage`: one tick of a DoT (negative), improved and maybe critical.
    pub(crate) fn act_dot_damage(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
    ) -> i64 {
        self.act_dot_damage_ex(caster, spell, value, target, true)
    }

    /// `GetActDoTDamage(.., from_buff_tic)`: the landing of a DoT (`from_tic` false) uses up a hit of the
    /// damage focus that counts it; its ticks do not.
    pub(crate) fn act_dot_damage_ex(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
        from_tic: bool,
    ) -> i64 {
        let value = self.npc_spell_scale(caster, value);
        let allow_skill_dmg = self.rules.b("Spells:AllowExtraDmgSkill");
        let skill_as_percent = self.rules.b("Character:ItemExtraSkillDamageCalcAsPercent");
        let skill_amt = if allow_skill_dmg {
            self.skill_dmg_amt_of(caster, spell)
        } else {
            0
        };
        let mut value = value;
        if allow_skill_dmg && skill_as_percent && skill_amt > 0 {
            value *= (skill_amt / 100).abs();
        }
        let base = value;
        let focus = i64::from(self.focus_effect_ex(caster, FocusKind::Damage, spell, from_tic));
        let fc = self.fc_damage(caster, target, spell, from_tic);
        let mut chance = self.crit_bonus_sum(caster, CRITICAL_DOT_CHANCE)
            + self.decay_effect_value(caster, spell, 433);
        if spell.override_crit_chance > 0 && chance > i64::from(spell.override_crit_chance) {
            chance = i64::from(spell.override_crit_chance);
        }
        // effects.cpp:268 asks goodEffect itself, not IsDetrimentalSpell
        let critical = spell.formula.good_effect == 0 && chance > 0 && self.roll_percent(chance);
        // the crit ratio of the extra amounts (the plain tick counts them once)
        let ratio = if critical {
            200 + self.crit_bonus_sum(caster, DOT_CRIT_DMG_INCREASE)
        } else {
            100
        };
        let mut v = base * ratio / 100
            + (base * focus / 100) * ratio / 100
            + (base * fc.pct / 100) * ratio / 100
            + (base * fc.vuln / 100) * ratio / 100;
        let mut extra = fc.incoming + fc.amt_crit * ratio / 100 + fc.amt;
        if self.rules.b("Spells:DOTsScaleWithSpellDmg") {
            extra += self.extra_spell_dmg_of(caster, spell, base) * ratio / 100;
        }
        if allow_skill_dmg && !skill_as_percent {
            extra += skill_amt * ratio / 100;
        }
        // the extra damage of the whole DoT is split over its ticks
        if self.rules.b("Spells:DOTBonusDamageSplitOverDuration") && extra != 0 {
            let duration = match (self.spell_mob(caster), self.spell_mob(target)) {
                (Some(c), Some(t)) => self.rules.f().calc_buff_duration(
                    &self.rules.formula,
                    spell.id,
                    &spell.formula,
                    &c,
                    &t,
                    0,
                ),
                _ => 0,
            };
            if duration > 0 {
                extra /= i64::from(duration);
            }
        }
        v -= extra;
        v
    }

    /// `Mob::GetActSpellHealing`: the heal (positive) of a direct heal or one tick of a HoT.
    pub(crate) fn act_spell_healing(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
    ) -> i64 {
        self.act_spell_healing_ex(caster, spell, value, target, false)
    }

    /// `GetActSpellHealing(.., from_buff_tic)`: a HoT tick reads the heal foci without using up their hits.
    pub(crate) fn act_spell_healing_ex(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
        from_tic: bool,
    ) -> i64 {
        let mut value = self.npc_heal_scale(caster, value);
        // Spells:AllowExtraDmgSkill: the skill damage amount (SE 220, 418) also adds to heals
        let allow_skill_dmg = self.rules.b("Spells:AllowExtraDmgSkill");
        let skill_as_percent = self.rules.b("Character:ItemExtraSkillDamageCalcAsPercent");
        let skill_amt = if allow_skill_dmg {
            self.skill_dmg_amt_of(caster, spell)
        } else {
            0
        };
        if allow_skill_dmg && skill_as_percent && skill_amt > 0 {
            value *= (skill_amt / 100).abs();
        }
        let base = value;
        let instant = spell.formula.buff_duration < 1;
        let chance = if instant {
            self.crit_bonus_sum(caster, CRITICAL_HEAL_CHANCE)
                + self.decay_effect_value(caster, spell, 434)
        } else {
            self.crit_bonus_sum(caster, CRITICAL_HEAL_OVER_TIME)
                + self.decay_effect_value(caster, spell, 435)
        };
        // the spell's override_crit_chance caps the chance
        let chance = if spell.override_crit_chance > 0 {
            chance.min(i64::from(spell.override_crit_chance))
        } else {
            chance
        };
        let critical = chance > 0 && self.roll_percent(chance);
        let modifier = if critical { 2 } else { 1 };
        // `GetClass() == Class::Cleric`: players and NPCs alike
        let class = self
            .entity
            .clients
            .get(&caster)
            .map(|c| {
                if c.has_class(CLASS_CLERIC) {
                    CLASS_CLERIC
                } else {
                    c.class_
                }
            })
            .or_else(|| self.entity.npcs.get(&caster).map(|n| n.class_));
        if class == Some(CLASS_CLERIC) {
            value += base * i64::from(self.rules.i("Spells:ClericInnateHealFocus")) / 100;
        }
        value +=
            base * i64::from(self.focus_effect_ex(caster, FocusKind::Heal, spell, from_tic)) / 100;
        value += base
            * i64::from(self.focus_effect_ex(caster, FocusKind::FcAmplifyMod, spell, from_tic))
            / 100;
        if instant {
            if allow_skill_dmg && !skill_as_percent {
                value += skill_amt;
            }
            // SPA 393 / 395 (the target's) are added before the critical
            value +=
                base * i64::from(self.focus_effect_from(
                    target,
                    FocusKind::HealPctIncoming,
                    spell,
                    false,
                    Some(caster),
                )) / 100;
            value +=
                base * i64::from(self.focus_effect_from(
                    target,
                    FocusKind::HealPctCritIncoming,
                    spell,
                    false,
                    Some(caster),
                )) / 100;
            value += i64::from(self.focus_effect(caster, FocusKind::FcHealAmtCrit, spell));
        }
        let heal_amt = self.entity.clients.get(&caster).map_or(0, |c| {
            i64::from(crate::bonuses::ItemBonuses::calc(c, &self.rules).heal_amt)
        });
        if instant {
            // SE 396 is added before the critical
            if heal_amt > 0 && self.item_amt_applies(caster, spell) {
                value += self.extra_spell_amt(spell, heal_amt, base);
            }
            // the target's SE_HealRate, after the focus and before the critical
            value += value * self.bonus_sum(target, HEAL_RATE) / 100;
            value *= modifier;
            // SPA 392 and 394 (the target's) are added after the critical
            value += i64::from(self.focus_effect(caster, FocusKind::FcHealAmt, spell));
            value += i64::from(self.focus_effect(caster, FocusKind::FcAmplifyAmt, spell));
            value += i64::from(self.focus_effect_from(
                target,
                FocusKind::HealAmtIncoming,
                spell,
                false,
                Some(caster),
            ));
        } else {
            let mut extra = if allow_skill_dmg && !skill_as_percent {
                skill_amt
            } else {
                0
            };
            if self.rules.b("Spells:HOTsScaleWithHealAmt")
                && heal_amt > 0
                && self.item_amt_applies(caster, spell)
            {
                extra += self.extra_spell_amt(spell, heal_amt, base);
            }
            // Spells:HOTBonusHealingSplitOverDuration: the extra healing of the whole HoT is split over its ticks
            if extra != 0 && self.rules.b("Spells:HOTBonusHealingSplitOverDuration") {
                let duration = match (self.spell_mob(caster), self.spell_mob(target)) {
                    (Some(c), Some(t)) => self.rules.f().calc_buff_duration(
                        &self.rules.formula,
                        spell.id,
                        &spell.formula,
                        &c,
                        &t,
                        0,
                    ),
                    _ => 0,
                };
                if duration > 0 {
                    extra /= i64::from(duration);
                }
            }
            value += extra;
            value *= modifier;
        }
        if critical && instant {
            self.crit_message(caster, true, value);
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_db_repos::tables::spells_new::SpellsNew;

    use super::*;
    use crate::buffs::Buff;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn world(class: u8) -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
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
        c.class_ = class;
        c.level = 30;
        c.max_hp = 500;
        c.set_combat_hp(500);
        let client = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 1000,
                current_hp: 1000,
                level: 30,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        ));
        (s, client, npc)
    }

    fn spell(id: u16, detrimental: bool, duration: u32) -> SpellData {
        let mut n = SpellData::from_row(SpellsNew::default(), id);
        n.formula.effect_id = [254; 12];
        n.formula.detrimental = detrimental;
        n.formula.good_effect = i8::from(!detrimental);
        n.formula.buff_duration = duration;
        n.formula.target_type = 5;
        n.formula.classes = [10; 16];
        n.formula.classes[7] = 255;
        n
    }

    /// A buff of the caster with one effect.
    fn bonus_buff(s: &mut Server, id: u16, effect: i32, base: i32, limit: i32) {
        let mut b = spell(900 + effect as u16, false, 50);
        b.formula.effect_id[0] = effect;
        b.formula.formula[0] = 100;
        b.formula.base_value[0] = base;
        b.limit_value[0] = limit;
        let spell_id = b.id;
        s.spells.insert_for_test(b);
        let buffs = s.buffs_mut(id).unwrap();
        let free = buffs.slots.iter().position(Option::is_none);
        let slot = free.unwrap_or_else(|| {
            buffs.slots.push(None);
            buffs.slots.len() - 1
        });
        buffs.slots[slot] = Some(Buff {
            row: CharacterBuffs {
                spell_id,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    }

    /// The caster's Fc foci: flat damage (286), percent (302) and flat healing (392).
    #[test]
    fn fc_foci_add_to_damage_and_healing() {
        let (mut s, client, _npc) = world(5);
        let nuke = spell(10, true, 0);
        bonus_buff(&mut s, client, 286, 25, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -125);
        bonus_buff(&mut s, client, 302, 10, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -135);
        // Mob:BuffFadeNonPersistDeath takes them off (none is persistent)
        s.quest_mob_set(client, "BuffFadeNonPersistDeath", [0.0; 4]);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -100);
        bonus_buff(&mut s, client, 286, 25, 0);
        bonus_buff(&mut s, client, 302, 10, 0);
        let heal = spell(30, false, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 100);
        bonus_buff(&mut s, client, 392, 30, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 130);
        // a DoT tick takes the flat and percent damage foci too
        let dot = spell(20, true, 10);
        assert_eq!(s.act_dot_damage(client, &dot, -10, client), -10 - 1 - 25);
    }

    /// `Mob:ModVulnerability`: the innate mod of the spell's resist type, else the one for every type (255),
    /// adds to the damage the target takes.
    #[test]
    fn innate_vulnerability_adds_to_incoming_spell_damage() {
        let (mut s, client, npc) = world(5);
        let nuke = spell(10, true, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -100);
        s.quest_mob_set(npc, "ModVulnerability", [255.0, 50.0, 0.0, 0.0]);
        assert_eq!(
            s.quest_mob_get(npc, "GetModVulnerability", [255.0, 0.0]),
            Some(50.0)
        );
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -150);
        let r = f64::from(nuke.formula.resist_type);
        s.quest_mob_set(npc, "ModVulnerability", [r, -20.0, 0.0, 0.0]);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -80);
        s.quest_mob_set(npc, "ModVulnerability", [10.0, 99.0, 0.0, 0.0]);
        assert_eq!(
            s.quest_mob_get(npc, "GetModVulnerability", [10.0, 0.0]),
            Some(0.0)
        );
    }

    /// SE_SpellCritChance (170) is a critical chance of its own: with no base chance a sure one makes a critical.
    #[test]
    fn spell_crit_chance_effect_adds_to_the_critical_chance() {
        let (mut s, client, _npc) = world(5);
        let nuke = spell(10, true, 0);
        bonus_buff(&mut s, client, SPELL_CRIT_DMG_INCREASE, 50, 0);
        // the ratio bonus alone does nothing: no critical
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -100);
        bonus_buff(&mut s, client, SPELL_CRIT_CHANCE, 100, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -150);
    }

    /// `itembonuses.CriticalSpellChance` and `SpellCritDmgIncrease`: worn item effects make a critical and
    /// raise its ratio like buffs. Before, items did nothing for spell crits.
    #[test]
    fn worn_items_add_to_the_spell_critical_chance_and_ratio() {
        let (mut s, client, _npc) = world(5);
        let nuke = spell(10, true, 0);
        let fx = |id: i32, value: i32| crate::spell_bonuses::Fx {
            id,
            value,
            ..Default::default()
        };
        s.entity.clients.get_mut(&client).unwrap().vitals.worn_fx =
            vec![fx(SPELL_CRIT_CHANCE, 100), fx(SPELL_CRIT_DMG_INCREASE, 30)];
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -130);
    }

    /// A critical blast: the ratio is the base plus SE_SpellCritDmgIncrease and the limit value of
    /// SE_CriticalSpellChance; the caster and bystanders are told.
    #[test]
    fn a_critical_blast_uses_the_ratio_and_is_announced() {
        let (mut s, client, _npc) = world(5);
        let nuke = spell(10, true, 0);
        // no chance: plain damage
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -100);
        // a sure critical at the default ratio of 100 percent
        s.rules.set("Spells:BaseCritChance", "100");
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -100);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == YOU_CRIT_BLAST.to_le_bytes())),
            "You deliver a critical blast!"
        );
        // +50 percent from SE_SpellCritDmgIncrease and 20 from a limit of SE_CriticalSpellChance
        bonus_buff(&mut s, client, SPELL_CRIT_DMG_INCREASE, 50, 0);
        bonus_buff(&mut s, client, CRITICAL_SPELL_CHANCE, 0, 20);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -170);
        // a spell cast on the caster itself is left alone
        let mut own = spell(11, true, 0);
        own.formula.target_type = 6;
        assert_eq!(s.act_spell_damage(client, &own, -100, client), -100);
    }

    /// The innate Wizard critical (level 12 and up): a random ratio between the rules' bounds, and the chance
    /// is `Spells:WizCritChance`.
    #[test]
    fn the_wizard_innate_critical_rolls_a_ratio() {
        let (mut s, client, _npc) = world(12);
        s.rules.set("Spells:WizCritChance", "100");
        let nuke = spell(10, true, 0);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..60 {
            let v = s.act_spell_damage(client, &nuke, -1000, client);
            assert!((-1700..=-1200).contains(&v), "ratio 120..170 percent: {v}");
            seen.insert(v);
        }
        assert!(seen.len() > 5, "it varies");
        s.rules.set("Spells:WizCritChance", "0");
        assert_eq!(s.act_spell_damage(client, &nuke, -1000, client), -1000);
    }

    /// `Mob::GetActSpellDamage` (effects.cpp:~116): `Spells:WizCritRatio` is added for every Wizard that crits, also
    /// one below `Spells:WizCritLevel` (a critical from a spell effect). Before, only from the level.
    #[test]
    fn wizard_crit_ratio_counts_below_the_wizard_crit_level() {
        let (mut s, client, _npc) = world(12);
        s.entity.clients.get_mut(&client).unwrap().level = 10;
        s.rules.set("Spells:BaseCritChance", "100");
        s.rules.set("Spells:WizCritRatio", "50");
        let nuke = spell(10, true, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -150);
    }

    /// A DoT tick crits for twice (SE_CriticalDoTChance) plus SE_DotCritDmgIncrease, detrimental only.
    #[test]
    fn dot_ticks_crit_for_double() {
        let (mut s, client, _npc) = world(5);
        let dot = spell(20, true, 10);
        assert_eq!(s.act_dot_damage(client, &dot, -10, client), -10);
        bonus_buff(&mut s, client, CRITICAL_DOT_CHANCE, 100, 0);
        assert_eq!(s.act_dot_damage(client, &dot, -10, client), -20);
        bonus_buff(&mut s, client, DOT_CRIT_DMG_INCREASE, 50, 0);
        assert_eq!(s.act_dot_damage(client, &dot, -10, client), -25);
        // a beneficial spell never crits as a DoT
        let hot = spell(21, false, 10);
        assert_eq!(s.act_dot_damage(client, &hot, -10, client), -10);
    }

    /// Heals: the Cleric innate focus, a critical (instant: SE_CriticalHealChance, over time:
    /// SE_CriticalHealOverTime) doubles, and the target's SE_HealRate counts before it.
    #[test]
    fn heals_crit_and_clerics_get_their_innate_focus() {
        let (mut s, client, _npc) = world(CLASS_CLERIC);
        let heal = spell(30, false, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 105);
        bonus_buff(&mut s, client, HEAL_RATE, 10, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 115);
        bonus_buff(&mut s, client, CRITICAL_HEAL_CHANCE, 100, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 230);
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == YOU_CRIT_HEAL.to_le_bytes())),
            "You perform an exceptional heal!"
        );
        // over time: the over-time chance, no heal rate
        let hot = spell(31, false, 10);
        assert_eq!(s.act_spell_healing(client, &hot, 100, client), 105);
        bonus_buff(&mut s, client, CRITICAL_HEAL_OVER_TIME, 100, 0);
        assert_eq!(s.act_spell_healing(client, &hot, 100, client), 210);
    }

    /// GetActSpellHealing: the spell's `override_crit_chance` caps the heal's crit chance (here 100 -> 1 percent).
    #[test]
    fn a_heals_override_crit_chance_caps_its_crits() {
        let (mut s, client, _npc) = world(CLASS_CLERIC);
        let mut heal = spell(30, false, 0);
        heal.override_crit_chance = 1;
        bonus_buff(&mut s, client, CRITICAL_HEAL_CHANCE, 100, 0);
        let crits = (0..50)
            .filter(|_| s.act_spell_healing(client, &heal, 100, client) > 150)
            .count();
        assert!(crits < 10, "{crits} of 50 crit");
    }

    /// SE 433 to 435: the crit chance of a buff falls by `limit value` percent for every level the spell is above
    /// the buff's max value (`GetDecayEffectValue`).
    #[test]
    fn crit_decay_buffs_add_a_chance_that_falls_with_the_spell_level() {
        let (mut s, client, _npc) = world(CLASS_CLERIC);
        let mut heal = spell(30, false, 0);
        heal.formula.classes[usize::from(CLASS_CLERIC) - 1] = 50;
        assert_eq!(s.decay_effect_value(client, &heal, 434), 0);
        // 30 % at spell level 40, 2 % less per level above: level 50 is 10 over, 80 % of 30
        let mut b = spell(940, false, 50);
        b.formula.effect_id[0] = 434;
        b.formula.formula[0] = 100;
        b.formula.base_value[0] = 30;
        b.formula.max_value[0] = 40;
        b.limit_value[0] = 2;
        s.spells.insert_for_test(b);
        let buffs = s.buffs_mut(client).unwrap();
        buffs.slots.push(Some(Buff {
            row: CharacterBuffs {
                spell_id: 940,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        }));
        assert_eq!(s.decay_effect_value(client, &heal, 434), 24);
        // a spell at or under the max value keeps the full chance
        heal.formula.classes[usize::from(CLASS_CLERIC) - 1] = 40;
        assert_eq!(s.decay_effect_value(client, &heal, 434), 30);
        // another effect id finds nothing
        assert_eq!(s.decay_effect_value(client, &heal, 435), 0);
    }

    /// The item spell damage / heal amount: scaled by the cast time unless the rules make it flat, never more
    /// than half the spell.
    #[test]
    fn extra_spell_amounts_follow_the_cast_time() {
        let (mut s, _client, _npc) = world(5);
        let mut nuke = spell(10, true, 0);
        nuke.formula.cast_time = 2000;
        // total cast time up to 2.5 s: a quarter
        assert_eq!(s.extra_spell_amt(&nuke, 40, -1000), 10);
        nuke.formula.cast_time = 7000;
        assert_eq!(s.extra_spell_amt(&nuke, 40, -1000), 40);
        // at most half of the base
        assert_eq!(s.extra_spell_amt(&nuke, 4000, -1000), 500);
        s.rules.set("Spells:FlatItemExtraSpellAmt", "true");
        assert_eq!(s.extra_spell_amt(&nuke, 40, -1000), 40);
    }

    /// Frenzied Devastation adds to the spell critical chance; an NPC Cleric gets the innate heal focus too.
    #[test]
    fn frenzied_devastation_and_cleric_npcs_count() {
        let (mut s, client, npc) = world(5);
        s.rules.set("Spells:BaseCritChance", "0");
        let nuke = spell(12, true, 0);
        // the ratio is there (limit 100), the chance is not
        bonus_buff(&mut s, client, CRITICAL_SPELL_CHANCE, 0, 100);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -100);
        bonus_buff(&mut s, client, FRENZIED_DEVASTATION, 100, 0);
        assert_eq!(
            s.act_spell_damage(client, &nuke, -100, client),
            -200,
            "a critical now"
        );
        s.entity.npcs.get_mut(&npc).unwrap().class_ = CLASS_CLERIC;
        let heal = spell(30, false, 0);
        assert_eq!(s.act_spell_healing(npc, &heal, 100, npc), 105);
    }

    /// The focus terms of the spell damage: flat (286), percent (302), the target's vulnerability (296) and incoming
    /// flat damage (297), the flat heal foci (392 after the critical, 396 before it) and a DoT tick.
    #[test]
    fn fc_focus_terms_change_damage_and_heals() {
        let (mut s, client, npc) = world(5);
        let nuke = spell(10, true, 0);
        bonus_buff(&mut s, client, 286, 50, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -150);
        bonus_buff(&mut s, client, 302, 10, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -160);
        // the target's buffs: +50 percent taken, 7 more flat
        bonus_buff(&mut s, npc, 296, 50, 0);
        bonus_buff(&mut s, npc, 297, 7, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -217);
        // a DoT tick gets the same terms
        // (the extra damage of the DoT is split over its duration: formula 7 of a level 10 caster, 10 ticks; the
        // field the formulas read was left at level 1 before, which made it one tick)
        let dot = spell(20, true, 10);
        assert_eq!(s.act_dot_damage(client, &dot, -100, npc), -165);
        // a critical applies the ratio to the percent and the crit flat terms only
        s.rules.set("Spells:BaseCritChance", "100");
        s.rules.set("Spells:BaseCritRatio", "200");
        bonus_buff(&mut s, client, 303, 10, 0);
        // 200 + (10% + 50%) * 2 + 7 + 10 * 2 + 50
        assert_eq!(s.act_spell_damage(client, &nuke, -100, npc), -397);
        // heals: 396 before the critical, 392 after it
        let (mut s, client, _npc) = world(5);
        let heal = spell(30, false, 0);
        bonus_buff(&mut s, client, 396, 10, 0);
        bonus_buff(&mut s, client, 392, 5, 0);
        bonus_buff(&mut s, client, CRITICAL_HEAL_CHANCE, 100, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 110 * 2 + 5);
    }

    /// `Spells:LegacyManaburn`: Mana Burn's damage is held to `Spells:LegacyManaburnCap`, a critical blast too.
    #[test]
    fn the_legacy_manaburn_is_capped() {
        let (mut s, client, _npc) = world(5);
        let burn = spell(SPELL_MANA_BURN, true, 0);
        assert_eq!(s.act_spell_damage(client, &burn, -20_000, client), -20_000);
        s.rules.set("Spells:LegacyManaburn", "true");
        assert_eq!(s.act_spell_damage(client, &burn, -20_000, client), -9492);
        s.rules.set("Spells:LegacyManaburnCap", "5000");
        s.rules.set("Spells:BaseCritChance", "100");
        assert_eq!(s.act_spell_damage(client, &burn, -20_000, client), -5000);
        // another spell is not held
        let nuke = spell(10, true, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -20_000, client), -20_000);
    }

    /// `Spells:AllowExtraDmgSkill`: the caster's flat skill damage (SE 220 / 418) is part of the damage, or with
    /// `Character:ItemExtraSkillDamageCalcAsPercent` a multiplier of the base (the whole percent over 100).
    #[test]
    fn the_skill_damage_amount_adds_to_a_spell_when_the_rule_allows() {
        let (mut s, client, _npc) = world(5);
        let mut nuke = spell(10, true, 0);
        nuke.formula.skill = 5;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .mob
            .buffs
            .stats
            .skill_damage_amount[5] = 30;
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -100);
        s.rules.set("Spells:AllowExtraDmgSkill", "true");
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -130);
        // as a percent: 250 percent is a factor of 2
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .mob
            .buffs
            .stats
            .skill_damage_amount[5] = 250;
        s.rules
            .set("Character:ItemExtraSkillDamageCalcAsPercent", "true");
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -200);
    }

    /// `Mob::GetActSpellHealing` (effects.cpp:~436, ~490, ~532): with `Spells:AllowExtraDmgSkill` the skill damage amount
    /// adds to an instant heal and to the extra healing of a HoT, or scales the base as a percent. Before, heals ignored it.
    #[test]
    fn the_skill_damage_amount_adds_to_a_heal_when_the_rule_allows() {
        let (mut s, client, _npc) = world(5);
        let mut heal = spell(12, false, 0);
        heal.formula.skill = 5;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .mob
            .buffs
            .stats
            .skill_damage_amount[5] = 30;
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 100);
        s.rules.set("Spells:AllowExtraDmgSkill", "true");
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 130);
        // a HoT tick: the extra healing of the whole HoT is split over the duration (10 ticks here)
        let mut hot = spell(13, false, 10);
        hot.formula.skill = 5;
        assert_eq!(s.act_spell_healing(client, &hot, 100, client), 103);
        // as a percent: 250 percent is a factor of 2
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .mob
            .buffs
            .stats
            .skill_damage_amount[5] = 250;
        s.rules
            .set("Character:ItemExtraSkillDamageCalcAsPercent", "true");
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 200);
    }

    /// A spell's `override_crit_chance` caps the caster's chance: a sure critical (100) is held to 1 percent.
    #[test]
    fn the_spell_can_cap_the_critical_chance() {
        let (mut s, client, _npc) = world(5);
        s.rules.set("Spells:BaseCritChance", "100");
        s.rules.set("Spells:BaseCritRatio", "200");
        let mut nuke = spell(10, true, 0);
        assert_eq!(s.act_spell_damage(client, &nuke, -100, client), -200);
        nuke.override_crit_chance = 1;
        let plain = (0..300)
            .filter(|_| s.act_spell_damage(client, &nuke, -100, client) == -100)
            .count();
        assert!(plain > 250, "capped at 1 percent: {plain} plain of 300");
    }

    /// A DoT tick's extra damage (a skill amount here) counts on the plain tick too and, with
    /// `Spells:DOTBonusDamageSplitOverDuration`, is split over the DoT's ticks.
    #[test]
    fn a_dot_tick_carries_its_extra_damage_split_over_the_duration() {
        let (mut s, client, npc) = world(5);
        let mut dot = spell(20, true, 10);
        // formula 15: 10 * (level + 10), held to the spell's 10 ticks
        dot.formula.buff_duration_formula = 15;
        dot.formula.valid = true;
        dot.formula.skill = 5;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .mob
            .buffs
            .stats
            .skill_damage_amount[5] = 30;
        s.rules.set("Spells:AllowExtraDmgSkill", "true");
        s.rules
            .set("Spells:DOTBonusDamageSplitOverDuration", "false");
        assert_eq!(s.act_dot_damage(client, &dot, -10, npc), -40);
        s.rules
            .set("Spells:DOTBonusDamageSplitOverDuration", "true");
        // the 30 extra over 10 ticks
        assert_eq!(s.act_dot_damage(client, &dot, -10, npc), -13);
    }

    /// A HoT tick's item heal amount counts on the plain tick and, with
    /// `Spells:HOTBonusHealingSplitOverDuration`, is split over the HoT's ticks.
    #[test]
    fn a_hot_tick_carries_its_extra_healing_split_over_the_duration() {
        let (mut s, client, _npc) = world(5);
        s.entity.clients.get_mut(&client).unwrap().pp.race = 1;
        let mut hot = spell(21, false, 10);
        hot.formula.buff_duration_formula = 15;
        hot.formula.valid = true;
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 1;
        d.HealAmt = 30;
        d.Slots = 0x7f_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        let inst = crate::item_instance::ItemInstance::new(
            Arc::new(d),
            0,
            &mut crate::item_instance::Serials::default(),
        );
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(17, inst);
        s.rules.set("Spells:HOTsScaleWithHealAmt", "true");
        s.rules.set("Spells:IgnoreSpellDmgLvlRestriction", "true");
        s.rules.set("Spells:FlatItemExtraSpellAmt", "true");
        s.rules
            .set("Spells:HOTBonusHealingSplitOverDuration", "false");
        assert_eq!(s.act_spell_healing(client, &hot, 10, client), 40);
        s.rules
            .set("Spells:HOTBonusHealingSplitOverDuration", "true");
        // the 30 extra over 10 ticks
        assert_eq!(s.act_spell_healing(client, &hot, 10, client), 13);
    }

    /// An NPC caster's `spellscale` scales the spell damage.
    #[test]
    fn an_npc_casters_spell_scale_scales_the_damage() {
        let (mut s, _client, npc) = world(5);
        let mut t = (*s.entity.npcs[&npc].npc_type).clone();
        t.combat.spell_scale = 50.0;
        s.entity.npcs.get_mut(&npc).unwrap().npc_type = Arc::new(t);
        let nuke = spell(10, true, 0);
        assert_eq!(s.act_spell_damage(npc, &nuke, -100, npc), -50);
    }
}
