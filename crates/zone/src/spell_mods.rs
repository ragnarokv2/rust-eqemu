//! Spell modifiers that ride on buffs and worn items: runes (Mob::RuneAbsorb), damage shields
//! (Mob::DamageShield) and the item focus effects (Mob::GetFocusEffect / CalcFocusEffect).
//!
//! Runes: a buff with SE_Rune (55) absorbs melee damage and one with SE_AbsorbMagicAtt (78) absorbs spell
//! damage, in slot order, until its value is used up; the emptied buff fades. Damage shields: SE_DamageShield
//! (59, a negative base value) and the worn items' damage shield hurt whoever hits the wearer in melee.
//! Focus effects: the worn items' focus spells (`Focus.Effect`) improve a cast: SE_ImprovedDamage (124, 461),
//! SE_ImprovedHeal (125), SE_IncreaseSpellHaste (127, cast time), SE_IncreaseSpellDuration (128),
//! SE_IncreaseRange (129) and SE_ReduceManaCost (132), restricted by the limit effects 134-144; the best item
//! wins (the most negative for a reduction).
//!
//! Not ported: spell and AA focus effects, the focus effects of augments, `SpellCritChance` /
//! `CriticalSpellChance` critical spells (nothing computes them: eq-formulas has only the melee critical
//! hit), rune messages, damage shield messages and their packet, the `DOT` rune (`dot_rune`), the hit
//! counters (`numhits`), damage shield `SE_DamageShield` from AA, reflected damage shields of NPC spells.

use eq_formulas::Mob;
use eq_formulas::spells::focus;

use crate::Server;
use crate::buffs::Buff;
use crate::combat::FormulaRandom;
use crate::item_data::ItemDataExt;
use crate::spell_data::SpellData;

const RUNE: i32 = 55;
const DAMAGE_SHIELD: i32 = 59;
const REVERSE_DS: i32 = 121;
const SPELL_DAMAGE_SHIELD: i32 = 157;
const DS_MITIGATION_AMOUNT: i32 = 467;
const DS_MITIGATION_PERCENT: i32 = 468;
/// Chat::DamageShield
const DAMAGE_SHIELD_COLOR: u32 = 329;
/// OTHER_HIT_NONMELEE
const OTHER_HIT_NONMELEE: u32 = 434;
const ABSORB_MAGIC: i32 = 78;

const IMPROVED_DAMAGE: i32 = 124;
const IMPROVED_HEAL: i32 = 125;
const INCREASE_SPELL_HASTE: i32 = 127;
const INCREASE_SPELL_DURATION: i32 = 128;
const INCREASE_RANGE: i32 = 129;
const REDUCE_MANA_COST: i32 = 132;
const IMPROVED_DAMAGE2: i32 = 461;
const FF_OVERRIDE_NOT_FOCUSABLE: i32 = 460;
/// Chat::FocusEffect
const FOCUS_EFFECT_COLOR: u32 = 333;

/// The kinds of focus a cast asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusKind {
    Damage,
    Heal,
    Haste,
    Duration,
    Range,
    ManaCost,
}

impl FocusKind {
    fn effects(self) -> &'static [i32] {
        match self {
            FocusKind::Damage => &[IMPROVED_DAMAGE, IMPROVED_DAMAGE2],
            FocusKind::Heal => &[IMPROVED_HEAL],
            FocusKind::Haste => &[INCREASE_SPELL_HASTE],
            FocusKind::Duration => &[INCREASE_SPELL_DURATION],
            FocusKind::Range => &[INCREASE_RANGE],
            FocusKind::ManaCost => &[REDUCE_MANA_COST],
        }
    }

    /// `CanFocusUseRandomEffectivenessByType`
    fn random_effectiveness(self) -> bool {
        matches!(
            self,
            FocusKind::Damage | FocusKind::Heal | FocusKind::ManaCost
        )
    }

    /// The eqstr of the "your item ..." message (`Mob::GetFocusEffect`); `used` = the focus gave something.
    fn message(self, used: bool) -> u32 {
        match self {
            FocusKind::Haste => 12444,
            FocusKind::ManaCost => 1230,
            FocusKind::Duration => 1236,
            FocusKind::Damage if used => 1235,
            FocusKind::Damage => 1234,
            FocusKind::Range => 1231,
            FocusKind::Heal if used => 1232,
            FocusKind::Heal => 1233,
        }
    }
}

/// One effect slot of a focus spell or an AA rank: effect id, base value, limit value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusEff {
    pub id: i32,
    pub base: i32,
    pub limit: i32,
}

/// The effects of a spell as focus effects.
pub fn spell_effs(s: &SpellData) -> Vec<FocusEff> {
    (0..s.formula.effect_id.len())
        .map(|i| FocusEff {
            id: s.formula.effect_id[i],
            base: s.formula.base_value[i],
            limit: s.formula.max_value[i],
        })
        .collect()
}

/// Who the focus is for: the caster's class / race and the level the target spell has for that class.
#[derive(Clone, Copy, Debug)]
pub struct FocusWho {
    /// the target spell's level for the caster's class (255 = no such level); None = an NPC (no level limits)
    pub level: Option<i32>,
    pub class: u8,
    pub race: u16,
    /// `spell_level <= Character:MaxLevel || !Character:ItemCastsUseFocus`: a level over the focus's
    /// cap reduces it
    pub level_cap_applies: bool,
}

