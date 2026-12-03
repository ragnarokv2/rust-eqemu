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
//! The other focus effects in the amounts: FcDamagePctCrit (302), Fc_Amplify_Mod / Amt (507, 508), the flat
//! damage of FcDamageAmt (286, 462) and FcDamageAmtCrit (303), the flat healing of FcHealAmt (392) and
//! FcHealAmtCrit (396), and the focuses of the mob the spell lands on: its vulnerability (296, 483), the flat
//! damage it takes more of (297, 484) and the healing it takes more of (393, 394, 395). An NPC's `spellscale`
//! and `healscale` scale what it casts.
//!
//! Not ported: `Spells:AllowExtraDmgSkill` skill damage amounts, the innate vulnerability of an NPC (quest
//! calls and `npc_spells_effects`), `override_crit_chance`, the decay effects (433-435), an NPC's
//! `SpellFocusDMG` / `SpellFocusHeal` (set by quests), `Spells:DOTsScaleWithSpellDmg`, the filters of the
//! crit messages.

use crate::Server;
use crate::spell_data::SpellData;
use crate::spell_mods::FocusKind;

/// The focus effects in a spell's damage: percents and flat amounts (both positive for more damage).
struct DamageFocus {
    /// ImprovedDamage and ImprovedDamage2: percents a critical does not multiply
    improved: [i64; 2],
    /// FcDamagePctCrit, Fc_Amplify_Mod and the target's vulnerability: percents a critical multiplies
    scaled: [i64; 3],
    /// the target's flat amounts (297, 484)
    incoming: i64,
    /// FcDamageAmtCrit: a flat amount a critical multiplies
    amt_crit: i64,
    /// FcDamageAmt, FcDamageAmt2, Fc_Amplify_Amt
    amt: i64,
}

/// SE_FrenziedDevastation: more spell critical chance
const FRENZIED_DEVASTATION: i32 = 212;
const CRITICAL_SPELL_CHANCE: i32 = 294;
const SPELL_CRIT_DMG_INCREASE: i32 = 155;
const CRITICAL_DOT_CHANCE: i32 = 273;
const DOT_CRIT_DMG_INCREASE: i32 = 375;
const CRITICAL_HEAL_CHANCE: i32 = 274;
const CRITICAL_HEAL_OVER_TIME: i32 = 319;
const HEAL_RATE: i32 = 120;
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

impl Server {
    /// The effect `effect` over the caster's buffs and AAs (`spellbonuses.* + aabonuses.*`).
    pub(crate) fn bonus_sum(&mut self, id: u16, effect: i32) -> i64 {
        self.buff_effect_sum(id, effect).0 + self.aa_effect_sum(id, effect)
    }

