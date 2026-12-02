//! What a spell earns in hate (aggro.cpp `Mob::CheckAggroAmount` and `Mob::CheckHealAggroAmount`,
//! entity.cpp `EntityList::AddHealAggro`, and their calls in spells.cpp `Mob::SpellOnTarget`).
//!
//! A detrimental spell earns hate by its effects, landed or resisted: the damage its formula gives,
//! a "default" amount scaled by the target's health for a slow, a snare, a stun and the like, small
//! fixed amounts for the debuffs. `HateAdded` replaces that sum and `bonushate` is added to it. A
//! beneficial spell earns its caster hate from the NPCs that hate the one it landed on.
//!
//! The hate focus (`focusSpellHateMod`, effect 130) of the caster's items, buffs and AA ranks joins
//! `Aggro:SpellAggroMod`.
//!
//! Not ported: nothing in the port tells a proc's spell from a cast one yet, so `is_proc` is always
//! false where a spell lands.

use eq_formulas::Mob;

use crate::Server;
use crate::combat::FormulaRandom;
use crate::spell_data::SpellData;
use crate::spell_mods::FocusKind;

/// The `Aggro:` rules the two amounts read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AggroRules {
    pub max_scaling_proc: i32,
    pub bard_cap: i32,
    pub pet_mod: i32,
    pub spell_mod: i32,
}

/// The caster and the target of `CheckAggroAmount`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AggroInput {
    pub caster_level: u8,
    /// the caster is a pet with an owner
    pub is_pet: bool,
    pub bard_song: bool,
    pub target_max_hp: i64,
    /// the target hates the caster already, and how much
    pub on_hate_list: bool,
    pub target_hate: i64,
    pub is_proc: bool,
}

/// `Mob::CheckAggroAmount`: `values` are the spell's formula values at the caster's level.
pub(crate) fn aggro_amount(
    spell: &SpellData,
    values: &[i64; 12],
    a: &AggroInput,
    r: &AggroRules,
) -> i64 {
    if spell.no_detrimental_aggro {
        return 0;
    }
    let hate_cap = if a.is_proc && r.max_scaling_proc != -1 {
        i64::from(r.max_scaling_proc)
    } else {
        1200
    };
    let default_aggro = if a.target_max_hp >= 18000 {
        hate_cap
    } else if a.target_max_hp >= 390 {
        // 390 is the first number that gives 26
        a.target_max_hp / 15
    } else {
        25
    };
    let level = i64::from(a.caster_level);
    let mut amount = 0i64;
    let mut non_modified = 0i64;
    let mut dispel = false;
    for (&effect, &val) in spell.formula.effect_id.iter().zip(values) {
        match effect {
            // CurrentHP, CurrentHPOnce
            0 | 79 if val < 0 => amount -= val,
            // MovementSpeed, ArmorClass, ACv2
            3 | 1 | 416 if val < 0 => amount += default_aggro,
            // AttackSpeed, AttackSpeed2, AttackSpeed3
            11 | 98 | 119 if val < 100 => amount += default_aggro,
            // Blind, Stun, Charm, Fear, Mez, Fearstun, SpinTarget, Amnesia, Silence, Destroy
            20 | 21 | 22 | 23 | 31 | 502 | 64 | 191 | 96 | 41 => amount += default_aggro,
            // Root, BardAEDot
            99 | 334 => amount += 10,
            // ATK, the five stats and CHA, the five resists
            2 | 4..=10 | 46..=50 if val < 0 => amount += 10,
            // ResistAll
            111 if val < 0 => amount += 50,
            // AllStats
            159 if val < 0 => amount += 70,
            // Harmony, CastingLevel, MeleeMitigation, the melee chances, MeleeSkillCheck, HitChance,
            // DamageModifier, MinDamageModifier, IncreaseBlockChance, Accuracy and the damage shields
            86 | 112 | 168 | 169 | 172..=177 | 183..=186 | 188 | 216 | 59 | 157 | 121 => {
                amount += level * 2;
            }
            // CurrentMana, ManaRegen_v2, ManaPool, CurrentEndurance
            15 | 417 | 97 | 189 if val < 0 => amount -= val * 2,
            // CancelMagic, DispelDetrimental, DispelBeneficial
            27 | 154 | 209 => dispel = true,
            // InstantHate, ReduceHate
            92 | 321 => non_modified = val,
            _ => {}
        }
    }
    if a.bard_song {
        amount = amount.min(i64::from(r.bard_cap));
    }
    if dispel && a.target_hate < 100 {
        amount += 50;
    }
    // overrides the hate (Tashan), and can be negative
    if spell.hate_added != 0 {
        amount = i64::from(spell.hate_added);
    }
    if a.is_pet && amount > 0 {
        amount = amount * i64::from(r.pet_mod) / 100;
    }
    if !a.on_hate_list && amount > 0 {
        amount = amount * i64::from(r.spell_mod) / 100;
    }
    // the first hate of an NPC gets a bonus of 100 where it is added: a dispel with its own hate
    // does not
    if dispel && spell.hate_added > 0 && !a.on_hate_list {
        amount -= 100;
    }
    amount + i64::from(spell.extra_hate) + non_modified
}