const LIMIT_MANA_MIN: i32 = 348;
const LIMIT_SPELL_GROUP: i32 = 385;
const LIMIT_MANA_MAX: i32 = 391;
const LIMIT_CLASS: i32 = 411;
const LIMIT_RACE: i32 = 412;
const LIMIT_CASTING_SKILL: i32 = 414;

/// Corresponds to `Mob::PassLimitClass`: the class bit of the limit (a Bard is bit 8 here, 7 on items).
fn pass_limit_class(classes: i32, class: u8) -> bool {
    if class > 16 {
        return false;
    }
    let want = u32::from(class) + 1;
    let mut c = classes as u32;
    for current in 1..=16u32 {
        if c % 2 == 1 && current == want {
            return true;
        }
        c >>= 1;
    }
    false
}

/// The limit effects of a focus (CalcFocusEffect's switch, before the value): `Some(level modifier in
/// percent)` when `target` is allowed, None when a limit fails. `effs` are the effects of the focus spell
/// (or one AA rank); the include limits (resist, target, effect, spell, group, skill) pass when any of
/// one kind matches, the exclude limits (a negative value) fail on a match.
pub fn focus_limits(effs: &[FocusEff], target: &SpellData, who: &FocusWho) -> Option<i32> {
    let t = &target.formula;
    // include limits of one kind: (exists, found)
    let mut inc = [(false, false); 6];
    let mut level_modifier = 100;
    let instant = t.buff_duration == 0;
    for e in effs {
        let base = e.base;
        let mut include = |slot: usize, hit: bool| {
            inc[slot].0 = true;
            inc[slot].1 |= hit;
        };
        match e.id {
            134 => {
                if let Some(level) = who.level {
                    let diff = level - base;
                    if diff > 0 && who.level_cap_applies {
                        if e.limit > 0 {
                            level_modifier -= e.limit * diff;
                            if level_modifier < 1 {
                                return None;
                            }
                        } else {
                            return None;
                        }
                    }
                }
            }
            135 => {
                if base > 0 {
                    include(0, t.resist_type == base);
                } else if t.resist_type == -base {
                    return None;
                }
            }
            136 => {
                if base > 0 {
                    include(1, t.target_type == base);
                } else if t.target_type == -base {
                    return None;
                }
            }
            137 => {
                let has = |x: i32| t.effect_id.contains(&x);
                if base > 0 {
                    include(2, has(base));
                } else if has(-base) {
                    return None;
                }
            }
            138 => {
                // 0 = detrimental only, 1 = beneficial only
                if (base == 0) != t.detrimental {
                    return None;
                }
            }
            139 => {
                if base > 0 {
                    include(3, i32::from(target.id) == base);
                } else if i32::from(target.id) == -base {
                    return None;
                }
            }
            140 if i64::from(t.buff_duration) < i64::from(base) => return None,
            141 => {
                // 0 = not on instant spells, 1 = only on instant spells
                if (base == 1) != instant {
                    return None;
                }
            }
            142 if who.level.is_some_and(|level| level < base) => return None,
            143 if i64::from(t.cast_time) < i64::from(base) => return None,
            144 if i64::from(t.cast_time) > i64::from(base) => return None,
            LIMIT_MANA_MIN if t.mana < base => return None,
            LIMIT_MANA_MAX if t.mana > base => return None,
            LIMIT_SPELL_GROUP => {
                if base < 0 {
                    if -base == target.spell_group {
                        return None;
                    }
                } else {
                    include(4, base == target.spell_group);
                }
            }
            LIMIT_CASTING_SKILL => {
                if base < 0 {
                    if -base == t.skill {
                        return None;
                    }
                } else {
                    include(5, base == t.skill);
                }
            }
            LIMIT_CLASS if !pass_limit_class(base, who.class) => return None,
            LIMIT_RACE if base != i32::from(who.race) => return None,
            _ => {}
        }
    }
    if inc.iter().any(|&(exists, found)| exists && !found) {
        return None;
    }
    Some(level_modifier)
}

/// Do the limit effects (134-144 ...) of a focus spell allow `target`? `level` is the caster's level of the
/// target spell.
pub fn focus_allows(focus: &SpellData, target: &SpellData, level: i32) -> bool {
    let who = FocusWho {
        level: Some(level),
        class: 0,
        race: 0,
        level_cap_applies: true,
    };
    // class / race limits need the caster: tests of the other limits pass none
    let effs: Vec<FocusEff> = spell_effs(focus)
        .into_iter()
        .filter(|e| e.id != LIMIT_CLASS && e.id != LIMIT_RACE)
        .collect();
    focus_limits(&effs, target, &who).is_some()
}

/// `GetFocusRandomEffectivenessValue`: the best focus takes the limit (or the base), others roll.
fn random_effectiveness_value(
    base: i32,
    limit: i32,
    best_focus: bool,
    rng: impl FnOnce(i32, i32) -> i32,
) -> i32 {
    if best_focus {
        return if limit != 0 { limit } else { base };
    }
    if limit == 0 || base == limit {
        return base;
    }
    rng(base, limit)
}