    /// The largest limit value of `effect` over the buffs and AAs (`SpellCritDmgIncNoStack`).
    fn bonus_limit_max(&self, id: u16, effect: i32) -> i64 {
        let mut best = 0i64;
        if let Some(m) = self.entity.mob_ref(id) {
            for b in m.buffs.slots.iter().flatten() {
                if let Some(sd) = self.spells.get(b.row.spell_id) {
                    for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                        if e == effect {
                            best = best.max(i64::from(sd.limit_value[i]));
                        }
                    }
                }
            }
        }
        if let (Some(c), Some(z)) = (self.entity.clients.get(&id), self.zone.as_ref()) {
            for (&aa, &(points, _)) in &c.aa.ranks {
                if let Some((_, r)) = z.aa.ability_and_rank(aa, points as i32) {
                    for e in r.effects.iter().filter(|e| e.effect_id == effect) {
                        best = best.max(i64::from(e.limit_value));
                    }
                }
            }
        }
        best
    }

    /// `Zone::random.Roll(percent)`: a percent chance.
    pub(crate) fn roll_percent(&mut self, percent: i64) -> bool {
        self.zone
            .as_mut()
            .is_some_and(|z| (z.spawns.random.int(0, 99) as i64) < percent)
    }

    /// `Mob::GetExtraSpellAmt`: how much of an item's spell damage / heal amount applies to a spell.
    fn extra_spell_amt(&self, spell: &SpellData, amount: i64, base: i64) -> i64 {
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
    fn item_amt_applies(&self, caster: u16, spell: &SpellData) -> bool {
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
        for c in self.entity.clients.values_mut() {
            if c.id == caster {
                c.message_string_args(SPELL_CRIT, you, &[shown.as_bytes()]);
            } else if crate::combat::dist_squared((&*c).into(), from) <= 100.0 * 100.0 {
                c.message_string_args(SPELL_CRIT, other, &[&name, shown.as_bytes()]);
            }
        }
    }

    /// One focus of `who` for `spell`; on a buff tick the buff behind it counts no hit.
    fn focus_of(&mut self, who: u16, kind: FocusKind, spell: &SpellData, tick: bool) -> i64 {
        i64::from(if tick {
            self.focus_effect_uncounted(who, kind, spell)
        } else {
            self.focus_effect(who, kind, spell)
        })
    }

    /// The focuses `kinds` of `who` for `spell`, in order, from its focus sources gathered once.
    fn foci<const N: usize>(
        &mut self,
        who: u16,
        kinds: [FocusKind; N],
        spell: &SpellData,
        tick: bool,
    ) -> [i64; N] {
        let Some(src) = self.focus_sources_of(who, spell) else {
            return [0; N];
        };
        kinds.map(|kind| i64::from(self.focus_from(who, &src, kind, spell, !tick)))
    }

    /// The focus effects in a spell's damage, in the order `GetActSpellDamage` asks for them. The
    /// target's: `Mob::GetVulnerability` (FcSpellVulnerability 296 and
    /// Fc_Spell_Damage_Pct_IncomingPC 483, which do not take off more than 99 percent) and
    /// `GetFcDamageAmtIncoming` (297, 484).
    fn damage_focus(
        &mut self,
        caster: u16,
        spell: &SpellData,
        target: Option<u16>,
        tick: bool,
    ) -> DamageFocus {
        use FocusKind as K;
        let [damage, damage2, pct_crit, amplify] = self.foci(
            caster,
            [K::Damage, K::Damage2, K::DamagePctCrit, K::AmplifyMod],
            spell,
            tick,
        );
        let [vulnerability, pct_pc, amt_in, amt_in_pc] = match target {
            Some(target) => self.foci(
                target,
                [
                    K::Vulnerability,
                    K::DamagePctIncomingPc,
                    K::DamageAmtIncoming,
                    K::DamageAmtIncomingPc,
                ],
                spell,
                tick,
            ),
            None => [0; 4],
        };
        let [amt_crit, amt, amt2, amplify_amt] = self.foci(
            caster,
            [K::DamageAmtCrit, K::DamageAmt, K::DamageAmt2, K::AmplifyAmt],
            spell,
            tick,
        );
        DamageFocus {
            improved: [damage, damage2],
            scaled: [pct_crit, amplify, (vulnerability + pct_pc).max(-99)],
            incoming: amt_in + amt_in_pc,
            amt_crit,
            amt: amt + amt2 + amplify_amt,
        }
    }

    /// An NPC's `spellscale` (or `healscale`): the percent of the amount it does.
    fn npc_scaled(&self, caster: u16, value: i64, heal: bool) -> i64 {
        let scale = self.entity.npcs.get(&caster).map_or(0.0, |n| {
            if heal {
                n.npc_type.heal_scale
            } else {
                n.npc_type.spell_scale
            }
        });
        if scale != 0.0 {
            (value as f32 * scale / 100.0) as i64
        } else {
            value
        }
    }

    /// `Mob::GetActSpellDamage` without a target: no focus of the mob it lands on.
    #[cfg(test)]
    pub(crate) fn act_spell_damage(&mut self, caster: u16, spell: &SpellData, value: i64) -> i64 {
        self.act_spell_damage_on(caster, spell, value, None)
    }

    /// `Mob::GetActSpellDamage`: the damage (negative) of a direct spell, improved and maybe critical.
    pub(crate) fn act_spell_damage_on(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: Option<u16>,
    ) -> i64 {
        if spell.formula.target_type == 6 {
            // ST_Self
            return value;
        }
        let value = self.npc_scaled(caster, value, false);
        let client_class = self
            .entity
            .clients
            .get(&caster)
            .map(|c| (c.has_class(CLASS_WIZARD), c.level));
        let base = value;
        let mut chance = i64::from(self.rules.i("Spells:BaseCritChance"));
        chance += self.bonus_sum(caster, CRITICAL_SPELL_CHANCE);
        chance += self.bonus_sum(caster, FRENZIED_DEVASTATION);
        let wizard = client_class.is_some_and(|(is_wizard, level)| {
            is_wizard && i32::from(level) >= self.rules.i("Spells:WizCritLevel")
        });
        let extra = if client_class.is_some() && self.item_amt_applies(caster, spell) {
            let spell_dmg = self.entity.clients.get(&caster).map_or(0, |c| {
                i64::from(crate::bonuses::ItemBonuses::calc(c, &self.rules).spell_dmg)
            });
            if spell_dmg > 0 {
                self.extra_spell_amt(spell, spell_dmg, base)
            } else {
                0
            }
        } else {
            0
        };
        if chance > 0 || wizard {
            let mut ratio = i64::from(self.rules.i("Spells:BaseCritRatio"));
            let mut critical = false;
            if self.roll_percent(chance) {
                critical = true;
                ratio += self.bonus_sum(caster, SPELL_CRIT_DMG_INCREASE);
                ratio += self.bonus_limit_max(caster, CRITICAL_SPELL_CHANCE);
            } else if wizard && self.roll_percent(i64::from(self.rules.i("Spells:WizCritChance"))) {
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
            if wizard {
                ratio += i64::from(self.rules.i("Spells:WizCritRatio"));
            }
            if client_class.is_some() && is_harm_touch(spell.id) {
                ratio += i64::from(self.rules.i("Spells:HarmTouchCritRatio"));
            }
            if critical {
                let f = self.damage_focus(caster, spell, target, false);
                let mut v = base * ratio / 100;
                for pct in f.improved {
                    v += base * pct / 100;
                }
                for pct in f.scaled {
                    v += (base * pct / 100) * ratio / 100;
                }
                v -= f.incoming;
                v -= f.amt_crit * ratio / 100;
                v -= f.amt;
                v -= extra * ratio / 100;
                self.crit_message(caster, false, v);
                return v;
            }
        }
        let f = self.damage_focus(caster, spell, target, false);
        let mut v = base;
        for pct in f.improved.into_iter().chain(f.scaled) {
            v += base * pct / 100;
        }
        v - f.incoming - f.amt_crit - f.amt - extra
    }

    /// `Mob::GetActReflectedSpellDamage`: the damage (negative) of a reflected spell, from the spell's
    /// base damage and the damage percent of the reflect effect, without the focus effects of who
    /// reflects it; their items' spell damage counts "with no level limitation".
    pub(crate) fn act_reflected_spell_damage(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        effectiveness: i32,
    ) -> i64 {
        let base = value;
        let mut value = value * i64::from(effectiveness) / 100;
        if !spell.no_heal_damage_item_mod {
            let spell_dmg = self.entity.clients.get(&caster).map_or(0, |c| {
                i64::from(crate::bonuses::ItemBonuses::calc(c, &self.rules).spell_dmg)
            });
            if spell_dmg != 0 {
                value -= self.extra_spell_amt(spell, spell_dmg, base);
            }
        }
        value
    }

    /// `CalcBuffDuration(this, target, spell)`, for the amounts that are split over a spell's ticks.
    fn split_duration(&self, caster: u16, target: u16, spell: &SpellData) -> i64 {
        let Some(t) = self.spell_mob(target) else {
            return 0;
        };
        let c = self.spell_mob(caster);
        let c = c.as_ref().unwrap_or(&t);
        i64::from(self.rules.f().calc_buff_duration(
            &self.rules.formula,
            spell.id,
            &spell.formula,
            c,
            &t,
            0,
        ))
    }

    /// `Mob::GetActDoTDamage`: one tick of a DoT (negative) on `target`, improved and maybe critical.
    /// The flat amounts are split over the spell's ticks (`Spells:DOTBonusDamageSplitOverDuration`).
    pub(crate) fn act_dot_damage(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
    ) -> i64 {
        let base = self.npc_scaled(caster, value, false);
        let chance = self.bonus_sum(caster, CRITICAL_DOT_CHANCE);
        let ratio = if spell.formula.detrimental && chance > 0 && self.roll_percent(chance) {
            Some(200 + self.bonus_sum(caster, DOT_CRIT_DMG_INCREASE))
        } else {
            None
        };
        // a tick: the buffs behind the focuses count no hit
        let f = self.damage_focus(caster, spell, Some(target), true);
        let scale = |v: i64| ratio.map_or(v, |r| v * r / 100);
        let mut v = scale(base);
        for pct in f.improved.into_iter().chain(f.scaled) {
            v += scale(base * pct / 100);
        }
        let mut extra = f.incoming + scale(f.amt_crit) + f.amt;
        if extra != 0 && self.rules.b("Spells:DOTBonusDamageSplitOverDuration") {
            let duration = self.split_duration(caster, target, spell);
            if duration > 0 {
                extra /= duration;
            }
        }
        v - extra
    }

    /// `Mob::GetActSpellHealing`: the heal (positive) of a direct heal.
    pub(crate) fn act_spell_healing(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
    ) -> i64 {
        self.act_spell_healing_from(caster, spell, value, target, false)
    }

    /// `Mob::GetActSpellHealing`: a direct heal, or one tick of a HoT (`tick`: the focus buff
    /// counts no hit).
    pub(crate) fn act_spell_healing_from(
        &mut self,
        caster: u16,
        spell: &SpellData,
        value: i64,
        target: u16,
        tick: bool,
    ) -> i64 {
        let value = self.npc_scaled(caster, value, true);
        let base = value;
        let instant = spell.formula.buff_duration < 1;
        let chance = if instant {
            self.bonus_sum(caster, CRITICAL_HEAL_CHANCE)
        } else {
            self.bonus_sum(caster, CRITICAL_HEAL_OVER_TIME)
        };
        let critical = chance > 0 && self.roll_percent(chance);
        let modifier = if critical { 2 } else { 1 };
        let mut value = value;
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
        value += base * self.focus_of(caster, FocusKind::Heal, spell, tick) / 100;
        value += base * self.focus_of(caster, FocusKind::AmplifyMod, spell, tick) / 100;
        let heal_amt = self.entity.clients.get(&caster).map_or(0, |c| {
            i64::from(crate::bonuses::ItemBonuses::calc(c, &self.rules).heal_amt)
        });
        if instant {
            // what the one healed takes more of (393, 395), then the caster's flat amount (396),
            // all before the critical
            value += base * self.focus_of(target, FocusKind::HealPctIncoming, spell, false) / 100;
            value +=
                base * self.focus_of(target, FocusKind::HealPctCritIncoming, spell, false) / 100;
            value += self.focus_of(caster, FocusKind::HealAmtCrit, spell, false);
            if heal_amt > 0 && self.item_amt_applies(caster, spell) {
                value += self.extra_spell_amt(spell, heal_amt, base);
            }
            // the target's SE_HealRate, after the focus and before the critical
            let heal_rate =
                self.bonus_sum(target, HEAL_RATE) + self.worn_effect_sum(target, HEAL_RATE);
            value += value * heal_rate / 100;
            value *= modifier;
            // the flat amounts after the critical (392, 508, and 394 of the one healed)
            value += self.focus_of(caster, FocusKind::HealAmt, spell, false);
            value += self.focus_of(caster, FocusKind::AmplifyAmt, spell, false);
            value += self.focus_of(target, FocusKind::HealAmtIncoming, spell, false);
        } else {
            if self.rules.b("Spells:HOTsScaleWithHealAmt")
                && heal_amt > 0
                && self.item_amt_applies(caster, spell)
            {
                let mut extra = self.extra_spell_amt(spell, heal_amt, base);
                if self.rules.b("Spells:HOTBonusHealingSplitOverDuration") {
                    let duration = self.split_duration(caster, target, spell);
                    if duration > 0 {
                        extra /= duration;
                    }
                }
                value += extra;
            }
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

    /// A critical blast: the ratio is the base plus SE_SpellCritDmgIncrease and the limit value of
    /// SE_CriticalSpellChance; the caster and bystanders are told.
    #[test]
    fn a_critical_blast_uses_the_ratio_and_is_announced() {
        let (mut s, client, _npc) = world(5);
        let nuke = spell(10, true, 0);
        // no chance: plain damage
        assert_eq!(s.act_spell_damage(client, &nuke, -100), -100);
        // a sure critical at the default ratio of 100 percent
        s.rules.set("Spells:BaseCritChance", "100");
        assert_eq!(s.act_spell_damage(client, &nuke, -100), -100);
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
        assert_eq!(s.act_spell_damage(client, &nuke, -100), -170);
        // a spell cast on the caster itself is left alone
        let mut own = spell(11, true, 0);
        own.formula.target_type = 6;
        assert_eq!(s.act_spell_damage(client, &own, -100), -100);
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
            let v = s.act_spell_damage(client, &nuke, -1000);
            assert!((-1700..=-1200).contains(&v), "ratio 120..170 percent: {v}");
            seen.insert(v);
        }
        assert!(seen.len() > 5, "it varies");
        s.rules.set("Spells:WizCritChance", "0");
        assert_eq!(s.act_spell_damage(client, &nuke, -1000), -1000);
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
        assert_eq!(s.act_spell_damage(client, &nuke, -100), -100);
        bonus_buff(&mut s, client, FRENZIED_DEVASTATION, 100, 0);
        assert_eq!(
            s.act_spell_damage(client, &nuke, -100),
            -200,
            "a critical now"
        );
        s.entity.npcs.get_mut(&npc).unwrap().class_ = CLASS_CLERIC;
        let heal = spell(30, false, 0);
        assert_eq!(s.act_spell_healing(npc, &heal, 100, npc), 105);
    }

    /// The focus effects of `GetActSpellDamage` beyond the improved damage: the percents a critical
    /// multiplies (302, 507 and the target's vulnerability 296), the flat amounts (286, 462, 508,
    /// 303 with the critical's ratio) and the flat amount the target takes more of (297).
    #[test]
    fn the_flat_and_scaled_damage_focuses_follow_get_act_spell_damage() {
        let (mut s, client, npc) = world(5);
        s.rules.set("Spells:BaseCritChance", "0");
        for (effect, base) in [
            (124, 10),
            (461, 5),
            (302, 20),
            (507, 10),
            (286, 7),
            (462, 3),
            (303, 11),
            (508, 2),
        ] {
            bonus_buff(&mut s, client, effect, base, 0);
        }
        bonus_buff(&mut s, npc, 296, 25, 0);
        bonus_buff(&mut s, npc, 297, 13, 0);
        let nuke = spell(10, true, 0);
        // without a target: the caster's own focuses only
        assert_eq!(s.act_spell_damage(client, &nuke, -1000), -1473);
        // -1000, 10 + 5 + 20 + 10 + 25 percent more, then 13 + 11 + 7 + 3 + 2
        assert_eq!(
            s.act_spell_damage_on(client, &nuke, -1000, Some(npc)),
            -1736
        );
        // a critical at 200 percent: 302, 507, 296 and 303 are doubled with it
        s.rules.set("Spells:BaseCritChance", "100");
        s.rules.set("Spells:BaseCritRatio", "200");
        assert_eq!(
            s.act_spell_damage_on(client, &nuke, -1000, Some(npc)),
            -3297
        );
        // a tick of a DoT: the same percents, the flat amounts split over its ten ticks
        s.rules.set("Spells:BaseCritChance", "0");
        let mut dot = spell(12, true, 10);
        dot.formula.buff_duration_formula = 3;
        assert_eq!(s.act_dot_damage(client, &dot, -100, npc), -173);
        s.rules
            .set("Spells:DOTBonusDamageSplitOverDuration", "false");
        assert_eq!(s.act_dot_damage(client, &dot, -100, npc), -206);
    }

    /// The focus effects of `GetActSpellHealing` beyond the improved heal: 507 with it, what the
    /// one healed takes more of (393) and the caster's 396 before the critical, 392, 508 and the
    /// target's 394 after it.
    #[test]
    fn the_flat_and_incoming_heal_focuses_follow_get_act_spell_healing() {
        let (mut s, client, npc) = world(5);
        for (effect, base) in [(507, 10), (508, 2), (392, 15), (396, 5)] {
            bonus_buff(&mut s, client, effect, base, 0);
        }
        bonus_buff(&mut s, npc, 393, 20, 0);
        bonus_buff(&mut s, npc, 394, 9, 0);
        let heal = spell(11, false, 0);
        // 100, +10 and +20 percent, +5; then +15 +2 +9
        assert_eq!(s.act_spell_healing(client, &heal, 100, npc), 161);
        // the critical doubles what came before it
        bonus_buff(&mut s, client, CRITICAL_HEAL_CHANCE, 100, 0);
        assert_eq!(s.act_spell_healing(client, &heal, 100, npc), 296);
        // one who has no such buffs is healed by the caster's part only
        assert_eq!(s.act_spell_healing(client, &heal, 100, client), 247);
    }

    /// An NPC's `spellscale` and `healscale` scale what it casts, and its buffs give it focus.
    #[test]
    fn an_npc_scales_its_spells_and_reads_focus_from_its_buffs() {
        let (mut s, client, npc) = world(5);
        s.rules.set("Spells:BaseCritChance", "0");
        let nuke = spell(10, true, 0);
        let heal = spell(11, false, 0);
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            let t = Arc::make_mut(&mut n.npc_type);
            t.spell_scale = 150.0;
            t.heal_scale = 50.0;
        }
        assert_eq!(s.act_spell_damage_on(npc, &nuke, -100, Some(client)), -150);
        assert_eq!(s.act_spell_healing(npc, &heal, 100, npc), 50);
        bonus_buff(&mut s, npc, 124, 20, 0);
        assert_eq!(s.act_spell_damage_on(npc, &nuke, -100, Some(client)), -180);
        s.rules.set("Spells:NPC_UseFocusFromSpells", "false");
        assert_eq!(s.act_spell_damage_on(npc, &nuke, -100, Some(client)), -150);
    }
}