/// The caster and the target of `CheckHealAggroAmount`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HealAggroInput {
    pub is_pet: bool,
    pub bard_song: bool,
    pub target_level: u8,
    /// what the target lacks of its health
    pub heal_possible: i64,
}

/// `Mob::CheckHealAggroAmount`: `values` are the spell's formula values at the caster's level.
pub(crate) fn heal_aggro_amount(
    spell: &SpellData,
    values: &[i64; 12],
    a: &HealAggroInput,
    r: &AggroRules,
) -> i64 {
    let s = &spell.formula;
    let mut amount = 0i64;
    // a rune and a heal over time do not use the 9 of a buff; a hit point buff that heals does
    let mut ignore_default_buff = false;
    for (&effect, &val) in s.effect_id.iter().zip(values) {
        match effect {
            // CurrentHP, PercentalHeal
            0 | 147 => {
                if a.heal_possible == 0 {
                    amount += 1;
                    continue;
                }
                let mut val = val;
                if val > 0 {
                    // what the spell can heal, no more than what was healed, at 3:2
                    val = 2 * val.min(a.heal_possible) / 3;
                    val = val.min(if a.target_level > 50 { 1500 } else { 800 });
                }
                amount += val.max(1);
            }
            // Rune
            55 => {
                amount += val * 2;
                ignore_default_buff = true;
            }
            // HealOverTime
            100 => {
                amount += 10;
                ignore_default_buff = true;
            }
            _ => {}
        }
    }
    if a.is_pet {
        amount = amount * i64::from(r.pet_mod) / 100;
    }
    let buff = s.buff_duration != 0 || s.buff_duration_formula != 0;
    if !ignore_default_buff && buff && !s.detrimental {
        amount = if a.bard_song { 2 } else { 9 };
    }
    // overrides the hate (Healing Splash); a negative one ends as 0
    if spell.hate_added != 0 {
        amount = i64::from(spell.hate_added);
    }
    if amount > 0 {
        amount = amount * i64::from(r.spell_mod) / 100;
    }
    (amount + i64::from(spell.extra_hate)).max(0)
}

impl Server {
    fn aggro_rules(&self) -> AggroRules {
        AggroRules {
            max_scaling_proc: self.rules.i("Aggro:MaxScalingProcAggro"),
            bard_cap: self.rules.i("Aggro:BardAggroCap"),
            pet_mod: self.rules.i("Aggro:PetSpellAggroMod"),
            spell_mod: self.rules.i("Aggro:SpellAggroMod"),
        }
    }

    /// `CalcSpellEffectValue_formula` of each effect at the caster's level.
    fn aggro_values(&mut self, m: &Mob, spell: &SpellData) -> [i64; 12] {
        let s = &spell.formula;
        let f = self.rules.f();
        let mut rng = FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
        std::array::from_fn(|i| {
            f.calc_spell_effect_value_formula(
                m,
                s.formula[i],
                i64::from(s.base_value[i]),
                i64::from(s.max_value[i]),
                i32::from(m.level),
                s,
                0,
                &mut rng,
            )
            .value
        })
    }