impl Server {
    /// One random int from the zone's generator (0 base without a zone).
    fn focus_rng(&mut self, lo: i32, hi: i32) -> i32 {
        self.zone
            .as_mut()
            .map_or(lo, |z| z.spawns.random.int(lo, hi))
    }

    /// `CalcFocusEffect` / `CalcAAFocus` for the effects of one focus: its value for `kind` when the
    /// limits pass.
    fn calc_focus(
        &mut self,
        kind: FocusKind,
        effs: &[FocusEff],
        target: &SpellData,
        who: &FocusWho,
        best_focus: bool,
        aa: bool,
    ) -> i32 {
        if target.not_focusable && !effs.iter().any(|e| e.id == FF_OVERRIDE_NOT_FOCUSABLE) {
            return 0;
        }
        let Some(level_modifier) = focus_limits(effs, target, who) else {
            return 0;
        };
        let mut value = 0i32;
        for e in effs {
            if !kind.effects().contains(&e.id) {
                continue;
            }
            match kind {
                FocusKind::Damage | FocusKind::Heal | FocusKind::ManaCost if !aa => {
                    // Spells:UseClassicSpellFocus (default off) rolls 1..base instead
                    value = if self.rules.b("Spells:UseClassicSpellFocus") {
                        if best_focus {
                            e.base
                        } else {
                            self.focus_rng(1, e.base)
                        }
                    } else {
                        random_effectiveness_value(e.base, e.limit, best_focus, |a, b| {
                            self.focus_rng(a, b)
                        })
                    };
                }
                FocusKind::ManaCost => value = e.base,
                _ => {
                    if e.base > value {
                        value = e.base;
                    }
                }
            }
        }
        (i64::from(value) * i64::from(level_modifier) / 100) as i32
    }

