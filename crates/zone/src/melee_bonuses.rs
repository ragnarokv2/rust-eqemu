//! The melee and hate bonuses of buffs and AA ranks that the formulas' `StatBonuses` has no field for
//! (zone/bonuses.cpp `ApplySpellsBonuses` / `ApplyAABonuses`), and what reads them:
//!
//! - the damage modifiers 185 / 459 / 482 and the minimum damage modifier 186
//!   (`GetMeleeDamageMod_SE`, `GetMeleeMinDamageMod_SE`, `ApplyMeleeDamageMods`), the skill damage
//!   taken 197 (`GetSkillDmgTaken`) and the melee mitigation 168: `CommonOutgoingHitSuccess`
//! - hundred hands 182: the attack timers (`SetAttackTimer`)
//! - stun resist 195 and the frontal stun resist 293: a spell's stun, and the stun of a bash or a
//!   warrior's kick (`CommonDamage`)
//! - proc chance 200: `TryWeaponProc`
//! - the extra attacks 266 / 498 / 499 and flurry 279: `Client::DoAttackRounds`
//! - melee lifetap 178 and vampirism 45: `MeleeLifeTap`
//! - the hate modifier 114: `AddToHateList`
//!
//! They are kept apart from `StatBonuses` because that structure is copied for every swing and five
//! of these are per skill: here a skill that has no bonus takes no room.

use eq_formulas::mob::{ALL_SKILLS, HIGHEST_SKILL, class};
use eq_formulas::rng::EqRandom;
use eq_rof2::ops::OP_Stun;
use eq_rof2::pod;
use eq_rof2::structs::emu::Stun_Struct;

use crate::Server;
use crate::combat::{FormulaRandom, behind};
use crate::spell_bonuses::BuffEffect;

/// `Chat::Stun`
const CHAT_STUN: u32 = 340;
/// `Chat::NPCFlurry`
const CHAT_NPC_FLURRY: u32 = 305;
/// "You unleash a flurry of attacks."
const YOU_FLURRY: u32 = 128;
/// "You avoid the stunning blow."
const AVOID_STUNNING_BLOW: u32 = 5753;
/// "You shake off the stun effect!"
pub(crate) const SHAKE_OFF_STUN: u32 = 9077;
const SKILL_BASH: usize = 10;
const SKILL_KICK: usize = 30;
/// SpecialAbility::StunImmunity
const STUN_IMMUNITY: usize = 15;
/// Race::OggokCitizen
const RACE_OGGOK_CITIZEN: u16 = 93;

/// A bonus per skill (`int32 X[HIGHEST_SKILL + 2]`): only the skills that have one are kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SkillMods(Vec<(u8, i32)>);

impl SkillMods {
    /// The bonus of one slot (`ALL_SKILLS` is the slot of every skill).
    pub fn get(&self, slot: usize) -> i32 {
        self.0
            .iter()
            .find(|(s, _)| usize::from(*s) == slot)
            .map_or(0, |(_, v)| *v)
    }

    fn slot_mut(&mut self, slot: usize) -> &mut i32 {
        let at = match self.0.iter().position(|(s, _)| usize::from(*s) == slot) {
            Some(at) => at,
            None => {
                self.0.push((slot as u8, 0));
                self.0.len() - 1
            }
        };
        &mut self.0[at].1
    }

    /// `X[skill] + X[HIGHEST_SKILL + 1]`
    pub fn for_skill(&self, skill: usize) -> i32 {
        if self.0.is_empty() {
            return 0;
        }
        self.get(skill).saturating_add(self.get(ALL_SKILLS))
    }
}

/// The part of `StatBonuses` this module reads, for the buffs or for the AA ranks of one mob.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MeleeBonuses {
    /// `DamageModifier` (185), `DamageModifier2` (459) and `DamageModifier3` (482)
    pub damage_modifier: [SkillMods; 3],
    /// `MinDamageModifier` (186)
    pub min_damage_modifier: SkillMods,
    /// `SkillDmgTaken` (197)
    pub skill_dmg_taken: SkillMods,
    /// `MeleeMitigationEffect` (168): negative is less damage taken
    pub melee_mitigation: i32,
    /// `HundredHands` (182): negative is a shorter weapon delay
    pub hundred_hands: i32,
    /// `StunResist` (195) and `FrontalStunResist` (293)
    pub stun_resist: i32,
    pub frontal_stun_resist: i32,
    /// `ProcChanceSPA` (200)
    pub proc_chance: i32,
    /// `ExtraAttackChance` (266, a two-hander), `ExtraAttackChancePrimary` (498) and
    /// `ExtraAttackChanceSecondary` (499): the chance and the number of attacks
    pub extra_attack: [[i32; 2]; 3],
    /// `FlurryChance` (279)
    pub flurry_chance: i32,
    /// `MeleeLifetap` (178) and `Vampirism` (45)
    pub melee_lifetap: i32,
    pub vampirism: i32,
    /// `hatemod` (114)
    pub hatemod: i32,
}