    /// a pet that has an owner (`GetOwner() && IsPet()`)
    fn is_owned_pet(&self, id: u16) -> bool {
        self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some())
    }

    /// `Mob::CheckAggroAmount` of the caster `m` for an NPC target.
    pub(crate) fn check_aggro_amount(
        &mut self,
        caster: u16,
        m: &Mob,
        target: u16,
        spell: &SpellData,
        is_proc: bool,
    ) -> i64 {
        let Some(n) = self.entity.npcs.get(&target) else {
            return 0;
        };
        let a = AggroInput {
            caster_level: m.level,
            is_pet: self.is_owned_pet(caster),
            bard_song: crate::bard::is_bard_song(spell),
            target_max_hp: n.max_hp,
            on_hate_list: n.combat.hate.contains(caster),
            target_hate: n.combat.hate.hate_of(caster),
            is_proc,
        };
        let values = self.aggro_values(m, spell);
        let mut rules = self.aggro_rules();
        // GetFocusEffect(focusSpellHateMod) joins Aggro:SpellAggroMod where that modifier counts
        let with = |spell_mod| aggro_amount(spell, &values, &a, &AggroRules { spell_mod, ..rules });
        if with(0) != with(100) {
            rules.spell_mod += self.focus_effect(caster, FocusKind::Hate, spell);
        }
        aggro_amount(spell, &values, &a, &rules)
    }

    /// `Mob::CheckHealAggroAmount` of the caster `m` for the one the spell lands on.
    pub(crate) fn check_heal_aggro_amount(
        &mut self,
        caster: u16,
        m: &Mob,
        target: u16,
        spell: &SpellData,
    ) -> i64 {
        let Some(level) = self.entity.mob_ref(target).map(|t| t.level) else {
            return 0;
        };
        let (hp, max) = self.mob_hp(target).unwrap_or((0, 0));
        let a = HealAggroInput {
            is_pet: self.is_owned_pet(caster),
            bard_song: crate::bard::is_bard_song(spell),
            target_level: level,
            heal_possible: (max - hp).max(0),
        };
        let values = self.aggro_values(m, spell);
        let mut rules = self.aggro_rules();
        let with =
            |spell_mod| heal_aggro_amount(spell, &values, &a, &AggroRules { spell_mod, ..rules });
        if with(0) != with(100) {
            rules.spell_mod += self.focus_effect(caster, FocusKind::Hate, spell);
        }
        heal_aggro_amount(spell, &values, &a, &rules)
    }

    /// `SpellOnTarget`: hate above 0 is added; anything else moves the hate the target has for the
    /// caster, never under 1 (and puts nobody on the list).
    pub(crate) fn spell_aggro(&mut self, caster: u16, target: u16, amount: i64) {
        if amount > 0 {
            self.spell_hate(caster, target, amount, 0);
        } else if let Some(n) = self.entity.npcs.get_mut(&target)
            && n.combat.hate.contains(caster)
        {
            let hate = n.combat.hate.hate_of(caster).saturating_add(amount).max(1);
            n.combat.hate.set_amounts(caster, hate, 0);
        }
    }

    /// `SpellOnTarget` for a beneficial spell that lands: heal aggro for a player's (or their
    /// pet's) spell, when somebody hates the one it lands on.
    pub(crate) fn spell_heal_aggro(
        &mut self,
        caster: u16,
        m: &Mob,
        target: u16,
        spell: &SpellData,
    ) {
        let credited = self.entity.clients.contains_key(&caster) || self.is_owned_pet(caster);
        if !credited
            || !self
                .entity
                .npcs
                .values()
                .any(|n| n.combat.hate.contains(target))
        {
            return;
        }
        let hate = self.check_heal_aggro_amount(caster, m, target, spell);
        self.add_heal_aggro(target, caster, hate);
    }

    /// `EntityList::AddHealAggro`: the NPCs that hate `target` (not the frightened, not pets) come to
    /// hate `caster`, each on a 50% "witness" roll; a stunned or mesmerised one by a quarter.
    pub(crate) fn add_heal_aggro(&mut self, target: u16, caster: u16, hate: i64) {
        // the C++ takes the amount as a uint16
        let hate = i64::from(hate as u16);
        if hate == 0 {
            return;
        }
        let mut npcs: Vec<(u16, bool)> = self
            .entity
            .npcs
            .values_mut()
            .filter(|n| n.combat.hate.contains(target) && !n.is_feared() && n.pet.is_none())
            .map(|n| (n.id, n.mob.held()))
            .collect();
        npcs.sort_unstable();
        for (npc, held) in npcs {
            if self.roll(50) {
                continue;
            }
            let amount = if held && hate > 4 { hate / 4 } else { hate };
            self.spell_hate(caster, npc, amount, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    const RULES: AggroRules = AggroRules {
        max_scaling_proc: 400,
        bard_cap: 40,
        pet_mod: 10,
        spell_mod: 100,
    };

    fn input() -> AggroInput {
        AggroInput {
            caster_level: 50,
            is_pet: false,
            bard_song: false,
            target_max_hp: 3000,
            on_hate_list: false,
            target_hate: 0,
            is_proc: false,
        }
    }

    /// a made-up detrimental spell of the given effects and formula values
    fn spell(effects: &[(i32, i64)]) -> (SpellData, [i64; 12]) {
        let mut s = SpellData::from_row(SpellsNew::default(), 3000);
        s.formula.effect_id = [254; 12];
        s.formula.buff_duration_formula = 0;
        s.formula.buff_duration = 0;
        let mut values = [0; 12];
        for (i, &(effect, value)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            values[i] = value;
        }
        (s, values)
    }

    #[test]
    fn damage_earns_its_formula_value_and_debuffs_their_table_amounts() {
        // a nuke: the damage of its formula
        let (s, v) = spell(&[(0, -420)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 420);
        // a heal part earns nothing
        let (s, v) = spell(&[(0, 420)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 0);
        // a slow and a snare: the default, a fifteenth of the target's health
        let (s, v) = spell(&[(11, 70), (3, -40)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 400);
        // a haste is not a slow
        let (s, v) = spell(&[(11, 130)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 0);
        // root 10, a strength debuff 10, resist all 50, all stats 70
        let (s, v) = spell(&[(99, 0), (4, -20), (111, -30), (159, -10)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 140);
        // a melee chance debuff: twice the caster's level; a mana drain: twice the mana
        let (s, v) = spell(&[(172, -5), (15, -30)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 160);
    }

    #[test]
    fn the_default_amount_follows_the_health_of_the_target() {
        let (s, v) = spell(&[(21, 1)]);
        let at = |hp| {
            aggro_amount(
                &s,
                &v,
                &AggroInput {
                    target_max_hp: hp,
                    ..input()
                },
                &RULES,
            )
        };
        assert_eq!(at(100), 25);
        assert_eq!(at(389), 25);
        assert_eq!(at(390), 26);
        assert_eq!(at(17_999), 1199);
        assert_eq!(at(18_000), 1200);
        assert_eq!(at(1_000_000), 1200);
        // a proc is capped by the rule
        let proc = AggroInput {
            target_max_hp: 50_000,
            is_proc: true,
            ..input()
        };
        assert_eq!(aggro_amount(&s, &v, &proc, &RULES), 400);
    }

    #[test]
    fn hate_added_replaces_and_bonus_hate_adds() {
        let (mut s, v) = spell(&[(0, -500), (50, -30)]);
        s.hate_added = 30;
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 30);
        s.extra_hate = 400;
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 430);
        // a negative override stays negative (a hate reducer)
        s.hate_added = -200;
        s.extra_hate = 0;
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), -200);
        // InstantHate and ReduceHate are added as they are
        let (s, v) = spell(&[(92, 700)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 700);
        let (s, v) = spell(&[(321, -350)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), -350);
        // and a spell flagged for no aggro earns none
        let (mut s, v) = spell(&[(0, -500)]);
        s.no_detrimental_aggro = true;
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 0);
    }

    #[test]
    fn dispels_songs_pets_and_the_spell_aggro_rule() {
        // a dispel: 50 while the target hates the caster by less than 100
        let (s, v) = spell(&[(27, 4)]);
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 50);
        let known = AggroInput {
            on_hate_list: true,
            target_hate: 100,
            ..input()
        };
        assert_eq!(aggro_amount(&s, &v, &known, &RULES), 0);
        // a dispel with its own hate gives the first-hate bonus of 100 back
        let (mut s, v) = spell(&[(27, 4)]);
        s.hate_added = 150;
        assert_eq!(aggro_amount(&s, &v, &input(), &RULES), 50);
        assert_eq!(aggro_amount(&s, &v, &known, &RULES), 150);
        // a bard's song is capped
        let (s, v) = spell(&[(0, -300)]);
        let song = AggroInput {
            bard_song: true,
            ..input()
        };
        assert_eq!(aggro_amount(&s, &v, &song, &RULES), 40);
        // a pet's spell earns a tenth
        let pet = AggroInput {
            is_pet: true,
            ..input()
        };
        assert_eq!(aggro_amount(&s, &v, &pet, &RULES), 30);
        // Aggro:SpellAggroMod only counts for the first hate
        let half = AggroRules {
            spell_mod: 50,
            ..RULES
        };
        assert_eq!(aggro_amount(&s, &v, &input(), &half), 150);
        assert_eq!(aggro_amount(&s, &v, &known, &half), 300);
    }

    fn heal_input() -> HealAggroInput {
        HealAggroInput {
            is_pet: false,
            bard_song: false,
            target_level: 60,
            heal_possible: 10_000,
        }
    }

    #[test]
    fn heals_earn_two_thirds_of_what_they_heal_with_a_cap() {
        let (mut s, v) = spell(&[(0, 900)]);
        s.formula.detrimental = false;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 600);
        // no more than what the target lacked
        let scratched = HealAggroInput {
            heal_possible: 300,
            ..heal_input()
        };
        assert_eq!(heal_aggro_amount(&s, &v, &scratched, &RULES), 200);
        // a heal on someone at full health: 1
        let full = HealAggroInput {
            heal_possible: 0,
            ..heal_input()
        };
        assert_eq!(heal_aggro_amount(&s, &v, &full, &RULES), 1);
        // capped at 1500 for a target over 50 and 800 at 50 and under
        let (mut s, v) = spell(&[(0, 6000)]);
        s.formula.detrimental = false;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 1500);
        let low = HealAggroInput {
            target_level: 50,
            ..heal_input()
        };
        assert_eq!(heal_aggro_amount(&s, &v, &low, &RULES), 800);
        // a pet's heal: a tenth
        let pet = HealAggroInput {
            is_pet: true,
            ..heal_input()
        };
        assert_eq!(heal_aggro_amount(&s, &v, &pet, &RULES), 150);
    }

    #[test]
    fn buffs_runes_and_heals_over_time() {
        // a beneficial buff: 9, a bard's song 2
        let (mut s, v) = spell(&[(4, 20)]);
        s.formula.detrimental = false;
        s.formula.buff_duration_formula = 3;
        s.formula.buff_duration = 20;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 9);
        let song = HealAggroInput {
            bard_song: true,
            ..heal_input()
        };
        assert_eq!(heal_aggro_amount(&s, &v, &song, &RULES), 2);
        // a hit point buff that heals is still a buff
        s.formula.effect_id[1] = 0;
        let mut healing = v;
        healing[1] = 500;
        assert_eq!(heal_aggro_amount(&s, &healing, &heal_input(), &RULES), 9);
        // a rune: twice its strength; a heal over time: 10
        let (mut s, v) = spell(&[(55, 120)]);
        s.formula.detrimental = false;
        s.formula.buff_duration_formula = 3;
        s.formula.buff_duration = 20;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 240);
        let (mut s, v) = spell(&[(100, 80)]);
        s.formula.detrimental = false;
        s.formula.buff_duration_formula = 3;
        s.formula.buff_duration = 20;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 10);
        // HateAdded replaces, a negative one ends as 0, bonushate adds
        s.hate_added = 75;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 75);
        s.hate_added = -75;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 0);
        s.extra_hate = 100;
        assert_eq!(heal_aggro_amount(&s, &v, &heal_input(), &RULES), 25);
    }
}