    /// Mob::GetFocusEffect for a client: the best value of `kind` over the worn items and their
    /// augments (the item that gave it is named in a message), the caster's buffs and its AAs, added
    /// up. A bard song takes only the duration focus.
    pub(crate) fn focus_effect(&mut self, caster: u16, kind: FocusKind, spell: &SpellData) -> i32 {
        if crate::bard::is_bard_song(spell) && kind != FocusKind::Duration {
            return 0;
        }
        let Some(c) = self.entity.clients.get(&caster) else {
            return 0;
        };
        let class = c.class_;
        let level = usize::from(class)
            .checked_sub(1)
            .and_then(|i| spell.formula.classes.get(i))
            .map_or(255, |&l| i32::from(l));
        let who = FocusWho {
            level: Some(level),
            class,
            race: c.race,
            level_cap_applies: level <= self.rules.i("Character:MaxLevel")
                || !self.rules.b("Character:ItemCastsUseFocus"),
        };
        // the worn items' focus spells (and those of their augments), with the item's name
        let mut item_foci: Vec<(u16, Vec<u8>)> = vec![];
        if !self.rules.b("Items:DisableSpellFocusEffects") {
            for inst in c.items.inv.worn.values() {
                let name = inst.item.name().into_bytes();
                let id = { inst.item.Focus.Effect };
                if id > 1 {
                    item_foci.push((id as u16, name.clone()));
                }
                for i in 0..6u8 {
                    if let Some(a) = inst.augment(i) {
                        let id = { a.item.Focus.Effect };
                        if id > 1 {
                            item_foci.push((id as u16, name.clone()));
                        }
                    }
                }
            }
        }
        // the caster's buffs
        let buff_foci: Vec<u16> = c
            .buffs
            .slots
            .iter()
            .flatten()
            .map(|b| b.row.spell_id)
            .filter(|&id| id > 1)
            .collect();
        let aa_ranks: Vec<Vec<FocusEff>> = match self.zone.as_ref().map(|z| z.aa.clone()) {
            Some(data) => {
                c.aa.ranks
                    .iter()
                    .filter_map(|(&id, &(points, _))| data.ability_and_rank(id, points as i32))
                    .filter(|(_, r)| !r.effects.is_empty())
                    .map(|(_, r)| {
                        r.effects
                            .iter()
                            .map(|e| FocusEff {
                                id: e.effect_id,
                                base: e.base_value,
                                limit: e.limit_value,
                            })
                            .collect()
                    })
                    .collect()
            }
            None => vec![],
        };
        // LiveLikeFocusEffects: the best focus is picked without rolling, then rolled once
        let rand_effectiveness =
            self.rules.b("Spells:LiveLikeFocusEffects") && kind.random_effectiveness();

        let pick = |s: &mut Server,
                    foci: &[(u16, Option<Vec<u8>>)]|
         -> (i32, Option<(u16, Option<Vec<u8>>)>) {
            let mut real = 0i32;
            let mut used: Option<(u16, Option<Vec<u8>>)> = None;
            for (id, name) in foci {
                let Some(fs) = s.spells.get(*id).cloned() else {
                    continue;
                };
                let v = s.calc_focus(
                    kind,
                    &spell_effs(&fs),
                    spell,
                    &who,
                    rand_effectiveness,
                    false,
                );
                if (v > 0 && real >= 0 && v > real) || (v < 0 && v < real) {
                    real = v;
                    used = Some((*id, name.clone()));
                }
            }
            if rand_effectiveness && real != 0 {
                if let Some((id, _)) = &used {
                    if let Some(fs) = s.spells.get(*id).cloned() {
                        real = s.calc_focus(kind, &spell_effs(&fs), spell, &who, false, false);
                    }
                }
            }
            (real, used)
        };
        let items: Vec<(u16, Option<Vec<u8>>)> =
            item_foci.into_iter().map(|(i, n)| (i, Some(n))).collect();
        let (total_items, used_item) = pick(self, &items);
        let buffs: Vec<(u16, Option<Vec<u8>>)> = buff_foci.into_iter().map(|i| (i, None)).collect();
        let (total_buffs, _) = pick(self, &buffs);
        // "Your <item> feels alive with power."
        if let Some((_, Some(name))) = used_item
            && (rand_effectiveness || total_items != 0)
        {
            let string = kind.message(total_items != 0);
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string_args(FOCUS_EFFECT_COLOR, string, &[&name]);
            }
        }
        // AAs: the best (largest, or most negative) of the ranks
        let mut total_aa = 0i32;
        for effs in &aa_ranks {
            let v = self.calc_focus(kind, effs, spell, &who, false, true);
            if (v > 0 && total_aa >= 0 && v > total_aa) || (v < 0 && v < total_aa) {
                total_aa = v;
            }
        }
        total_items + total_buffs + total_aa
    }

    /// The caster's `Mob` for casting `spell`: the focus inputs the formulas read (cast time, duration, range, mana cost).
    pub(crate) fn spell_mob_for(&mut self, id: u16, spell: &SpellData) -> Option<Mob> {
        let mut m = self.spell_mob(id)?;
        if m.is_client {
            m.focus[focus::SPELL_HASTE] = i64::from(self.focus_effect(id, FocusKind::Haste, spell));
            m.focus[focus::SPELL_DURATION] =
                i64::from(self.focus_effect(id, FocusKind::Duration, spell));
            m.focus[focus::RANGE] = i64::from(self.focus_effect(id, FocusKind::Range, spell));
            m.focus[focus::MANA_COST] =
                i64::from(self.focus_effect(id, FocusKind::ManaCost, spell));
        }
        Some(m)
    }

    /// The SE_Rune / SE_AbsorbMagicAtt amounts of a new buff (`melee_rune`, `magic_rune`).
    pub(crate) fn init_buff_runes(&mut self, buff: &mut Buff, spell: &SpellData, target: &Mob) {
        let Some(z) = self.zone.as_mut() else { return };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        for (i, &e) in spell.formula.effect_id.iter().enumerate() {
            if e == RUNE || e == ABSORB_MAGIC {
                let v =
                    crate::buffs::value(self.rules.f(), target, &spell.formula, i, buff, &mut rng)
                        .max(0) as u32;
                if e == RUNE {
                    buff.row.melee_rune = v;
                } else {
                    buff.row.magic_rune = v;
                }
            }
        }
    }

    /// Mob::RuneAbsorb: the damage left after the runes took their share. `magic` = a spell hit.
    pub(crate) fn rune_absorb(&mut self, target: u16, damage: i64, magic: bool) -> i64 {
        if damage <= 0 {
            return damage;
        }
        let Some(buffs) = self.buffs_mut(target) else {
            return damage;
        };
        let mut left = damage;
        let mut faded = vec![];
        for (slot, b) in buffs.slots.iter_mut().enumerate() {
            let Some(b) = b else { continue };
            let rune = if magic {
                &mut b.row.magic_rune
            } else {
                &mut b.row.melee_rune
            };
            if *rune == 0 || left <= 0 {
                continue;
            }
            let take = left.min(i64::from(*rune));
            *rune -= take as u32;
            left -= take;
            if *rune == 0 && b.row.melee_rune == 0 && b.row.magic_rune == 0 {
                faded.push(slot);
            }
        }
        for slot in faded {
            self.fade_spell_buff(target, slot);
        }
        left
    }

    /// Mob::DamageShield: what the defender's buffs and items hurt an attacker with, and the spell it is
    /// credited to.
    /// The sum of effect `effect` over the buffs of `id` (`spellbonuses.*`) and the spell that gave the
    /// last of it.
    pub(crate) fn buff_effect_sum(&mut self, id: u16, effect: i32) -> (i64, Option<u16>) {
        let Some(mob) = self.spell_mob(id) else {
            return (0, None);
        };
        let mut total = 0i64;
        let mut last = None;
        if let Some(z) = self.zone.as_mut() {
            let Some(m) = self.entity.mob_ref(id) else {
                return (0, None);
            };
            let mut rng = FormulaRandom(z.spawns.random.as_mut());
            for b in m.buffs.slots.iter().flatten() {
                let Some(sd) = self.spells.get(b.row.spell_id) else {
                    continue;
                };
                for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                    if e == effect {
                        total +=
                            crate::buffs::value(self.rules.f(), &mob, &sd.formula, i, b, &mut rng);
                        last = Some(b.row.spell_id);
                    }
                }
            }
        }
        (total, last)
    }

    /// The sum of the base values of effect `effect` over the AA ranks of a client (`aabonuses.*`).
    pub(crate) fn aa_effect_sum(&self, id: u16, effect: i32) -> i64 {
        let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) else {
            return 0;
        };
        c.aa.ranks
            .iter()
            .filter_map(|(&aa, &(points, _))| z.aa.ability_and_rank(aa, points as i32))
            .flat_map(|(_, r)| r.effects.iter())
            .filter(|e| e.effect_id == effect)
            .map(|e| i64::from(e.base_value))
            .sum()
    }

    /// `GetDamageShieldType`: the damage shield packet type of a spell (there is no `damageshieldtypes`
    /// table here: the guess from the resist type).
    fn damage_shield_type(&self, spell: Option<u16>) -> u32 {
        const DS_DECAY: u32 = 244;
        const DS_TORMENT: u32 = 247;
        const DS_BURN: u32 = 248;
        const DS_THORNS: u32 = 249;
        match spell
            .and_then(|s| self.spells.get(s))
            .map(|s| s.formula.resist_type)
        {
            Some(3) => DS_TORMENT,
            Some(2) => DS_BURN,
            Some(5) => DS_DECAY,
            _ => DS_THORNS,
        }
    }

    /// `Mob::DamageShield(attacker, spell_ds)` for `defender` who was hit by `attacker`: the damage
    /// shield (spell buffs, with AA and worn item shields added to a spell's, less the attacker's
    /// mitigation) hurts the attacker, a positive one heals them, and the attacker's reverse damage shield
    /// hurts them too. `spell_ds` is the SE_SpellDamageShield feedback of a detrimental spell.
    pub(crate) async fn damage_shield(&mut self, defender: u16, attacker: u16, spell_ds: bool) {
        if defender == attacker
            || self.combat_body(defender).is_none()
            || self.combat_body(attacker).is_none()
        {
            return;
        }
        let item = |s: &Server, id: u16| {
            s.entity
                .clients
                .get(&id)
                .map(|c| crate::bonuses::ItemBonuses::calc(c, &s.rules))
        };
        let (mut ds, spell, mut rev_ds, rev_spell);
        if !spell_ds {
            let (d, sp) = self.buff_effect_sum(defender, DAMAGE_SHIELD);
            let (r, rsp) = self.buff_effect_sum(attacker, REVERSE_DS);
            (ds, spell, rev_ds, rev_spell) = (d, sp, r, rsp);
        } else {
            let (d, _) = self.buff_effect_sum(defender, SPELL_DAMAGE_SHIELD);
            // (the worn items' spell damage shield comes from item spell effects: not ported)
            ds = d + self.aa_effect_sum(defender, SPELL_DAMAGE_SHIELD);
            // "you are burned"
            (spell, rev_ds, rev_spell) = (Some(2166), 0, None);
        }
        if ds == 0 && rev_ds == 0 {
            return;
        }
        let spell_id = spell.unwrap_or(0);
        if ds < 0 {
            if !spell_ds {
                // the AA shield adds to it, a worn +damage shield only works with a shield spell
                ds += self.aa_effect_sum(defender, DAMAGE_SHIELD);
                ds -= item(self, defender).map_or(0, |b| i64::from(b.damage_shield));
                let amount = self.aa_effect_sum(attacker, DS_MITIGATION_AMOUNT)
                    + self.buff_effect_sum(attacker, DS_MITIGATION_AMOUNT).0;
                ds -= amount;
                if ds >= 0 {
                    return;
                }
                let mut percent = item(self, attacker).map_or(0, |b| i64::from(b.ds_mitigation));
                percent -= self.aa_effect_sum(attacker, DS_MITIGATION_PERCENT)
                    + self.buff_effect_sum(attacker, DS_MITIGATION_PERCENT).0;
                ds -= ds * percent / 100;
            }
            self.apply_spell_damage(defender, attacker, -ds, spell_id, true)
                .await;
            // the damage shield packet to everybody near the shield
            if let Some(from) = self.combat_body(defender) {
                let name = self.clean_name(defender);
                let kind = self.damage_shield_type(spell);
                let packet = eq_rof2::structs::emu::CombatDamage_Struct {
                    target: attacker,
                    source: defender,
                    r#type: kind as u8,
                    spellid: 0,
                    damage: ds as u32,
                    force: 0.0,
                    hit_heading: 0.0,
                    hit_pitch: 0.0,
                    special: 0,
                };
                let range = self.rules.i("Range:DamageMessages") as f32;
                for c in self.entity.clients.values_mut() {
                    if crate::combat::dist_squared((&*c).into(), from) < range * range {
                        c.queue(
                            eq_rof2::ops::OP_Damage,
                            eq_rof2::pod::bytes(&packet).to_vec(),
                        );
                    }
                }
                // "<defender> was hit by non-melee for N points of damage."
                if let Some(c) = self.entity.clients.get_mut(&attacker) {
                    c.message_string_args(
                        DAMAGE_SHIELD_COLOR,
                        OTHER_HIT_NONMELEE,
                        &[&name, (-ds).to_string().as_bytes()],
                    );
                }
            }
        } else if ds > 0 && !spell_ds {
            // a positive shield heals the attacker
            self.spell_hit_points(defender, attacker, ds, spell_id, true)
                .await;
        }
        // the reverse damage shield is on the attacker: the defender hits them back
        if rev_ds < 0 {
            rev_ds = -rev_ds;
            self.apply_spell_damage(
                defender,
                attacker,
                rev_ds,
                rev_spell.unwrap_or(0xFFFF),
                true,
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn sp(id: u16) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.effect_id = [254; 12];
        s
    }

    fn focus_spell(limits: &[(i32, i32)]) -> SpellData {
        let mut f = sp(500);
        for (i, (e, b)) in limits.iter().enumerate() {
            f.formula.effect_id[i] = *e;
            f.formula.base_value[i] = *b;
        }
        f
    }

    #[test]
    fn focus_limits_follow_calc_focus_effect() {
        let mut nuke = sp(10);
        nuke.formula.detrimental = true;
        nuke.formula.resist_type = 2; // fire
        nuke.formula.target_type = 5;
        nuke.formula.effect_id[0] = 0;
        nuke.formula.cast_time = 3000;
        nuke.formula.buff_duration = 0;
        // max level 60: a level 61 spell is out; 2 (fire) included: cold is out; detrimental only
        assert!(focus_allows(
            &focus_spell(&[(134, 60), (135, 2), (138, 0)]),
            &nuke,
            60
        ));
        assert!(!focus_allows(&focus_spell(&[(134, 60)]), &nuke, 61));
        assert!(!focus_allows(&focus_spell(&[(135, 3)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(135, -2)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(138, 1)]), &nuke, 10));
        // target types: one of the included ones must match
        assert!(focus_allows(&focus_spell(&[(136, 4), (136, 5)]), &nuke, 10));
        assert!(!focus_allows(
            &focus_spell(&[(136, 4), (136, 6)]),
            &nuke,
            10
        ));
        // instant (no duration): 141 = 1 allows only instants, 0 excludes them
        assert!(focus_allows(&focus_spell(&[(141, 1)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(141, 0)]), &nuke, 10));
        // cast time window and effects
        assert!(focus_allows(
            &focus_spell(&[(143, 2000), (144, 4000)]),
            &nuke,
            10
        ));
        assert!(!focus_allows(&focus_spell(&[(143, 3500)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(137, 15)]), &nuke, 10));
        assert!(focus_allows(&focus_spell(&[(137, -15)]), &nuke, 10));
        assert!(!focus_allows(&focus_spell(&[(139, 11)]), &nuke, 10));
        assert!(focus_allows(&focus_spell(&[(139, 10)]), &nuke, 10));
    }

    use std::sync::Arc;

    use crate::buffs::Buff;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    use eq_formulas::combat::DamageHitInfo;

    fn world() -> (Server, u16, u16) {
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
        c.class_ = 5;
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

    fn put_buff(s: &mut Server, id: u16, spell: u16, f: impl FnOnce(&mut CharacterBuffs)) {
        let mut row = CharacterBuffs {
            spell_id: spell,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        f(&mut row);
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
    }

    fn hit(damage: i64) -> DamageHitInfo {
        DamageHitInfo {
            damage_done: damage,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn runes_soak_melee_then_fade() {
        let (mut s, client, npc) = world();
        put_buff(&mut s, client, 900, |r| r.melee_rune = 30);
        s.apply_melee_damage(npc, client, &hit(20)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            500,
            "the rune took it all"
        );
        assert_eq!(
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .melee_rune,
            10
        );
        s.apply_melee_damage(npc, client, &hit(25)).await;
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            485,
            "10 absorbed, 15 through"
        );
        assert!(
            s.entity.clients[&client].buffs.slots[0].is_none(),
            "an empty rune fades"
        );
        // a magic rune does not stop melee, and the melee rune does not stop spells
        put_buff(&mut s, client, 901, |r| r.magic_rune = 100);
        s.apply_melee_damage(npc, client, &hit(5)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 480);
        s.apply_spell_damage(npc, client, 40, 777, true).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 480);
        assert_eq!(
            s.entity.clients[&client].buffs.slots[0]
                .as_ref()
                .unwrap()
                .row
                .magic_rune,
            60
        );
    }

    #[tokio::test]
    async fn a_damage_shield_hurts_the_melee_attacker() {
        let (mut s, client, npc) = world();
        let mut ds = sp(902);
        ds.formula.effect_id[0] = DAMAGE_SHIELD;
        ds.formula.formula[0] = 100;
        ds.formula.base_value[0] = -7;
        ds.formula.buff_duration = 50;
        s.spells.insert_for_test(ds);
        put_buff(&mut s, client, 902, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.clients[&client].combat_hp(), 490);
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 993,
            "the attacker took the shield"
        );
        // a spell does not trigger the shield
        s.apply_spell_damage(npc, client, 10, 777, true).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 993);
    }

    fn ds_spell(id: u16, effect: i32, base: i32, resist: i32) -> SpellData {
        let mut ds = sp(id);
        ds.formula.effect_id[0] = effect;
        ds.formula.formula[0] = 100;
        ds.formula.base_value[0] = base;
        ds.formula.buff_duration = 50;
        ds.formula.resist_type = resist;
        ds
    }

    fn damage_packets(s: &Server, id: u16) -> Vec<eq_rof2::structs::emu::CombatDamage_Struct> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Damage)
            .filter_map(|(_, b)| eq_rof2::pod::read(b).ok())
            .collect()
    }

    /// The shield sends OP_Damage (type from the spell: burn for fire) and the "was hit by non-melee"
    /// line, before a killing hit too; a shield that is only a worn item's does nothing.
    #[tokio::test]
    async fn the_damage_shield_packet_message_and_killing_hits() {
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 2));
        put_buff(&mut s, client, 902, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        let ds: Vec<_> = damage_packets(&s, client)
            .into_iter()
            .filter(|p| p.spellid == 0 && p.source == client)
            .collect();
        assert_eq!(ds.len(), 1, "one damage shield packet");
        assert_eq!(
            (ds[0].target, ds[0].r#type, ds[0].damage as i32),
            (npc, 248, -7)
        );
        // the shield answers a hit that kills the wearer too (Mob::Damage runs it first)
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
        put_buff(&mut s, npc, 902, |_| {});
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 5;
        s.apply_melee_damage(client, npc, &hit(10)).await;
        assert!(!s.entity.npcs.contains_key(&npc) || s.entity.npcs[&npc].current_hp <= 0);
        assert_eq!(
            s.entity.clients[&client].combat_hp(),
            493,
            "the killer took the shield"
        );
        // a +damage shield on an item without a shield spell does nothing
        let (mut s, client, npc) = world();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9100;
        d.Slots = 0x7f_ffff;
        d.DamageShield = 5;
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(
                2,
                ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
            );
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000);
    }

    /// A reverse damage shield is on the attacker; a positive shield heals the attacker; the attacker's
    /// mitigation reduces the shield (amount, then percent).
    #[tokio::test]
    async fn reverse_shields_healing_shields_and_mitigation() {
        let (mut s, client, npc) = world();
        s.spells.insert_for_test(ds_spell(903, REVERSE_DS, -9, 0));
        put_buff(&mut s, npc, 903, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp, 991,
            "the reverse shield hurt its own wearer"
        );
        // healing shield
        let (mut s, client, npc) = world();
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 900;
        s.spells
            .insert_for_test(ds_spell(904, DAMAGE_SHIELD, 20, 0));
        put_buff(&mut s, client, 904, |_| {});
        s.apply_melee_damage(npc, client, &hit(10)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 920);
        // mitigation: 3 off the amount (-7 + 3 = -4), then 50 percent
        let (mut s, client, npc) = world();
        s.spells
            .insert_for_test(ds_spell(902, DAMAGE_SHIELD, -7, 0));
        put_buff(&mut s, client, 902, |_| {});
        s.spells
            .insert_for_test(ds_spell(905, DS_MITIGATION_AMOUNT, -3, 0));
        s.spells
            .insert_for_test(ds_spell(906, DS_MITIGATION_PERCENT, -50, 0));
        let b = s.buffs_mut(npc).unwrap();
        b.slots.resize_with(4, || None);
        for (i, sid) in [(0usize, 905u16), (1, 906)] {
            b.slots[i] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: sid,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        }
        s.apply_melee_damage(npc, client, &hit(10)).await;
        // 7 - 3 = 4, and the percent buff (-50 means 50 percent less): 4 - 4 * 50 / 100... the sign of the
        // percent is the C++'s: ds_mitigation = item - spell percent = 0 - (-50) = 50; DS -= DS * 50 / 100
        assert_eq!(s.entity.npcs[&npc].current_hp, 1000 - 2);
    }

    #[test]
    fn worn_focus_items_improve_the_matching_casts_only() {
        let (mut s, client, _npc) = world();
        let mut focus = sp(600);
        focus.formula.effect_id[0] = IMPROVED_DAMAGE;
        focus.formula.base_value[0] = 20;
        focus.formula.effect_id[1] = 138; // detrimental spells only
        focus.formula.base_value[1] = 0;
        s.spells.insert_for_test(focus);
        let mut cost = sp(601);
        cost.formula.effect_id[0] = REDUCE_MANA_COST;
        cost.formula.base_value[0] = 10;
        s.spells.insert_for_test(cost);
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9001;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = 600;
        let c = s.entity.clients.get_mut(&client).unwrap();
        c.items.inv.put_item(
            2,
            ItemInstance::new(Arc::new(d), 0, &mut Serials::default()),
        );
        let mut d2: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d2.ID = 9002;
        d2.Slots = 0x7f_ffff;
        d2.Focus.Effect = 601;
        c.items.inv.put_item(
            3,
            ItemInstance::new(Arc::new(d2), 0, &mut Serials::default()),
        );
        let mut nuke = sp(10);
        nuke.formula.detrimental = true;
        nuke.formula.classes = [10; 16];
        nuke.formula.classes[7] = 255;
        let mut heal = sp(11);
        heal.formula.classes = [10; 16];
        heal.formula.classes[7] = 255;
        heal.formula.detrimental = false;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &nuke), 20);
        assert_eq!(
            s.focus_effect(client, FocusKind::Damage, &heal),
            0,
            "limited to detrimental"
        );
        assert_eq!(s.focus_effect(client, FocusKind::ManaCost, &nuke), 10);
        assert_eq!(s.focus_effect(client, FocusKind::Haste, &nuke), 0);
        // the formulas read them from the caster's Mob
        let m = s.spell_mob_for(client, &nuke).unwrap();
        assert_eq!(m.focus[focus::MANA_COST], 10);
    }

    fn worn(s: &mut Server, client: u16, slot: i16, id: u32, focus: i32, aug_focus: i32) {
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = id;
        d.Slots = 0x7f_ffff;
        d.Focus.Effect = focus;
        let mut inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        if aug_focus != 0 {
            let mut a: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
            a.ID = id + 1;
            a.Focus.Effect = aug_focus;
            inst.put_augment(
                0,
                ItemInstance::new(Arc::new(a), 0, &mut Serials::default()),
            );
        }
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .items
            .inv
            .put_item(slot, inst);
    }

    fn focus_of(id: u16, effect: i32, base: i32, limit: i32) -> SpellData {
        let mut f = sp(id);
        f.formula.effect_id[0] = effect;
        f.formula.base_value[0] = base;
        f.formula.max_value[0] = limit;
        f
    }

    fn nuke() -> SpellData {
        let mut n = sp(10);
        n.formula.detrimental = true;
        n.formula.classes = [10; 16];
        n.formula.classes[7] = 255; // not a bard song
        n
    }

    /// Item, augment, buff and AA foci add up (GetFocusEffect: realTotal + realTotal2 + realTotal3), the item
    /// is named in the "feels alive with power" message.
    #[test]
    fn item_augment_buff_and_aa_foci_add_up() {
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(600, IMPROVED_DAMAGE, 20, 0));
        s.spells
            .insert_for_test(focus_of(601, IMPROVED_DAMAGE, 9, 0));
        s.spells
            .insert_for_test(focus_of(602, IMPROVED_DAMAGE, 7, 0));
        // the item's own focus (20) loses to its augment's focus: the best of them counts
        worn(&mut s, client, 2, 9001, 600, 601);
        put_buff(&mut s, client, 602, |_| {});
        // AA ability 10, rank 100 carries a damage focus
        use eq_db_repos::tables::{aa_ability::AaAbility, aa_rank_effects::AaRankEffects};
        let data = crate::aa::AaData::from_rows(
            vec![AaAbility {
                id: 10,
                first_rank_id: 100,
                classes: 65535,
                ..Default::default()
            }],
            vec![crate::aa_tests::rank(100, 1, 1, -1)],
            vec![AaRankEffects {
                rank_id: 100,
                slot: 1,
                effect_id: IMPROVED_DAMAGE,
                base1: 3,
                base2: 0,
            }],
            vec![],
        );
        s.zone.as_mut().unwrap().aa = Arc::new(data);
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .aa
            .ranks
            .insert(10, (1, 0));
        assert_eq!(
            s.focus_effect(client, FocusKind::Damage, &nuke()),
            20 + 7 + 3
        );
        let c = s.entity.clients.get_mut(&client).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == 1235u32.to_le_bytes())),
            "the item's message (ALIVE_WITH_POWER)"
        );
        // an augment alone
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(601, IMPROVED_HEAL, 11, 0));
        worn(&mut s, client, 2, 9001, 0, 601);
        let mut heal = nuke();
        heal.formula.detrimental = false;
        assert_eq!(s.focus_effect(client, FocusKind::Heal, &heal), 11);
    }

    /// A focus limited by a maximum level loses `limit` percent per level over it (lvlModifier),
    /// `not_focusable` spells get nothing unless the focus overrides it, a base and a limit roll between.
    #[test]
    fn focus_level_modifier_not_focusable_and_rolls() {
        let (mut s, client, _) = world();
        let mut f = focus_of(600, IMPROVED_DAMAGE, 20, 0);
        f.formula.effect_id[1] = 134; // max level 8, 5 percent less per level over
        f.formula.base_value[1] = 8;
        f.formula.max_value[1] = 5;
        s.spells.insert_for_test(f);
        worn(&mut s, client, 2, 9001, 600, 0);
        let mut at = |level: u8| {
            let mut n = nuke();
            n.formula.classes = [level; 16];
            n.formula.classes[7] = 255;
            s.focus_effect(client, FocusKind::Damage, &n)
        };
        assert_eq!(at(8), 20);
        assert_eq!(at(10), 20 * 90 / 100, "two levels over: 90 percent");
        assert_eq!(at(40), 0, "30 percent... 160 percent off: nothing left");
        // not_focusable
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(600, IMPROVED_DAMAGE, 20, 0));
        worn(&mut s, client, 2, 9001, 600, 0);
        let mut n = nuke();
        n.not_focusable = true;
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 0);
        let mut over = focus_of(601, IMPROVED_DAMAGE, 20, 0);
        over.formula.effect_id[1] = FF_OVERRIDE_NOT_FOCUSABLE;
        over.formula.base_value[1] = 1;
        s.spells.insert_for_test(over);
        worn(&mut s, client, 3, 9003, 601, 0);
        assert_eq!(s.focus_effect(client, FocusKind::Damage, &n), 20);
        // improved heal rolls between base and limit like damage does
        let (mut s, client, _) = world();
        s.spells
            .insert_for_test(focus_of(600, IMPROVED_HEAL, 10, 30));
        worn(&mut s, client, 2, 9001, 600, 0);
        let mut heal = nuke();
        heal.formula.detrimental = false;
        let rolls: Vec<i32> = (0..40)
            .map(|_| s.focus_effect(client, FocusKind::Heal, &heal))
            .collect();
        assert!(rolls.iter().all(|r| (10..=30).contains(r)));
        assert!(
            rolls.iter().min() != rolls.iter().max(),
            "it varies: {rolls:?}"
        );
    }
}