/// Whether [`apply`] has a case for the effect.
pub(crate) fn is_melee_bonus_effect(effect: i32) -> bool {
    matches!(
        effect,
        45 | 114
            | 168
            | 178
            | 182
            | 185
            | 186
            | 195
            | 197
            | 200
            | 266
            | 279
            | 293
            | 459
            | 482
            | 498
            | 499
    )
}

/// The slot of a limit value: `ALL_SKILLS` for -1, None for a skill this version does not know.
fn skill_slot(limit: i32) -> Option<usize> {
    match limit {
        -1 => Some(ALL_SKILLS),
        l if (0..=HIGHEST_SKILL as i32).contains(&l) => Some(l as usize),
        _ => None,
    }
}

/// The extra attack bonuses keep the best chance and the number of attacks that came with it.
fn best_extra(have: &mut [i32; 2], chance: i32, attacks: i32) {
    if have[0] < chance {
        *have = [chance, if attacks != 0 { attacks } else { 1 }];
    }
}

/// `Mob::ApplySpellsBonuses` for one effect of a buff.
pub(crate) fn apply(nb: &mut MeleeBonuses, e: BuffEffect) {
    let ev = e.value;
    match e.id {
        45 => nb.vampirism = nb.vampirism.saturating_add(ev),
        114 => nb.hatemod = nb.hatemod.saturating_add(ev),
        168 => nb.melee_mitigation = nb.melee_mitigation.saturating_add(ev),
        // the largest penalty, or else the largest bonus
        178 => {
            if (ev < 0 && nb.melee_lifetap > ev) || nb.melee_lifetap < ev {
                nb.melee_lifetap = ev;
            }
        }
        // the longest delay of the increases, the shortest of the decreases
        182 => {
            if (ev > 0 && ev > nb.hundred_hands) || (ev < 0 && ev < nb.hundred_hands) {
                nb.hundred_hands = ev;
            }
        }
        185 | 459 | 482 | 186 => {
            let Some(slot) = skill_slot(e.limit) else {
                return;
            };
            let have = match e.id {
                185 => nb.damage_modifier[0].slot_mut(slot),
                459 => nb.damage_modifier[1].slot_mut(slot),
                482 => nb.damage_modifier[2].slot_mut(slot),
                _ => nb.min_damage_modifier.slot_mut(slot),
            };
            if (ev < 0 && *have > ev) || (ev > 0 && *have < ev) {
                *have = ev;
            }
        }
        195 => nb.stun_resist = nb.stun_resist.max(ev),
        197 => {
            if let Some(slot) = skill_slot(e.limit) {
                let have = nb.skill_dmg_taken.slot_mut(slot);
                *have = have.saturating_add(ev);
            }
        }
        // a penalty below what is there replaces it, and so does anything above it
        200 => {
            if (ev < 0 && nb.proc_chance > ev) || nb.proc_chance < ev {
                nb.proc_chance = ev;
            }
        }
        266 => best_extra(&mut nb.extra_attack[0], ev, e.limit),
        498 => best_extra(&mut nb.extra_attack[1], ev, e.limit),
        499 => best_extra(&mut nb.extra_attack[2], ev, e.limit),
        279 => nb.flurry_chance = nb.flurry_chance.saturating_add(ev),
        293 => nb.frontal_stun_resist = nb.frontal_stun_resist.saturating_add(ev),
        _ => {}
    }
}

/// `Mob::ApplyAABonuses` for one effect of an AA rank: the ranks add up where a buff keeps the best.
pub(crate) fn apply_aa(nb: &mut MeleeBonuses, effect: i32, base: i32, limit: i32) {
    match effect {
        185 | 459 | 482 => {
            if let Some(slot) = skill_slot(limit) {
                let which = match effect {
                    185 => 0,
                    459 => 1,
                    _ => 2,
                };
                let have = nb.damage_modifier[which].slot_mut(slot);
                *have = have.saturating_add(base);
            }
        }
        195 => nb.stun_resist = nb.stun_resist.saturating_add(base),
        200 => nb.proc_chance = nb.proc_chance.saturating_add(base),
        // an AA has no minimum damage modifier, skill damage taken, hundred hands or vampirism case
        186 | 197 | 182 | 45 => {}
        _ => apply(
            nb,
            BuffEffect {
                id: effect,
                value: base,
                base,
                limit,
            },
        ),
    }
}

/// What `CommonOutgoingHitSuccess` takes from the bonuses of the two sides for one hit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HitMods {
    /// `ApplyMeleeDamageMods`: percent added to the damage
    pub damage: i32,
    /// `GetMeleeMinDamageMod_SE`: the percent of the base damage a hit does at least
    pub min_damage: i32,
    /// `defender->itembonuses.MeleeMitigation` (shielding): percent taken off the minimum damage
    pub shielding: i32,
    /// the damage modifier of a rampage (percent of the damage, 0 for none)
    pub spec: i32,
    /// `GetSkillDmgTaken`: percent added to the damage, at least -100
    pub taken: i32,
}

impl Server {
    /// A bonus over the buffs and, for a client, the worn items' latent spells and the AA ranks
    /// (`spellbonuses.X + itembonuses.X + aabonuses.X`).
    pub(crate) fn melee_bonus(&self, id: u16, f: impl Fn(&MeleeBonuses) -> i32) -> i32 {
        let aa = self.entity.clients.get(&id).map_or(0, |c| f(&c.aa.melee));
        self.melee_bonus_no_aa(id, f).saturating_add(aa)
    }

    /// The same without the AA ranks (`spellbonuses.X + itembonuses.X`).
    pub(crate) fn melee_bonus_no_aa(&self, id: u16, f: impl Fn(&MeleeBonuses) -> i32) -> i32 {
        let spell = self.entity.mob_ref(id).map_or(0, |m| f(&m.buffs.melee));
        let item = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| f(&c.vitals.worn.melee));
        spell.saturating_add(item)
    }

    /// The modifiers of one hit of `source` on `target` with `skill`.
    pub(crate) fn hit_mods(&self, source: u16, target: u16, skill: usize) -> HitMods {
        // GetMeleeDamageMod_SE: the three modifiers, for the skill and for every skill
        let mut damage = self
            .melee_bonus(source, |b| {
                b.damage_modifier
                    .iter()
                    .fold(0i32, |sum, m| sum.saturating_add(m.for_skill(skill)))
            })
            .max(-100);
        // GetMeleeMinDamageMod_SE: buffs and items
        let min_damage = self
            .melee_bonus_no_aa(source, |b| b.min_damage_modifier.for_skill(skill))
            .max(-100);
        let mut shielding = 0;
        // ApplyMeleeDamageMods: a player takes less as a warrior and by the mitigation effects
        if let Some(c) = self.entity.clients.get(&target) {
            if c.class_ == class::WARRIOR {
                damage -= 5;
            }
            damage = damage.saturating_add(self.melee_bonus(target, |b| b.melee_mitigation));
            shielding = c.vitals.item.melee_mitigation;
        }
        // GetSkillDmgTaken: the buffs and the script's modifiers
        let script = self
            .entity
            .mob_ref(target)
            .map_or(0, |m| m.combat.skill_dmg_taken_sum(skill));
        let taken = self
            .melee_bonus_no_aa(target, |b| b.skill_dmg_taken.for_skill(skill))
            .saturating_add(script)
            .max(-100);
        HitMods {
            damage,
            min_damage,
            shielding,
            spec: 0,
            taken,
        }
    }

    /// `StunResist` over the items, the buffs and (a client) the AA ranks.
    fn stun_resist(&self, id: u16) -> i32 {
        let item = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.vitals.item.stun_resist);
        item.saturating_add(self.melee_bonus(id, |b| b.stun_resist))
    }

    /// The stun of a spell (`SpellEffect::Stun`): true when the stun resist of the target shook it
    /// off (a client is told).
    pub(crate) fn spell_stun_resisted(&mut self, id: u16) -> bool {
        let resist = self.stun_resist(id);
        if resist <= 0 {
            return false;
        }
        let Some(z) = self.zone.as_mut() else {
            return false;
        };
        if FormulaRandom(z.spawns.random.as_mut()).int_range(0, 99) >= resist {
            return false;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(CHAT_STUN, SHAKE_OFF_STUN);
        }
        true
    }

    /// `Mob::Stun`: the stun timer, the cast that ends, the packet a client gets.
    pub(crate) fn stun_mob(&mut self, id: u16, duration: i32) {
        if duration <= 0 {
            return;
        }
        self.interrupt_active_spell(id);
        if let Some(m) = self.mob_mut(id) {
            m.combat.stun.start(duration);
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let mut packet: Stun_Struct = pod::zeroed();
            packet.duration = duration as u32;
            c.queue(OP_Stun, pod::bytes(&packet).to_vec());
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            crate::movement::stop_navigation(n);
        }
    }

    /// The stun part of `Mob::CommonDamage` for a hit that did damage and did not kill: a bash, or
    /// the kick of a warrior of the level for it, stuns unless the target is immune, saves or
    /// resists; a bash or kick that does not stun can still stop a cast.
    pub(crate) fn bash_stun(&mut self, attacker: u16, target: u16, skill_used: usize) {
        if skill_used != SKILL_BASH && skill_used != SKILL_KICK {
            return;
        }
        let Some((from, to)) = self.combat_body(attacker).zip(self.combat_body(target)) else {
            return;
        };
        let Some((a_class, a_level)) = self.entity.mob_ref(attacker).map(|m| (m.class_, m.level))
        else {
            return;
        };
        let attacker_client = self.entity.clients.contains_key(&attacker);
        let mut can_stun = if skill_used == SKILL_BASH {
            true
        } else {
            a_class == class::WARRIOR
                && i32::from(a_level)
                    >= self.rules.i(if attacker_client {
                        "Combat:PCKickStunLevel"
                    } else {
                        "Combat:NPCKickStunLevel"
                    })
        };
        // StunBashChance (an AA bonus of the basher) is not ported
        let stunbash_chance = 0;
        let class_bits = self.rules.i("Combat:FrontalStunImmunityClasses");
        let race_bits = self.rules.i("Combat:FrontalStunImmunityRaces");
        use crate::item_data::{player_class_bit, player_race_bit};
        let class_bit = |c: u8| i32::from(player_class_bit(u16::from(c)));
        let race_bit = |r: u16| i32::from(player_race_bit(r));
        let frontal_immune;
        let mut stun_immune = false;
        if let Some(c) = self.entity.clients.get(&target) {
            let race = c.pp.race as u16;
            frontal_immune = class_bits & class_bit(c.class_) != 0
                || race_bits & race_bit(race) != 0
                || race == RACE_OGGOK_CITIZEN;
        } else if let Some(n) = self.entity.npcs.get(&target) {
            let race = n.npc_type.race;
            frontal_immune = (self.rules.b("Combat:NPCsUseFrontalStunImmunityClasses")
                && class_bits & class_bit(n.class_) != 0)
                || (self.rules.b("Combat:NPCsUseFrontalStunImmunityRaces")
                    && (race_bits & race_bit(race) != 0 || race == RACE_OGGOK_CITIZEN));
            stun_immune = n.ai.special[STUN_IMMUNITY] != 0;
        } else {
            return;
        }
        if (frontal_immune && !behind(from, to)) || stun_immune {
            can_stun = false;
        }
        let Some(z) = self.zone.as_mut() else { return };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        if !can_stun {
            // "main stun failed -- extra interrupt roll" (not for the spells 859..=1023)
            let casting = self
                .entity
                .mob_ref(target)
                .and_then(|m| m.casting.active.as_ref())
                .map(|c| c.spell.id);
            if casting.is_some_and(|s| !(859..=1023).contains(&s)) && rng.int_range(0, 9) > 1 {
                if self.entity.clients.contains_key(&target) {
                    self.interrupt_active_spell(target);
                } else {
                    self.npc_cast_finished(target, false);
                }
            }
            return;
        }
        let save = rng.int_range(0, 100);
        if !(save > 98 || save > 55 - stunbash_chance) {
            return;
        }
        let frontal = self.melee_bonus(target, |b| b.frontal_stun_resist);
        let resist = self.stun_resist(target);
        let Some(z) = self.zone.as_mut() else { return };
        let mut rng = FormulaRandom(z.spawns.random.as_mut());
        if rng.int_range(1, 100) <= frontal {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_STUN, AVOID_STUNNING_BLOW);
            }
            return;
        }
        if rng.int_range(0, 100) < resist {
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string(CHAT_STUN, SHAKE_OFF_STUN);
            }
            return;
        }
        self.stun_mob(target, self.rules.i("Combat:StunDuration"));
    }

    /// The extra attacks a double attack of `hand` can bring (`Client::DoAttackRounds`): how many
    /// swings follow, by the bonus for a two-hander, a one-handed primary or the secondary.
    pub(crate) fn extra_attacks(&mut self, id: u16, secondary: bool, two_hander: bool) -> i32 {
        let which = match (secondary, two_hander) {
            (true, _) => 2,
            (false, true) => 0,
            (false, false) => 1,
        };
        let chance = self.melee_bonus(id, |b| b.extra_attack[which][0]);
        if chance == 0 || !self.roll(chance) {
            return 0;
        }
        // the most attacks any of the sources names
        let spell = self
            .entity
            .mob_ref(id)
            .map_or(0, |m| m.buffs.melee.extra_attack[which][1]);
        let (aa, item) = self.entity.clients.get(&id).map_or((0, 0), |c| {
            (
                c.aa.melee.extra_attack[which][1],
                c.vitals.worn.melee.extra_attack[which][1],
            )
        });
        spell.max(aa).max(item).max(0)
    }

    /// The flurry of a triple attack (`Client::DoAttackRounds`): one more swing, or two, and the
    /// message, by the flurry chance of the buffs and AA ranks.
    pub(crate) fn flurry_attacks(&mut self, id: u16) -> i32 {
        let chance = self.melee_bonus(id, |b| b.flurry_chance);
        if chance == 0 || !self.roll(chance) {
            return 0;
        }
        let swings = 1 + i32::from(self.roll(chance));
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string(CHAT_NPC_FLURRY, YOU_FLURRY);
        }
        swings
    }

    /// `Mob::MeleeLifeTap`: a part of the melee damage done heals the attacker (or, when the bonus
    /// is a penalty, hurts it).
    pub(crate) async fn melee_lifetap(&mut self, id: u16, damage: i64) {
        if damage <= 0 {
            return;
        }
        let pct = self.melee_bonus(id, |b| b.melee_lifetap.saturating_add(b.vampirism));
        if pct == 0 {
            return;
        }
        let amount = (damage as f32 * (pct as f32 / 100.0)) as i32;
        if amount >= 0 {
            self.heal_damage(id, i64::from(amount));
        } else {
            Box::pin(self.apply_spell_damage(id, id, i64::from(-amount), 0, true)).await;
        }
    }

    /// The hate modifier of `AddToHateList` for hate from `other`: only for one who is on the hate
    /// list already ("if you're not on the hate list, subtlety etc don't apply").
    pub(crate) fn hate_modified(&self, other: u16, hate: i64) -> i64 {
        let hatemod = self.melee_bonus(other, |b| b.hatemod);
        if hatemod == 0 {
            return hate;
        }
        hate * i64::from((100 + hatemod).max(1)) / 100
    }
}

/// `hhe` of `SetAttackTimer` on a delay in ms: `speed` is the hasted delay, `delay` the weapon's own;
/// `revamp` is `Spells:Jun182014HundredHandsRevamp` (the bonus is then in tenths of a percent of the
/// hasted delay).
pub(crate) fn hundred_hands(speed: u32, delay: u32, hhe: i32, revamp: bool) -> u32 {
    if hhe == 0 {
        return speed;
    }
    let s = speed as f32;
    let changed = if revamp {
        s + (hhe as f32 / 1000.0) * s
    } else {
        s + (hhe as f32 / 100.0) * delay as f32
    };
    (changed as i32).max(0) as u32
}

impl crate::combat::Combat {
    /// `SkillDmgTaken_Mod[skill] + SkillDmgTaken_Mod[all skills]` as it is (see `GetSkillDmgTaken`).
    pub(crate) fn skill_dmg_taken_sum(&self, skill: usize) -> i32 {
        if self.skill_dmg_taken.is_empty() {
            return 0;
        }
        let at = |i: usize| self.skill_dmg_taken.get(i).copied().map_or(0, i32::from);
        at(skill) + at(ALL_SKILLS)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_formulas::mob::skill;
    use eq_rof2::ops::*;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::spell_data::SpellData;

    fn effect(id: i32, value: i32, limit: i32) -> BuffEffect {
        BuffEffect {
            id,
            value,
            base: value,
            limit,
        }
    }

    /// a made-up buff with no resist check: (effect, base value, limit value) triples
    fn spell(id: u16, effects: &[(i32, i32, i32)], detrimental: bool) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.name = format!("Spell {id}");
        s.formula.effect_id = [254; 12];
        for (i, &(effect, value, limit)) in effects.iter().enumerate() {
            s.formula.effect_id[i] = effect;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = value;
            s.limit_value[i] = limit;
        }
        s.formula.buff_duration_formula = 3;
        s.formula.buff_duration = 10;
        s.formula.detrimental = detrimental;
        s.formula.resist_type = 0;
        s.formula.target_type = 5;
        s
    }

    fn client(s: &mut Server, name: &[u8], class: u8, at: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = class;
        c.level = 50;
        c.name = name.to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.max_hp = 1000;
        c.position = at;
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, at: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 3000,
                current_hp: 3000,
                ..Default::default()
            }),
            0,
            at,
            None,
        ))
    }

    /// a druid "Aaa" at the origin and an NPC next to it; the draws of the zone are `script`
    fn fixture(script: &[f64]) -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        zone.can_combat = true;
        zone.spawns.random = Box::new(crate::random::Scripted::new(script));
        s.zone = Some(zone);
        s.rules.set("Spells:BaseCritChance", "0");
        let me = client(&mut s, b"Aaa", 6, [0.0; 4]);
        let foe = npc(&mut s, [1.0, 1.0, 0.0, 0.0]);
        (s, me, foe)
    }

    async fn land(s: &mut Server, caster: u16, target: u16, spell: SpellData) {
        let id = spell.id;
        s.spells.insert_for_test(spell);
        let spell = s.spells.get(id).unwrap().clone();
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, &spell).await;
    }

    fn stunned(s: &mut Server, id: u16) -> bool {
        s.mob_mut(id).unwrap().combat.stun.active()
    }

    /// the eqstr ids the client was sent
    fn lines(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_SimpleMessage)
            .map(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()))
            .collect();
        c.outbox.clear();
        out
    }

    #[test]
    fn a_buff_keeps_the_best_of_a_modifier_and_an_aa_adds_its_ranks() {
        let mut b = MeleeBonuses::default();
        apply(&mut b, effect(185, 10, -1));
        apply(&mut b, effect(185, 25, -1));
        apply(&mut b, effect(185, 15, -1));
        apply(&mut b, effect(185, 40, skill::ONE_HAND_SLASHING as i32));
        apply(&mut b, effect(459, 5, -1));
        // a skill this version does not know is left out
        apply(&mut b, effect(185, 500, 99));
        assert_eq!(b.damage_modifier[0].get(ALL_SKILLS), 25);
        assert_eq!(b.damage_modifier[0].for_skill(skill::ONE_HAND_SLASHING), 65);
        assert_eq!(b.damage_modifier[0].for_skill(skill::ONE_HAND_BLUNT), 25);
        assert_eq!(b.damage_modifier[1].for_skill(skill::ONE_HAND_BLUNT), 5);
        // the largest penalty stands against smaller ones, a bonus does not replace it
        let mut b = MeleeBonuses::default();
        apply(&mut b, effect(186, -20, -1));
        apply(&mut b, effect(186, -50, -1));
        apply(&mut b, effect(186, -30, -1));
        assert_eq!(b.min_damage_modifier.get(ALL_SKILLS), -50);
        // skill damage taken, the hate modifier, flurry and the mitigation add up
        for id in [197, 114, 279, 168] {
            apply(&mut b, effect(id, 10, -1));
            apply(&mut b, effect(id, 15, -1));
        }
        assert_eq!(b.skill_dmg_taken.get(ALL_SKILLS), 25);
        assert_eq!(
            (b.hatemod, b.flurry_chance, b.melee_mitigation),
            (25, 25, 25)
        );
        // the extra attacks: the best chance and the number that came with it (1 for none)
        apply(&mut b, effect(266, 10, 3));
        apply(&mut b, effect(266, 20, 0));
        apply(&mut b, effect(266, 15, 5));
        assert_eq!(b.extra_attack[0], [20, 1]);
        // hundred hands: the longest of the increases, the shortest of the decreases
        apply(&mut b, effect(182, -25, 0));
        apply(&mut b, effect(182, -10, 0));
        assert_eq!(b.hundred_hands, -25);
        apply(&mut b, effect(195, 30, 0));
        apply(&mut b, effect(195, 20, 0));
        assert_eq!(b.stun_resist, 30);

        let mut aa = MeleeBonuses::default();
        for _ in 0..2 {
            apply_aa(&mut aa, 185, 10, -1);
            apply_aa(&mut aa, 195, 5, 0);
            apply_aa(&mut aa, 200, 7, 0);
            apply_aa(&mut aa, 186, 50, -1);
        }
        assert_eq!(aa.damage_modifier[0].get(ALL_SKILLS), 20);
        assert_eq!((aa.stun_resist, aa.proc_chance), (10, 14));
        assert_eq!(aa.min_damage_modifier, SkillMods::default());
        assert!(is_melee_bonus_effect(185) && !is_melee_bonus_effect(11));
    }

    #[test]
    fn hundred_hands_changes_the_hasted_delay() {
        // a 25 delay weapon at 125% haste swings every 2000 ms
        assert_eq!(hundred_hands(2000, 2500, 0, false), 2000);
        assert_eq!(hundred_hands(2000, 2500, -25, false), 1375);
        assert_eq!(hundred_hands(2000, 2500, 20, false), 2500);
        // the revamp counts tenths of a percent of the hasted delay
        assert_eq!(hundred_hands(2000, 2500, -250, true), 1500);
        assert_eq!(hundred_hands(100, 2500, -100, false), 0);
    }

    #[test]
    fn the_modifiers_change_a_hit_that_lands() {
        use crate::combat::{FormulaRandom, resolve};
        use crate::random::Scripted;
        use eq_formulas::combat::DamageHitInfo;
        let swing = |mods: HitMods| {
            let mut a = eq_formulas::Mob {
                is_npc: true,
                level: 1,
                ..Default::default()
            };
            let d = eq_formulas::Mob {
                is_client: true,
                level: 1,
                sitting: true,
                ..Default::default()
            };
            let mut script = Scripted::default();
            let hit = DamageHitInfo {
                base_damage: 40,
                min_damage: 10,
                skill: skill::HAND_TO_HAND,
                ..Default::default()
            };
            resolve(
                &eq_formulas::Vanilla,
                &mut a,
                &d,
                &eq_formulas::Rules::default(),
                hit,
                mods,
                false,
                &mut FormulaRandom(&mut script),
            )
            .0
            .damage_done
        };
        let plain = swing(HitMods::default());
        assert!(plain > 10, "{plain}");
        let rolled = plain - 10;
        // the damage modifier is on the rolled part, before the minimum damage is added
        let more = HitMods {
            damage: 100,
            ..Default::default()
        };
        assert_eq!(swing(more), rolled * 2 + 10);
        // shielding takes its percent off the minimum damage
        let shielded = HitMods {
            shielding: 50,
            ..Default::default()
        };
        assert_eq!(swing(shielded), rolled + 5);
        // the least a hit does: a percent of the base damage
        let floor = HitMods {
            min_damage: 500,
            ..Default::default()
        };
        assert_eq!(swing(floor), 200 + 10);
        // what the defender takes more or less of comes last
        let taken = HitMods {
            taken: -50,
            ..Default::default()
        };
        assert_eq!(swing(taken), plain - plain * 50 / 100);
        let all = HitMods {
            taken: -100,
            ..Default::default()
        };
        assert_eq!(swing(all), 0);
    }

    #[tokio::test]
    async fn buffs_set_the_modifiers_of_a_hit() {
        let (mut s, me, foe) = fixture(&[]);
        let tank = client(&mut s, b"Bbb", 1, [2.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            s.hit_mods(me, foe, skill::ONE_HAND_BLUNT),
            HitMods::default()
        );
        // the attacker: +30% with every skill, +20% more with blunt, a floor of 40% of the base
        land(
            &mut s,
            me,
            me,
            spell(
                9001,
                &[
                    (185, 30, -1),
                    (459, 20, skill::ONE_HAND_BLUNT as i32),
                    (186, 40, -1),
                ],
                false,
            ),
        )
        .await;
        // the NPC takes 25% more from everything; a script takes 10% off again
        land(&mut s, me, foe, spell(9002, &[(197, 25, -1)], true)).await;
        s.entity.npcs.get_mut(&foe).unwrap().combat.skill_dmg_taken = {
            let mut v = vec![0i16; ALL_SKILLS + 1];
            v[ALL_SKILLS] = -10;
            v
        };
        let m = s.hit_mods(me, foe, skill::ONE_HAND_BLUNT);
        assert_eq!((m.damage, m.min_damage, m.taken), (50, 40, 15));
        assert_eq!(s.hit_mods(me, foe, skill::ONE_HAND_SLASHING).damage, 30);
        // a player who is a warrior takes 5% less, and less again by a mitigation buff
        assert_eq!(s.hit_mods(foe, tank, skill::HAND_TO_HAND).damage, -5);
        assert_eq!(s.hit_mods(foe, me, skill::HAND_TO_HAND).damage, 0);
        land(&mut s, me, tank, spell(9003, &[(168, -20, 0)], false)).await;
        assert_eq!(s.hit_mods(foe, tank, skill::HAND_TO_HAND).damage, -25);
        // the buff gone, the bonus is gone
        s.fade_buffs_with_effect(tank, 168);
        assert_eq!(s.hit_mods(foe, tank, skill::HAND_TO_HAND).damage, -5);
        assert_eq!(s.entity.clients[&tank].buffs.melee, MeleeBonuses::default());
    }

    #[tokio::test]
    async fn the_hate_modifier_counts_once_on_the_list() {
        let (mut s, me, foe) = fixture(&[]);
        land(&mut s, me, me, spell(9001, &[(114, -50, 0)], false)).await;
        let initial = i64::from(s.rules.i("Aggro:InitialAggroBonus"));
        // not on the list: the hate as it is, with the bonus of a first entry
        s.spell_hate(me, foe, 200, 0);
        assert_eq!(s.entity.npcs[&foe].combat.hate.hate_of(me), 200 + initial);
        // on the list: half
        s.spell_hate(me, foe, 200, 0);
        assert_eq!(s.entity.npcs[&foe].combat.hate.hate_of(me), 300 + initial);
        assert_eq!(s.hate_modified(me, 200), 100);
        // the modifier never takes all of it
        land(&mut s, me, me, spell(9002, &[(114, -500, 0)], false)).await;
        assert_eq!(s.hate_modified(me, 200), 2);
    }

    #[tokio::test]
    async fn stun_resist_shakes_off_a_spell_stun() {
        let (mut s, me, foe) = fixture(&[]);
        land(&mut s, me, me, spell(9001, &[(195, 100, 0)], false)).await;
        lines(&mut s, me);
        s.spell_stun(me, 4000, 60, true);
        assert!(!stunned(&mut s, me));
        assert_eq!(lines(&mut s, me), vec![SHAKE_OFF_STUN]);
        // without the resist the stun holds
        s.spell_stun(foe, 4000, 60, true);
        assert!(stunned(&mut s, foe));
    }

    #[tokio::test]
    async fn a_bash_stuns_unless_it_is_saved_or_resisted() {
        // the save roll (over 55 stuns), then the two resist rolls
        let (mut s, me, foe) = fixture(&[99.0]);
        s.bash_stun(me, foe, SKILL_BASH);
        assert!(stunned(&mut s, foe));
        // a low save roll: no stun
        let (mut s, me, foe) = fixture(&[10.0]);
        s.bash_stun(me, foe, SKILL_BASH);
        assert!(!stunned(&mut s, foe));
        // a druid's kick never stuns, a slash is no bash
        let (mut s, me, foe) = fixture(&[99.0]);
        s.bash_stun(me, foe, SKILL_KICK);
        s.bash_stun(me, foe, skill::ONE_HAND_SLASHING);
        assert!(!stunned(&mut s, foe));
        // the NPC (a warrior) kicks the player: stunned, with the packet
        let (mut s, me, foe) = fixture(&[99.0]);
        s.bash_stun(foe, me, SKILL_KICK);
        assert!(stunned(&mut s, me));
        assert!(
            s.entity.clients[&me]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_Stun)
        );
        // the player's stun resist: the blow is shaken off
        let (mut s, me, foe) = fixture(&[99.0, 50.0, 50.0]);
        land(&mut s, me, me, spell(9001, &[(195, 60, 0)], false)).await;
        lines(&mut s, me);
        s.bash_stun(foe, me, SKILL_BASH);
        assert!(!stunned(&mut s, me));
        assert_eq!(lines(&mut s, me), vec![SHAKE_OFF_STUN]);
        // the frontal stun resist is rolled first
        let (mut s, me, foe) = fixture(&[99.0, 50.0]);
        land(&mut s, me, me, spell(9001, &[(293, 60, 0)], false)).await;
        lines(&mut s, me);
        s.bash_stun(foe, me, SKILL_BASH);
        assert!(!stunned(&mut s, me));
        assert_eq!(lines(&mut s, me), vec![AVOID_STUNNING_BLOW]);
        // an ogre is not stunned from the front
        let (mut s, me, foe) = fixture(&[99.0]);
        let c = s.entity.clients.get_mut(&me).unwrap();
        c.pp.race = 10;
        // the NPC at (1, 1) stands in front of the player
        s.bash_stun(foe, me, SKILL_BASH);
        assert!(!stunned(&mut s, me));
    }

    #[tokio::test]
    async fn extra_attacks_flurry_and_the_melee_lifetap() {
        let (mut s, me, _) = fixture(&[]);
        assert_eq!(s.extra_attacks(me, false, true), 0);
        assert_eq!(s.flurry_attacks(me), 0);
        land(
            &mut s,
            me,
            me,
            spell(
                9001,
                &[(266, 100, 2), (499, 100, 0), (279, 100, 0), (178, 20, 0)],
                false,
            ),
        )
        .await;
        lines(&mut s, me);
        // the two-hander's bonus is not the one-handed primary's
        assert_eq!(s.extra_attacks(me, false, true), 2);
        assert_eq!(s.extra_attacks(me, false, false), 0);
        assert_eq!(s.extra_attacks(me, true, false), 1);
        assert_eq!(s.flurry_attacks(me), 2);
        assert_eq!(lines(&mut s, me), vec![YOU_FLURRY]);
        // a fifth of the melee damage done comes back
        s.melee_lifetap(me, 250).await;
        assert_eq!(s.entity.clients[&me].current_hp, 150);
        s.melee_lifetap(me, 0).await;
        assert_eq!(s.entity.clients[&me].current_hp, 150);
    }

    #[tokio::test]
    async fn hundred_hands_shortens_a_players_swing() {
        let (mut s, me, _) = fixture(&[]);
        s.entity.clients.get_mut(&me).unwrap().combat.auto_attack = true;
        s.refresh_client_attack_timers(me);
        // the delay of the next round is taken when the timer of this one runs out
        let next_round = |s: &mut Server, now: u32| {
            crate::timer::set_for_test(now);
            let timer = &mut s.entity.clients.get_mut(&me).unwrap().combat.timers.primary;
            assert!(timer.check());
            timer.duration()
        };
        // bare fists: a delay of 35
        let before = next_round(&mut s, 4000);
        assert_eq!(before, 3500);
        land(&mut s, me, me, spell(9001, &[(182, -20, 0)], false)).await;
        assert_eq!(next_round(&mut s, 8000), 2800);
        s.fade_buffs_with_effect(me, 182);
        assert_eq!(next_round(&mut s, 12000), 3500);
    }
}
