//! Combat slice 2 (zone/special_attacks.cpp, attack.cpp, mob_ai.cpp, hate_list.cpp): class combat
//! abilities, ranged attacks, skill-ups, taunt, hide and sneak, and the NPC special abilities
//! (flurry, rampage, area rampage, enrage, summon, leash and tether, ranged attack) plus the hate
//! list ageing. Everything is written against entity ids (a client, an NPC or a pet), the same
//! way `Mob` is in C++.

use eq_formulas::combat::{DMG_INVULNERABLE, DMG_RIPOSTED, DamageHitInfo, SLOT_PRIMARY};
use eq_formulas::mob::{HIGHEST_SKILL, Mob, class, skill};
use eq_formulas::rng::EqRandom;
use eq_rof2::ops::*;
use eq_rof2::{pod, structs::emu::Animation_Struct};

use crate::Server;
use crate::client::Client;
use crate::combat::{Body, FormulaRandom, behind, client_mob, dist_squared, is_facing, npc_mob};
use crate::inventory_profile::{INV_WHERE_PERSONAL, InventoryProfile, invslot};
use crate::item_instance::ItemInstance;
use crate::rules::Rules;
use crate::spell_projectile::ShotItems;

mod npc;
mod ranged;

/// Skill ids of the abilities (`EQ::skills`).
pub(crate) mod sk {
    pub const ARCHERY: usize = 7;
    pub const BACKSTAB: usize = 8;
    pub const BASH: usize = 10;
    pub const DRAGON_PUNCH: usize = 21;
    pub const EAGLE_STRIKE: usize = 23;
    pub const FLYING_KICK: usize = 26;
    pub const HIDE: usize = 29;
    pub const KICK: usize = 30;
    pub const ROUND_KICK: usize = 38;
    pub const SNEAK: usize = 42;
    pub const THROWING: usize = 51;
    pub const TIGER_CLAW: usize = 52;
    pub const TAUNT: usize = 73;
    pub const FRENZY: usize = 74;
}

/// `SpecialAbility::` ids used here (the indexes into `Mob::special`).
pub(crate) mod spec {
    pub const SUMMON: usize = 1;
    pub const ENRAGE: usize = 2;
    pub const RAMPAGE: usize = 3;
    pub const AREA_RAMPAGE: usize = 4;
    pub const FLURRY: usize = 5;
    pub const TRIPLE_ATTACK: usize = 6;
    pub const QUADRUPLE_ATTACK: usize = 7;
    pub const BANE_ATTACK: usize = 9;
    pub const MAGICAL_ATTACK: usize = 10;
    pub const RANGED_ATTACK: usize = 11;
    pub const RANGED_ATTACK_IMMUNITY: usize = 46;
    pub const MELEE_IMMUNITY: usize = 19;
    pub const MELEE_IMMUNITY_EXCEPT_BANE: usize = 22;
    pub const MELEE_IMMUNITY_EXCEPT_MAGICAL: usize = 23;
    pub const AGGRO_IMMUNITY: usize = 24;
    pub const TAUNT_IMMUNITY: usize = 28;
    pub const LEASH: usize = 32;
    pub const TETHER: usize = 33;
    pub const CLIENT_AGGRO_IMMUNITY: usize = 49;
}

// common/features.h: the reuse times, in seconds
pub(crate) const TAUNT_REUSE: i32 = 5;
pub(crate) const BASH_REUSE: i32 = 5;
pub(crate) const BACKSTAB_REUSE: i32 = 9;
pub(crate) const KICK_REUSE: i32 = 5;
const TAIL_RAKE_REUSE: i32 = 6;
const EAGLE_STRIKE_REUSE: i32 = 5;
const ROUND_KICK_REUSE: i32 = 9;
const TIGER_CLAW_REUSE: i32 = 6;
const FLYING_KICK_REUSE: i32 = 7;
const FRENZY_REUSE: i32 = 10;
const HIDE_REUSE: i32 = 8;
const SNEAK_REUSE: i32 = 7;

// zone/common.h: animations (DoAnim)
/// `NPC::CanTalk`: the races (common/races.h values of its case labels) that speak, sorted
const TALKING_RACES: [u16; 241] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15, 16, 18, 19, 20, 23, 25, 32, 39, 40, 44, 49, 51,
    53, 54, 55, 56, 57, 58, 62, 64, 65, 66, 67, 70, 71, 77, 78, 79, 81, 82, 86, 90, 92, 93, 94, 95,
    98, 99, 101, 103, 110, 111, 112, 123, 126, 127, 128, 130, 131, 136, 138, 139, 140, 144, 150,
    151, 152, 153, 156, 183, 184, 187, 188, 189, 195, 196, 198, 202, 205, 208, 217, 219, 226, 229,
    230, 235, 236, 238, 239, 240, 241, 242, 243, 244, 246, 247, 251, 254, 255, 256, 257, 266, 267,
    270, 271, 277, 278, 283, 284, 286, 288, 289, 290, 291, 292, 293, 294, 295, 296, 297, 298, 299,
    300, 304, 320, 322, 323, 324, 325, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 341,
    342, 359, 360, 361, 362, 364, 365, 366, 368, 369, 385, 386, 392, 393, 394, 395, 396, 397, 398,
    400, 402, 406, 408, 411, 413, 417, 420, 425, 433, 453, 454, 458, 467, 470, 473, 486, 489, 490,
    491, 495, 496, 497, 498, 499, 520, 521, 522, 523, 524, 526, 527, 529, 532, 561, 562, 563, 564,
    565, 566, 568, 570, 574, 575, 579, 587, 588, 602, 604, 605, 607, 610, 617, 622, 624, 626, 637,
    638, 639, 640, 645, 646, 653, 658, 663, 664, 667, 670, 678, 695, 708, 718, 722, 724, 728, 729,
    731,
];

pub(crate) const ANIM_KICK: u8 = 1;
const ANIM_1H_PIERCING: u8 = 2;
const ANIM_1H_WEAPON: u8 = 5;
pub(crate) const ANIM_2H_SLASHING: u8 = 3;
pub(crate) const ANIM_TAIL_RAKE: u8 = 7;
const ANIM_ROUND_KICK: u8 = 11;
const ANIM_FLYING_KICK: u8 = 45;
const ANIM_TIGER_CLAW: u8 = 46;
const ANIM_EAGLE_STRIKE: u8 = 47;

// string ids and message types
const TARGET_OUT_OF_RANGE: u32 = 100;
/// SPELL_NPC_HARM_TOUCH
const SPELL_NPC_HARM_TOUCH: u16 = 929;
const EVADE_SUCCESS: u32 = 343;
const EVADE_FAIL: u32 = 344;
const HIDE_FAIL: u32 = 345;
const HIDE_SUCCESS: u32 = 346;
const SNEAK_SUCCESS: u32 = 347;
const SNEAK_FAIL: u32 = 348;
const TAUNT_TOO_FAR: u32 = 386;
const NPC_ENRAGE_START: u32 = 1042;
const NPC_ENRAGE_END: u32 = 1043;
const NPC_RAMPAGE: u32 = 1044;
const NPC_FLURRY: u32 = 1045;
const FAILED_TAUNT: u32 = 5811;
const AE_RAMPAGE: u32 = 11015;
const RANGED_TOO_CLOSE: u32 = 12698;
const BACKSTAB_WEAPON: u32 = 12874;
const CHAT_WHITE: u32 = 0;
const CHAT_RED: u32 = 13;
const CHAT_YELLOW: u32 = 15;
const CHAT_SKILLS: u32 = 270;
const CHAT_MELEE_CRIT: u32 = 301;
const CHAT_SPELL_FAILURE: u32 = 289;
const CHAT_TOO_FAR_AWAY: u32 = 303;
const CHAT_NPC_RAMPAGE: u32 = 304;
const CHAT_NPC_FLURRY: u32 = 305;
const CHAT_NPC_ENRAGE: u32 = 306;
const CHAT_PET_FLURRY: u32 = 331;

const SLOT_RANGE: i32 = 11;
/// `NPC_RAMPAGE_RANGE2` (common/features.h)
const NPC_RAMPAGE_RANGE2: f32 = 5625.0;
const ENRAGED_TIMER_MS: i32 = 360_000;
const ENRAGED_DURATION_MS: i32 = 10_000;

// item types (EQ::item::ItemType)
const ITEM_1H_PIERCING: u8 = 2;
const ITEM_BOW: u8 = 5;
const ITEM_LARGE_THROWING: u8 = 7;
const ITEM_SHIELD: u8 = 8;
const ITEM_ARMOR: u8 = 10;
const ITEM_SMALL_THROWING: u8 = 19;
const ITEM_ARROW: u8 = 27;
const ITEM_2H_PIERCING: u8 = 35;
const ITEM_MARTIAL: u8 = 45;
const BAG_QUIVER: u8 = 2;

/// What the special attack damage formulas read from an item.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ItemView {
    pub id: u32,
    pub item_type: u8,
    /// the weapon damage with the augments (`GetItemWeaponDamage(true)`)
    pub damage: i64,
    pub ac: i32,
    pub magic: bool,
    pub req_level: u8,
    pub rec_level: u8,
    pub usable: bool,
    pub range: u8,
    pub backstab: i64,
    /// `ExpendableArrow`
    pub expendable_arrow: u16,
    /// (bane body, its amount, bane race, its amount) of the item, then of each augment
    /// (`GetItemBaneDamageBody` / `GetItemBaneDamageRace` with augments)
    pub banes: [(u32, i64, u32, i64); 7],
    pub charges: i16,
    pub weapon_type: bool,
    /// the elemental damage of the item and its augments by type: magic, fire, cold, poison, disease,
    /// chromatic, prismatic, physical, corruption (`GetItemElementalDamage`)
    pub elem: [i32; 9],
}

pub(crate) fn item_view(c: &Client, slot: i16) -> Option<ItemView> {
    let i = c.items.inv.get(slot)?;
    Some(view_of(i, c.pp.race as u16, c.class_, c.class_mask))
}

pub(crate) fn view_of(i: &ItemInstance, race: u16, class: u8, class_mask: u32) -> ItemView {
    let aug = |f: fn(&ItemInstance) -> i64| (0..6).filter_map(|n| i.augment(n)).map(f).sum::<i64>();
    ItemView {
        id: i.id(),
        item_type: i.item.ItemType,
        damage: i64::from(i.item.Damage) + aug(|a| i64::from(a.item.Damage)),
        ac: i.item.AC
            + (0..6)
                .filter_map(|n| i.augment(n))
                .map(|a| a.item.AC)
                .sum::<i32>(),
        magic: i.item.Magic != 0
            || (0..6)
                .filter_map(|n| i.augment(n))
                .any(|a| a.item.Magic != 0),
        // GetItemRequiredLevel(true) / GetItemRecommendedLevel(true): the highest of the item and its augments
        req_level: std::iter::once(i)
            .chain((0..6).filter_map(|n| i.augment(n)))
            .map(|a| a.item.ReqLevel)
            .max()
            .unwrap_or(0),
        rec_level: std::iter::once(i)
            .chain((0..6).filter_map(|n| i.augment(n)))
            .map(|a| a.item.RecLevel)
            .max()
            .unwrap_or(0),
        usable: i.is_equipable_by(race, u16::from(class), class_mask),
        range: i.item.Range,
        backstab: i64::from(i.item.BackstabDmg) + aug(|a| i64::from(a.item.BackstabDmg)),
        expendable_arrow: i.item.ExpendableArrow,
        banes: {
            let mut b = [(0, 0, 0, 0); 7];
            for (k, a) in std::iter::once(i)
                .chain((0..6).filter_map(|n| i.augment(n)))
                .enumerate()
            {
                let it = &a.item;
                b[k] = (
                    it.BaneDmgBody,
                    i64::from(it.BaneDmgAmt),
                    it.BaneDmgRace,
                    i64::from(it.BaneDmgRaceAmt),
                );
            }
            b
        },
        charges: i.charges,
        weapon_type: i.is_weapon(),
        elem: {
            let mut e = [0i32; 9];
            for x in std::iter::once(i).chain((0..6).filter_map(|n| i.augment(n))) {
                if (1..=9).contains(&x.item.ElemDmgType) {
                    e[usize::from(x.item.ElemDmgType) - 1] += i32::from(x.item.ElemDmgAmt);
                }
            }
            e
        },
    }
}

/// The resists `ResistElementalWeaponDmg` reads off the defender.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ElemResists {
    pub mr: i32,
    pub fr: i32,
    pub cr: i32,
    pub pr: i32,
    pub dr: i32,
    pub corrup: i32,
    pub phr: i32,
}

/// `Mob::ResistElementalWeaponDmg`: each elemental amount (magic, fire, cold, poison, disease, chromatic,
/// prismatic, physical, corruption) rolls `Int(0, 200)` against the defender's resist: no more than the
/// resist is nothing, under 100 it is that percent. Chromatic uses the lowest of the five, prismatic their
/// average. `roll` gives the `Int(0, 200)`.
pub(crate) fn resist_elemental_weapon_dmg(
    elem: [i32; 9],
    r: ElemResists,
    roll: &mut dyn FnMut() -> i32,
) -> i32 {
    let mut one = |amount: i32, resist: i32| -> i32 {
        if amount == 0 || resist >= 201 {
            return 0;
        }
        let v = roll() - resist;
        if v < 1 {
            0
        } else if v < 100 {
            amount * v / 100
        } else {
            amount
        }
    };
    let [
        magic,
        fire,
        cold,
        poison,
        disease,
        chromatic,
        prismatic,
        physical,
        corruption,
    ] = elem;
    let lowest = r.fr.min(r.cr).min(r.mr).min(r.dr).min(r.pr);
    let average = (r.fr + r.cr + r.mr + r.dr + r.pr) / 5;
    // the C++ rolls in this order
    one(magic, r.mr)
        + one(fire, r.fr)
        + one(cold, r.cr)
        + one(poison, r.pr)
        + one(disease, r.dr)
        + one(corruption, r.corrup)
        + one(chromatic, lowest)
        + one(prismatic, average)
        + one(physical, r.phr)
}

/// What `GetBaseSkillDamage` needs to know about the attacker.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DamageSource {
    pub level: u8,
    pub skill_level: i32,
    pub is_client: bool,
    /// something is in the primary slot (frenzy)
    pub primary: bool,
    /// the armor class of the boots (`GetItemArmorClass(true)`), 0 when none
    pub feet_ac: i32,
    /// the armor class of the shield or two-hander used to bash; `None` bashes for 0
    pub bash_ac: Option<i32>,
    /// a client's backstab base from a piercing primary; `None` keeps the base of 3
    pub backstab_base: Option<i64>,
    /// an NPC's min and max damage (backstab)
    pub npc_damage: Option<(i64, i64)>,
}

/// `Mob::GetBaseSkillDamage` (the item-bound extras like elemental and bane backstab bonuses and
/// the `SkillDamageAmount` percent mode are not ported).
pub(crate) fn base_skill_damage(rules: &Rules, s: usize, d: &DamageSource) -> i64 {
    let base_rule = match s {
        sk::ARCHERY => "Combat:ArcheryBaseDamage",
        sk::BACKSTAB => "Combat:BackstabBaseDamage",
        sk::BASH => "Combat:BashBaseDamage",
        sk::DRAGON_PUNCH => "Combat:DragonPunchBaseDamage",
        sk::EAGLE_STRIKE => "Combat:EagleStrikeBaseDamage",
        sk::FLYING_KICK => "Combat:FlyingKickBaseDamage",
        sk::FRENZY => "Combat:FrenzyBaseDamage",
        sk::KICK => "Combat:KickBaseDamage",
        sk::ROUND_KICK => "Combat:RoundKickBaseDamage",
        sk::THROWING => "Combat:ThrowingBaseDamage",
        sk::TIGER_CLAW => "Combat:TigerClawBaseDamage",
        _ => return 0,
    };
    let mut base = i64::from(rules.i(base_rule));
    let sl = d.skill_level;
    let level = i32::from(d.level);
    match s {
        sk::DRAGON_PUNCH | sk::EAGLE_STRIKE | sk::TIGER_CLAW => {
            base += [25, 75, 125, 175].iter().filter(|&&t| sl >= t).count() as i64;
            base
        }
        sk::FRENZY => {
            let mut b = base as i32;
            if d.is_client && d.primary {
                if level > 15 {
                    b += level - 15;
                }
                b = b.min(23);
                if level > 50 {
                    b += 2;
                }
                if level > 54 {
                    b += 1;
                }
                if level > 59 {
                    b += 1;
                }
            }
            i64::from(b)
        }
        sk::FLYING_KICK => {
            let skill_bonus = sl as f32 / 9.0;
            let ac_bonus = (d.feet_ac as f32 / 25.0).min(skill_bonus);
            base + i64::from((ac_bonus + skill_bonus) as i32)
        }
        sk::KICK | sk::ROUND_KICK => {
            let skill_bonus = sl as f32 / 10.0;
            let ac_bonus = d.feet_ac as f32 / 25.0;
            base += i64::from(sl >= 75) + i64::from(sl >= 175);
            base + i64::from((ac_bonus + skill_bonus) as i32)
        }
        sk::BASH => {
            let skill_bonus = sl as f32 / 10.0;
            let Some(ac) = d.bash_ac else { return 0 };
            let ac_bonus = (ac as f32 / rules.r("Combat:BashACBonusDivisor")).min(skill_bonus);
            base + i64::from((ac_bonus + skill_bonus) as i32)
        }
        sk::BACKSTAB => {
            let mut skill_bonus = sl as f32 * 0.02;
            let mut b = 3i64;
            if d.is_client {
                if let Some(v) = d.backstab_base {
                    b = v;
                }
            } else if let Some((min, max)) = d.npc_damage {
                b = (((max - min) as f64) / f64::from(rules.r("NPC:NPCBackstabMod"))).round()
                    as i64;
                skill_bonus /= 3.0;
            }
            (b as f32 * (skill_bonus + 2.0)) as i64
        }
        _ => 0,
    }
}

/// `Mob::GetRangeDistTargetSizeMod`
pub(crate) fn range_size_mod(a_size: f32, b_size: f32) -> f32 {
    let tsize = a_size.max(b_size);
    let m = if tsize < 10.0 {
        18.0
    } else if tsize < 15.0 {
        20.0 + 4.0 * (tsize - 10.0)
    } else if tsize <= 20.0 {
        42.0 + 5.8 * (tsize - 15.0)
    } else {
        75.0
    };
    m + 2.0
}

/// What `Client::CheckIncreaseSkill` reads of an NPC it is tried against (see `Server::skill_target`).
#[derive(Clone)]
pub(crate) struct SkillFoe {
    pub(crate) id: u16,
    level: u8,
    immune: bool,
    /// `GetCleanName()` for the player event log
    name: Vec<u8>,
}

/// Who a skill-up is tried against.
pub(crate) enum SkillTarget {
    Nobody,
    /// An entity, read when the roll comes: no NPC, no raise.
    Live(u16),
    /// An NPC seen before a swing that may kill it: its level and immunities are read live while it exists (client.cpp:3067-3076),
    /// and from this once it is gone, for the C++ mob outlives its death for the rest of the round.
    Seen(SkillFoe),
    /// A player seen before a swing that may kill it: its id is its corpse's by then, which is no reason to end the try before
    /// the event (the C++ mob is the dead client, still no target for a skill-up, client.cpp:3058-3077).
    SeenClient,
}

/// The chance, in percent, `Client::CheckIncreaseSkill` rolls against.
pub(crate) fn skill_up_chance(rules: &Rules, skillval: i32, chancemodi: i32) -> f64 {
    let max = rules.i("Character:SkillUpMaximumChancePercentage");
    let min = rules.i("Character:SkillUpMinimumChancePercentage");
    if max + chancemodi - min <= min {
        f64::from(min)
    } else {
        let working = f64::from(max - min + chancemodi) * 0.99f64.powi(skillval) + f64::from(min);
        working * f64::from(rules.i("Character:SkillUpModifier")) / 100.0
    }
}

/// `ExtraAttackOptions` (zone/common.h) as far as the ported attack path reads it, plus which
/// special attack is running (`m_specialattacks`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AttackCtx {
    pub special: Special,
    pub damage_percent: f32,
    pub damage_flat: i64,
    /// the rampage damage modifier in percent (`GetSpecialAbilityParam(Rampage, 2)`), 0 = none
    pub spec_mod: i32,
    /// `ExtraAttackOptions::armor_pen_percent` (0..1) and `armor_pen_flat` (parameters 4 and 5)
    pub armor_pen_percent: f32,
    pub armor_pen_flat: i32,
    /// `ExtraAttackOptions::hate_percent` and `hate_flat`
    pub hate_percent: f32,
    pub hate_flat: i32,
}
impl Default for AttackCtx {
    fn default() -> Self {
        Self {
            special: Special::None,
            damage_percent: 1.0,
            damage_flat: 0,
            spec_mod: 0,
            armor_pen_percent: 0.0,
            armor_pen_flat: 0,
            hate_percent: 1.0,
            hate_flat: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Special {
    None,
    Rampage,
    AreaRampage,
}

impl AttackCtx {
    /// What MeleeMitigation reads of the options: None when they carry no armor penetration.
    pub fn armor_pen(&self) -> Option<eq_formulas::combat::ArmorPen> {
        (self.armor_pen_percent != 0.0 || self.armor_pen_flat != 0).then_some(
            eq_formulas::combat::ArmorPen {
                armor_pen_percent: self.armor_pen_percent,
                armor_pen_flat: self.armor_pen_flat,
            },
        )
    }

    /// `CombatDamage_Struct::special`
    pub fn packet_special(&self) -> u8 {
        match self.special {
            Special::AreaRampage => 1,
            Special::Rampage => 2,
            Special::None => 0,
        }
    }
}

/// The attack options an NPC's special ability parameters give `Flurry` (parameter 2 is the
/// damage percent) or `Rampage` and `AreaRampage` (parameter 2 is the damage modifier); parameter
/// 3 is the flat damage for all three, 4 and 5 the armor penetration (percent, flat).
/// shortcut: the crit options (6 and 7: crit_percent, crit_flat) are not ported; upgrade when TryCriticalHit
/// takes the options.
fn extra_options(params: &[i32], flurry: bool, special: Special) -> AttackCtx {
    let mut o = AttackCtx {
        special,
        ..AttackCtx::default()
    };
    if params[2] > 0 {
        if flurry {
            o.damage_percent = params[2] as f32 / 100.0;
        } else {
            o.spec_mod = params[2];
        }
    }
    if params[3] > 0 {
        o.damage_flat = i64::from(params[3]);
    }
    if params.get(4).is_some_and(|&p| p > 0) {
        o.armor_pen_percent = params[4] as f32 / 100.0;
    }
    if let Some(&p) = params.get(5).filter(|&&p| p > 0) {
        o.armor_pen_flat = p;
    }
    o
}

/// The item of `slot` that `Client::SetAttackTimer` times (upstream 1d9cb5c attack.cpp:6650-6681): a common item with damage and delay
/// and a type it can swing. `ItemInstance::is_weapon` is not it: that one lets an arrow without a delay through, and any type.
pub(crate) fn timed_item(c: &Client, slot: i16) -> Option<&crate::item_instance::ItemInstance> {
    c.items.inv.get(slot).filter(|i| {
        let t = i.item.ItemType;
        i.item.ItemClass == 0
            && i.item.Damage != 0
            && i.item.Delay != 0
            && (t <= ITEM_LARGE_THROWING || t == ITEM_MARTIAL || t == ITEM_2H_PIERCING)
    })
}

/// `Client::SetAttackTimer` for the range slot: the shot delay in milliseconds (upstream 1d9cb5c attack.cpp:6650-6705). An item it
/// times gives its own delay; any other (a small thrown item, a bow with no damage, no item) is no weapon to it and gives the
/// hand to hand delay. A bow it times gets the quiver haste (`Client::GetQuiverHaste`) but never less than
/// `Combat:QuiverHasteCap` milliseconds; everything else gets the Hundred Hands change.
pub(crate) fn ranged_timer_ms(
    c: &Client,
    data: &crate::combat_data::CombatData,
    rules: &Rules,
) -> u32 {
    let m = client_mob(c, data, rules);
    let item = timed_item(c, invslot::slotRange);
    let delay = item.map_or_else(
        || crate::combat::fist(c, rules).1,
        |i| i32::from(i.item.Delay),
    );
    // `Client::GetHaste()` is `Client::CalcHaste`'s (client.h:600, capped at the level plus 25), not `Mob::GetHaste`
    let haste = rules.f().client_calc_haste(&m, &rules.formula);
    let mut ms = crate::combat::delay_ms(100 * delay, haste, 1) as i32;
    if item.is_some_and(|b| b.item.ItemType == ITEM_BOW) {
        ms = (ms - quiver_haste(c, ms)).max(rules.i("Combat:QuiverHasteCap"));
    } else {
        let hh = m.itembonuses.hundred_hands + m.spellbonuses.hundred_hands;
        ms = crate::combat::hundred_hands_delay(
            100 * delay,
            ms as u32,
            hh,
            rules.b("Spells:Jun182014HundredHandsRevamp"),
        ) as i32;
    }
    ms.max(rules.i("Combat:MinHastedDelay")).max(1) as u32
}

/// `SetAttackTimer()` of the range slot when `/autoattack off` has disabled the ranged timer (`reinit = !Enabled()`): enabled
/// again with the shot delay, the clock where it was, so a timer whose time ran out is up at once. Every `CalcBonuses` ends
/// in it, so does the start of the auto attack, the auto fire and the ranged command.
pub(crate) fn reenable_ranged_timer(
    c: &mut Client,
    data: &crate::combat_data::CombatData,
    rules: &Rules,
) {
    if c.combat.ranged.is_off() {
        let ms = ranged_timer_ms(c, data, rules);
        c.combat.ranged.reenable(ms);
        c.combat.ranged_ms = ms;
    }
}

/// `Client::GetQuiverHaste(delay)`: the first quiver among the general slots with a weight reduction
/// (`BagWR`) takes that percent / 4 of the delay off (and 1 more); 0 without one.
pub(crate) fn quiver_haste(c: &Client, delay: i32) -> i32 {
    for slot in invslot::GENERAL_BEGIN..=invslot::GENERAL_END {
        if let Some(i) = c.items.inv.get(slot)
            && i.is_class_bag()
            && i.item.BagType == crate::item_data::item::BAG_TYPE_QUIVER
            && i.item.BagWR > 0
        {
            return (f32::from(i.item.BagWR) * 0.0025 * delay as f32 + 1.0) as i32;
        }
    }
    0
}

pub(crate) fn hp_ratio(cur: i64, max: i64) -> f32 {
    cur as f32 * 100.0 / max.max(1) as f32
}

impl Server {
    pub(crate) fn roll(&mut self, pct: i32) -> bool {
        let Some(z) = self.zone.as_mut() else {
            return false;
        };
        FormulaRandom(z.spawns.random.as_mut()).roll(pct)
    }

    pub(crate) fn roll_int(&mut self, lo: i32, hi: i32) -> i32 {
        let Some(z) = self.zone.as_mut() else {
            return lo;
        };
        z.spawns.random.int(lo, hi)
    }

    pub(crate) fn roll_real(&mut self, lo: f64, hi: f64) -> f64 {
        let Some(z) = self.zone.as_mut() else {
            return lo;
        };
        z.spawns.random.real(lo, hi)
    }

    /// The formula snapshot of a client or NPC.
    /// Boxed: a `Mob` is 18 KB and a debug build keeps several of them in one combat call chain.
    pub(crate) fn fighter(&self, id: u16) -> Option<Box<Mob>> {
        if let Some(c) = self.entity.clients.get(&id) {
            return Some(Box::new(client_mob(c, &self.combat_data, &self.rules)));
        }
        self.entity
            .npcs
            .get(&id)
            .map(|n| Box::new(npc_mob(n, &self.combat_data, &self.rules)))
    }

    /// The skill a client's shot with `range_item` trains and shoots with (`ZoneHooks::ranged_skill`):
    /// Archery unless a fork names another skill the client can hold.
    fn ranged_skill_slot(&self, id: u16, range_item: u32) -> usize {
        self.hooks
            .ranged_skill(self, id, range_item)
            .filter(|&s| s <= self.highest_skill())
            .unwrap_or(sk::ARCHERY)
    }

    /// `fighter` of a shooter: with a fork's ranged skill the Archery value the shot reads is that skill's
    fn shooter(&self, id: u16, range_item: u32) -> Option<Box<Mob>> {
        let mut a = self.fighter(id)?;
        let s = self.ranged_skill_slot(id, range_item);
        if s != sk::ARCHERY
            && let Some(c) = self.entity.clients.get(&id)
        {
            // 0xFFFFFFFF marks a skill the class cannot have: no value
            a.skill[sk::ARCHERY] = u16::try_from(c.pp.skills[s]).unwrap_or(0);
        }
        Some(a)
    }

    /// The attacker's own check, `GetHP() < 0` of `Mob::Attack` (attack.cpp:1578-1582), and a client's `dead`: a living NPC, or a client
    /// with hit points left. A player a delayed death keeps at -1..-10 is not one (it is no `HasDied` either: see [`Self::has_died`]).
    pub(crate) fn fighter_alive(&self, id: u16) -> bool {
        if let Some(c) = self.entity.clients.get(&id) {
            return !c.combat.dead && c.combat_hp() >= 0;
        }
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| !n.p_depop && n.current_hp > 0)
    }

    /// What `IsAttackAllowed` asks of the target (aggro.cpp:722-972): it resolves and is no corpse (a corpse falls to the `return false`
    /// at the end, :972). No hit points: a player at -1..-10 can be hit, and so can an NPC at 0. A client that is `dead` is refused by the
    /// callers (`Mob::Attack`, attack.cpp:1580; the special attacks, special_attacks.cpp:219 and :2623), folded in here.
    pub(crate) fn attackable_target(&self, id: u16) -> bool {
        if let Some(c) = self.entity.clients.get(&id) {
            return !c.combat.dead;
        }
        self.entity.npcs.get(&id).is_some_and(|n| !n.p_depop)
    }

    /// `IsCorpse()` of a mob a list names, or a mob that is gone: an NPC that is gone or depopping (a client is never a corpse
    /// under its own id).
    pub(crate) fn corpse_or_gone(&self, id: u16) -> bool {
        !self.entity.clients.contains_key(&id)
            && self.entity.npcs.get(&id).is_none_or(|n| n.p_depop)
    }

    /// `Mob::GetHPRatio`
    pub(crate) fn fighter_hp_ratio(&self, id: u16) -> f32 {
        if let Some(n) = self.entity.npcs.get(&id) {
            return hp_ratio(n.current_hp, n.max_hp);
        }
        self.fighter(id).map_or(100.0, |m| m.hp_ratio)
    }

    pub(crate) fn fighter_hp(&self, id: u16) -> i64 {
        if let Some(c) = self.entity.clients.get(&id) {
            return c.combat_hp();
        }
        self.entity.npcs.get(&id).map_or(0, |n| n.current_hp)
    }

    /// `Mob::IsAttackAllowed`: a living client or NPC other than the attacker. Pets count as their
    /// owner; two players may fight when both carry the PVP flag or duel each other. (A PVP region counts
    /// through `get_pvp`.)
    /// A mob of body type NoTarget (11) or NoTarget2 (60) can be neither attacked nor cast on, except a swarm
    /// pet when `Pets:UnTargetableSwarmPet` makes the pets untargetable by body type (`IsAttackAllowed`,
    /// `SpellOnTarget`).
    pub(crate) fn untargetable(&self, target: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&target) else {
            return false;
        };
        matches!(n.bodytype, 11 | 60)
            && !(self.rules.b("Pets:UnTargetableSwarmPet") && n.swarm.is_some())
    }

    /// The special abilities of `Mob::IsAttackAllowed`: nobody may harm an NPC with `HarmFromClientImmunity` (35),
    /// no client one with `ClientDamageImmunity` (47), no NPC one with `NPCDamageImmunity` (48).
    pub(crate) fn harm_immune(&self, source: u16, target: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&target) else {
            return false;
        };
        // (aggro.cpp:743-755: BotDamageImmunity for a bot, NPCDamageImmunity for an NPC, which a bot is not)
        let bot = self
            .entity
            .npcs
            .get(&source)
            .is_some_and(|s| s.bot.is_some());
        n.ai.special[35] != 0
            || (n.ai.special[47] != 0 && self.entity.clients.contains_key(&source))
            || (n.ai.special[57] != 0 && bot)
            || (n.ai.special[48] != 0 && self.entity.npcs.contains_key(&source) && !bot)
    }

    /// `Mob::IsAttackAllowed(target)` as a script asks it: a mob may attack itself ("you can attack yourself", before any
    /// other check). Every other caller of `attack_allowed` is a combat path that never targets itself (upstream's
    /// callers rule the caster out before they ask), and keeps the stricter answer.
    pub(crate) fn is_attack_allowed(&self, source: u16, target: u16) -> bool {
        (source == target && self.entity.mob_ref(source).is_some())
            || self.attack_allowed(source, target)
    }

    pub(crate) fn attack_allowed(&self, source: u16, target: u16) -> bool {
        source != target
            && self.fighter_alive(source)
            && self.attackable_target(target)
            && self.attack_allowed_rules(source, target)
    }

    /// `Mob::IsAttackAllowed` itself (aggro.cpp:722-760 and on) for two different mobs: the zone, the immunities, the owners and the
    /// PvP matrix. It has no check of either one's hit points or death, which `attack_allowed` adds (an attacker a riposte left at -5,
    /// a target that is leaving), so a caller that is `IsAttackAllowed` and no more asks this.
    pub(crate) fn attack_allowed_rules(&self, source: u16, target: u16) -> bool {
        // the first line of upstream's IsAttackAllowed (aggro.cpp:730): nothing is attacked in a zone that does no combat
        // (found by the melee differential scenarios: a monk's kick in West Freeport landed here and not upstream)
        if self.zone.as_ref().is_some_and(|z| !z.can_combat) {
            return false;
        }
        if self.harm_immune(source, target) {
            return false;
        }
        if self.untargetable(target) {
            return false;
        }
        // a mount cannot be attacked
        if self.entity.npcs.get(&target).is_some_and(|n| n.is_horse) {
            return false;
        }
        // can't damage own pet (aggro.cpp:763-770): `GetOwner()` of any kind, an NPC's pet included; it falls back to the swarm
        // owner (mob.cpp:4526-4538)
        let owner_of = |id: u16| {
            self.entity
                .npcs
                .get(&id)
                .and_then(|n| Self::owner_of_npc(n))
        };
        if owner_of(target) == Some(source) || owner_of(source) == Some(target) {
            return false;
        }
        let bot_owner = |id: u16| {
            self.entity
                .npcs
                .get(&id)
                .and_then(|n| n.bot.as_deref())
                .map(|b| b.owner)
        };
        // a bot's pet answers through its bot, which is no NPC to the matrix (bot.h:326): `Bot::IsBotAttackAllowed`
        // (bot.cpp:5663) decides, not "client vs npc"
        let bot_of_pet = |id: u16| owner_of(id).filter(|&o| bot_owner(o).is_some());
        let pet_of_a_bot = bot_of_pet(target).is_some();
        let (source, target) = (
            bot_of_pet(source).unwrap_or(source),
            bot_of_pet(target).unwrap_or(target),
        );
        let (our_owner, target_owner) = (self.ultimate_owner(source), self.ultimate_owner(target));
        if target_owner == source || our_owner == target {
            return false;
        }
        // Mob::IsAttackAllowed's bot logic (aggro.cpp:766, with `Bot::IsBotAttackAllowed`): a bot never attacks what
        // belongs to a client or a bot (its own owner, other bots, their pets), and a bot is a client's pet for the
        // matrix: the client cannot hit it (its owner) and another client may only with both in PvP.
        if let Some(our) = bot_owner(source) {
            let their = match bot_owner(target) {
                Some(o) => o,
                None => Some(target_owner),
            };
            if let Some(t) = their
                && (Some(t) == our
                    || self.entity.clients.contains_key(&t)
                    || bot_owner(t).is_some())
            {
                return false;
            }
            if our == Some(target) {
                return false;
            }
        }
        if let Some(Some(owner)) = bot_owner(target) {
            // a bot's pet: both flagged, the player's own bot's too; no duel, which is between two clients
            if pet_of_a_bot && let Some(a) = self.entity.clients.get(&our_owner) {
                return a.get_pvp() && self.entity.clients.get(&owner).is_some_and(|b| b.get_pvp());
            }
            if owner == source {
                return false;
            }
            if self.entity.clients.contains_key(&our_owner) {
                return self.pvp_allowed(our_owner, owner, false);
            }
        }
        let client = |id| self.entity.clients.contains_key(&id);
        // a client a GM turned into an NPC (`_BECOMENPC`): another client may fight it only up to its level cap
        let cap_of = |id| self.entity.clients.get(&id).and_then(|c| c.become_npc);
        match (client(our_owner), client(target_owner)) {
            (true, true) => match (cap_of(our_owner), cap_of(target_owner)) {
                (None, None) => self.pvp_allowed(our_owner, target_owner, false),
                (Some(_), Some(_)) => true,
                (Some(cap), None) => i32::from(self.entity.clients[&target_owner].level) <= cap,
                (None, Some(cap)) => i32::from(self.entity.clients[&our_owner].level) <= cap,
            },
            // client vs NPC, NPC vs client and NPC vs NPC
            _ => true,
        }
    }

    /// The client vs client branch of `IsAttackAllowed` (`beneficial` false) and `IsBeneficialAllowed`.
    pub(crate) fn pvp_allowed(&self, a: u16, b: u16, beneficial: bool) -> bool {
        let (Some(c1), Some(c2)) = (self.entity.clients.get(&a), self.entity.clients.get(&b))
        else {
            return false;
        };
        let (p1, p2) = (c1.get_pvp(), c2.get_pvp());
        if if beneficial { p1 == p2 } else { p1 && p2 } {
            return true;
        }
        c1.dueling && c2.dueling && c1.duel_target == b && c2.duel_target == a
    }

    /// `EntityList::MessageCloseString(sender, skipsender, range, type, string_id, name...)`
    pub(crate) fn message_close_string(
        &mut self,
        from: Body,
        range: f32,
        typ: u32,
        string_id: u32,
        args: &[&[u8]],
    ) {
        for c in self.entity.clients.values_mut() {
            if dist_squared((&*c).into(), from) <= range * range {
                c.message_string_args(typ, string_id, args);
            }
        }
    }

    /// `Mob::DoRiposte`'s "You cannot see your target." (CANT_SEE_TARGET, Chat::TooFarAway) for a riposter that is not facing.
    pub(crate) fn riposter_cannot_see(&mut self, defender: u16) {
        const TOO_FAR_AWAY: u32 = 303;
        const CANT_SEE_TARGET: u32 = 108;
        if let Some(c) = self.entity.clients.get_mut(&defender) {
            c.message_string(TOO_FAR_AWAY, CANT_SEE_TARGET);
        }
    }

    /// `Mob::DoAnim` (throttled by the 100 ms attack animation timer).
    pub(crate) fn do_anim(&mut self, id: u16, action: u8) {
        self.do_anim_speed(id, action, 10);
    }

    /// `Mob::DoAnim(animation_id, animation_speed)`: a speed of 0 is 10.
    pub(crate) fn do_anim_speed(&mut self, id: u16, action: u8, speed: u8) {
        let Some(from) = self.combat_body(id) else {
            return;
        };
        let ready = if let Some(c) = self.entity.clients.get_mut(&id) {
            c.combat.timers.animation.check()
        } else if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.timers.animation.check()
        } else {
            return;
        };
        if ready {
            let packet = Animation_Struct {
                spawnid: id,
                speed: if speed == 0 { 10 } else { speed },
                action,
            };
            self.queue_melee_near(from, id, id, OP_Animation, pod::bytes(&packet));
        }
    }

    /// `Client::CheckIncreaseSkill` (EVENT_SKILL_UP and EVENT_USE_SKILL are raised; the player
    /// event log is not). The new value is sent and saved at the next
    /// `flush_skill_saves`.
    pub(crate) fn check_increase_skill(
        &mut self,
        id: u16,
        s: usize,
        against: Option<u16>,
        chancemodi: i32,
    ) -> bool {
        let target = against.map_or(SkillTarget::Nobody, SkillTarget::Live);
        self.check_increase_skill_target(id, s, &target, chancemodi)
    }

    /// The mob `t` as a skill-up is tried against it later, taken before a swing that may kill it: an NPC as it is then
    /// ([`SkillTarget::Seen`]), a player as a [`SkillTarget::SeenClient`].
    pub(crate) fn skill_target(&self, t: u16) -> SkillTarget {
        if self.entity.clients.contains_key(&t) {
            return SkillTarget::SeenClient;
        }
        self.skill_foe(t, true)
            .map_or(SkillTarget::Live(t), SkillTarget::Seen)
    }

    /// The NPC `t` as `CheckIncreaseSkill` reads it; its name only for a snapshot (a skill-up names a live one when it comes).
    fn skill_foe(&self, t: u16, with_name: bool) -> Option<SkillFoe> {
        let n = self.entity.npcs.get(&t)?;
        Some(SkillFoe {
            id: t,
            level: n.level,
            immune: n.ai.special[spec::AGGRO_IMMUNITY] != 0
                || n.ai.special[spec::CLIENT_AGGRO_IMMUNITY] != 0,
            name: if with_name {
                self.clean_name(t)
            } else {
                vec![]
            },
        })
    }

    /// [`Self::check_increase_skill`] against a [`SkillTarget`].
    pub(crate) fn check_increase_skill_target(
        &mut self,
        id: u16,
        s: usize,
        against: &SkillTarget,
        chancemodi: i32,
    ) -> bool {
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        // Client::CheckIncreaseSkill: no skill-ups while dead or charmed (IsAIControlled)
        if c.combat.dead || c.charmed_by.is_some() || s > self.highest_skill() {
            return false;
        }
        // a target that is a corpse by now ends it before the event (`IsCorpse()`, client.cpp:3047)
        if let SkillTarget::Live(t) = against
            && self.entity.corpses.contains_key(t)
        {
            return false;
        }
        let skillval = c.pp.skills[s] as i32;
        let cap = self
            .combat_data
            .client_cap(c.class_, c.class_mask, c.level, s);
        let level = c.level;
        // GetMaxSkillAfterSpecializationRules(skillid, MaxSkill(skillid)): at most one specialization above 50
        let maxskill = i32::from(self.max_skill_after_specialization(id, s, cap));
        // EVENT_USE_SKILL: "skill, value", before any check of the target
        if self
            .quests
            .as_ref()
            .is_some_and(|q| q.event_mentioned("use_skill"))
        {
            self.quest_event_player(
                crate::quest::Event::UseSkill,
                id,
                &format!("{s} {skillval}"),
            );
        }
        // no skill-ups on clients, corpses, aggro-immune or gray targets
        let foe = match against {
            SkillTarget::Nobody => None,
            SkillTarget::Live(t) => match self.skill_foe(*t, false) {
                Some(f) => Some(f),
                None => return false,
            },
            SkillTarget::Seen(f) => Some(self.skill_foe(f.id, false).unwrap_or_else(|| f.clone())),
            // no skill-ups on clients
            SkillTarget::SeenClient => return false,
        };
        if let Some(foe) = &foe
            && (foe.immune
                || self
                    .rules
                    .f()
                    .level_con(&self.rules.formula, level, foe.level)
                    == eq_formulas::exp::con::GRAY)
        {
            return false;
        }
        if skillval >= maxskill {
            return false;
        }
        let chance = skill_up_chance(&self.rules, skillval, chancemodi);
        let chance = self
            .mod_value("GetSkillUpChance", &[id], |srv| {
                use eq_quest_lua::ModVal::Num;
                vec![
                    ("self", srv.mod_mob(id)),
                    ("chance", Num(chance)),
                    ("skill_id", Num(s as f64)),
                    ("skill_value", Num(skillval.into())),
                ]
            })
            .unwrap_or(chance);
        if self.roll_real(0.0, 99.0) >= chance {
            return false;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        let value = (skillval + 1) as u32;
        c.pp.skills[s] = value;
        let mut b = (s as u32).to_le_bytes().to_vec();
        b.extend(value.to_le_bytes());
        c.queue(OP_SkillUpdate, b);
        self.skill_saves.push((c.character_id, s, value as u16));
        self.pe_skill_up(
            id,
            s,
            value as i32,
            maxskill,
            foe.map(|f| {
                if f.name.is_empty() {
                    self.clean_name(f.id)
                } else {
                    f.name
                }
            }),
        );
        // EVENT_SKILL_UP: "skill, new value, maximum, is a tradeskill (0)"
        self.quest_event_player(
            crate::quest::Event::SkillUp,
            id,
            &format!("{s} {value} {maxskill} 0"),
        );
        true
    }

    /// `SaveCharacterSkill` for the skill-ups since the last call.
    /// Written behind: each is a commit, in combat.
    pub(crate) async fn flush_skill_saves(&mut self) {
        if self.db.pool.is_none() {
            // no database (unit tests): nothing to save to
            self.skill_saves.clear();
            return;
        }
        for (char_id, s, value) in std::mem::take(&mut self.skill_saves) {
            let sql = format!(
                "REPLACE INTO `{}` (id, skill_id, value) VALUES ({char_id}, {s}, {value})",
                self.db.t("character_skills")
            );
            self.queue_sql(char_id, sql).await;
        }
    }

    /// The bane damage of a weapon against a target (`Mob::CheckBaneDamage`): the item's and its augments'.
    pub(crate) fn bane_damage(w: &ItemView, against: &Mob) -> i64 {
        let mut bane = 0;
        for &(body, amt, race, race_amt) in &w.banes {
            if body != 0 && body == u32::from(against.bodytype) {
                bane += amt;
            }
            if race != 0 && race == u32::from(against.race) {
                bane += race_amt;
            }
        }
        bane
    }

    /// The elemental part of `Mob::GetWeaponDamage`: the elemental damage of the weapon and its augments,
    /// each amount rolled against the target's resist (`ResistElementalWeaponDmg`); nothing against a target
    /// with `SpecialAbility::MagicImmunity`.
    pub(crate) fn weapon_elemental_damage(&mut self, against: &Mob, w: &ItemView) -> i64 {
        if against.special[eq_formulas::mob::special::MAGIC_IMMUNITY] != 0
            || w.elem.iter().all(|&e| e == 0)
        {
            return 0;
        }
        let resists = ElemResists {
            mr: against.mr,
            fr: against.fr,
            cr: against.cr,
            pr: against.pr,
            dr: against.dr,
            corrup: against.corrup,
            phr: against.phr,
        };
        i64::from(resist_elemental_weapon_dmg(w.elem, resists, &mut || {
            self.roll_int(0, 200)
        }))
    }

    /// `Mob::GetWeaponDamage` with its elemental part, for the damage of a hit (`weapon_damage_against` alone
    /// tells whether the weapon can hurt the target): the elemental damage joins a weapon that can.
    pub(crate) fn weapon_damage_rolled(
        &mut self,
        attacker: u16,
        against: &Mob,
        item: Option<&ItemView>,
        gm_invul: bool,
    ) -> i64 {
        let dmg = self.weapon_damage_against(attacker, against, item, gm_invul);
        let Some(w) = item else {
            return dmg;
        };
        // the 0 or 1 against a target that only a bane weapon hurts comes back as it is
        if dmg <= 0
            || (against.special[spec::MELEE_IMMUNITY_EXCEPT_BANE] != 0
                && Self::bane_damage(w, against) == 0)
        {
            return dmg;
        }
        dmg + self.weapon_elemental_damage(against, w)
    }

    /// `Mob::GetWeaponDamage(against, ItemInstance*)` for a client's or an NPC's attack: 0 when
    /// the weapon cannot hurt the target, else the damage (a missing weapon is a fist), without the
    /// elemental part (`weapon_damage_rolled` adds it).
    pub(crate) fn weapon_damage_against(
        &self,
        attacker: u16,
        against: &Mob,
        item: Option<&ItemView>,
        gm_invul: bool,
    ) -> i64 {
        let Some(a) = self.fighter(attacker) else {
            return 0;
        };
        let fist = |s: &Self| {
            s.entity.clients.get(&attacker).map_or_else(
                // an NPC's fist is `Mob::GetHandToHandDamage` too (2 for a class that is no monk or beastlord)
                || {
                    crate::combat::fist_of(
                        (a.class, a.level, a.race),
                        a.get_skill(eq_formulas::mob::skill::HAND_TO_HAND),
                        false,
                        &s.rules,
                    )
                    .0
                    .max(1)
                },
                |c| crate::combat::fist_damage(c, &s.rules).max(1),
            )
        };
        if gm_invul || against.special[spec::MELEE_IMMUNITY] != 0 {
            return 0;
        }
        if let Some(w) = item
            && (i32::from(w.req_level) > i32::from(a.level) || !w.usable)
            && a.is_client
        {
            return 0;
        }
        let level_adjusted = |w: &ItemView| {
            let d = if a.is_client && a.level < w.rec_level {
                i64::from(self.rules.f().calc_recommended_level_bonus(
                    a.level,
                    w.rec_level,
                    w.damage as i32,
                ))
            } else {
                w.damage
            };
            if d <= 0 { 1 } else { d }
        };
        let mut dmg;
        if against.special[spec::MELEE_IMMUNITY_EXCEPT_MAGICAL] != 0 {
            // the NPC's `GetWeaponDamage(ItemData*)`: "on live this occurs for ALL NPC's >= 10"
            if !a.is_client
                && (a.special[spec::MAGICAL_ATTACK] != 0
                    || i32::from(a.level) >= self.rules.i("Combat:NPCAttackMagicLevel"))
            {
                dmg = 1;
            } else if let Some(w) = item {
                // SE_MagicWeapon (117) makes any weapon count
                if !(w.magic || a.spellbonuses.more.magic_weapon || a.itembonuses.more.magic_weapon)
                {
                    return 0;
                }
                dmg = level_adjusted(w);
            } else {
                let gloves = self
                    .entity
                    .clients
                    .get(&attacker)
                    .and_then(|c| item_view(c, invslot::slotHands))
                    .is_some_and(|g| g.magic);
                // Mob::GetClass (attack.cpp:1167); a client through `has_class`, the port's class hook
                if self.entity.clients.get(&attacker).map_or_else(
                    || matches!(a.class, class::MONK | class::BEASTLORD),
                    |c| c.has_class(class::MONK) || c.has_class(class::BEASTLORD),
                ) {
                    if !(gloves || a.level >= 30) {
                        return 0;
                    }
                    dmg = fist(self);
                } else if (self
                    .entity
                    .npcs
                    .get(&attacker)
                    .is_some_and(|n| n.pet.is_some())
                    && i32::from(a.level) >= self.rules.i("Combat:PetAttackMagicLevel"))
                    || gloves
                    || a.special[spec::MAGICAL_ATTACK] != 0
                {
                    // pets would not use this, but it tells whether the hit can land
                    dmg = 1;
                } else {
                    return 0;
                }
            }
        } else if let Some(w) = item {
            dmg = level_adjusted(w);
        } else {
            dmg = fist(self);
        }
        let bane = item.map_or(0, |w| Self::bane_damage(w, against));
        if against.special[spec::MELEE_IMMUNITY_EXCEPT_BANE] != 0 {
            if bane == 0 {
                return i64::from(a.special[spec::BANE_ATTACK] != 0);
            }
            dmg += bane;
        } else {
            dmg += bane;
        }
        dmg.max(0)
    }

    /// The `GetBaseSkillDamage` inputs of an entity.
    pub(crate) fn damage_source(&self, id: u16, s: usize) -> DamageSource {
        let sl = self.fighter(id).map_or(0, |m| m.get_skill(s));
        if let Some(c) = self.entity.clients.get(&id) {
            let primary = item_view(c, invslot::slotPrimary);
            let secondary = item_view(c, invslot::slotSecondary);
            let two_hander = primary.is_some_and(|p| matches!(p.item_type, 1 | 4 | 35));
            let bash_ac = if secondary.is_some_and(|i| i.item_type == ITEM_SHIELD) {
                secondary.map(|i| i.ac)
            } else if two_hander {
                if self.rules.b("Combat:BashTwoHanderUseShoulderAC") {
                    item_view(c, 6).map(|i| i.ac)
                } else {
                    primary.map(|i| i.ac)
                }
            } else {
                None
            };
            let backstab_base = primary
                .filter(|p| p.item_type == ITEM_1H_PIERCING)
                .map(|p| {
                    if p.backstab != 0 {
                        p.backstab
                    } else {
                        p.damage
                    }
                });
            return DamageSource {
                level: c.level,
                skill_level: sl,
                is_client: true,
                primary: primary.is_some(),
                feet_ac: item_view(c, invslot::slotFeet).map_or(0, |i| i.ac),
                bash_ac,
                backstab_base,
                npc_damage: None,
            };
        }
        let (level, dmg) = self.entity.npcs.get(&id).map_or((1, None), |n| {
            let (_, _, t) = crate::combat::npc_damage_values(n);
            (n.level, Some((i64::from(t.0), i64::from(t.1))))
        });
        DamageSource {
            level,
            skill_level: sl,
            is_client: false,
            npc_damage: dmg,
            ..Default::default()
        }
    }

    /// `GetBaseSkillDamage(skill, target)`: a client's backstab with a one handed piercer also adds the
    /// weapon's bane damage against the target (`CheckBaneDamage`), unless `Combat:BackstabIgnoresBane`.
    /// The elemental part (`ResistElementalWeaponDmg`) joins the same way unless `Combat:BackstabIgnoresElemental`.
    pub(crate) fn base_skill_damage_vs(&mut self, id: u16, s: usize, target: u16) -> i64 {
        let mut d = self.damage_source(id, s);
        if s == sk::BACKSTAB
            && let Some(base) = d.backstab_base
            && let Some(w) = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| item_view(c, invslot::slotPrimary))
            && let Some(t) = self.fighter(target)
        {
            let mut extra = 0;
            if !self.rules.b("Combat:BackstabIgnoresBane") {
                extra += Self::bane_damage(&w, &t);
            }
            if !self.rules.b("Combat:BackstabIgnoresElemental") && w.elem.iter().any(|&e| e != 0) {
                let resists = ElemResists {
                    mr: t.mr,
                    fr: t.fr,
                    cr: t.cr,
                    pr: t.pr,
                    dr: t.dr,
                    corrup: t.corrup,
                    phr: t.phr,
                };
                extra += i64::from(resist_elemental_weapon_dmg(w.elem, resists, &mut || {
                    self.roll_int(0, 200)
                }));
            }
            d.backstab_base = Some(base + extra);
        }
        base_skill_damage(&self.rules, s, &d)
    }

    pub(crate) fn base_skill_damage_of(&self, id: u16, s: usize) -> i64 {
        base_skill_damage(&self.rules, s, &self.damage_source(id, s))
    }

    /// The attacker's weapon check for the boots, hands, shield and fists that `kick`, the monk
    /// attacks and `bash` make: `GetWeaponDamage(target, item in slot)`.
    pub(crate) fn slot_weapon_damage(&self, id: u16, target: u16, slot: Option<i16>) -> i64 {
        let Some(d) = self.fighter(target) else {
            return 0;
        };
        let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        let view = slot
            .and_then(|s| self.entity.clients.get(&id).and_then(|c| item_view(c, s)))
            // a bot's worn item
            .or_else(|| slot.and_then(|s| self.bot_item_view(id, s as usize)));
        // armor worn in a slot counts as an armor item: 1 damage, as long as it is not blocked
        // by the magic check
        let armor = view.is_some_and(|v| !v.weapon_type && v.item_type == ITEM_ARMOR);
        if armor && d.special[spec::MELEE_IMMUNITY_EXCEPT_MAGICAL] != 0 {
            return i64::from(
                view.is_some_and(|v| v.magic) && d.special[spec::MELEE_IMMUNITY] == 0 && !gm,
            );
        }
        self.weapon_damage_against(id, &d, view.as_ref(), gm)
    }

    /// The hate a bash adds for the shield in the secondary slot: the shield's own armor class (`item->GetItem()->AC`), not the armor class of the
    /// augments in it. A bot's shield counts only where `bots` says so (`DoSpecialAttackDamage` has a bot's own; the melee skill attack is a
    /// client's).
    fn bash_shield_ac(&self, source: u16, bots: bool) -> Option<i64> {
        if let Some(c) = self.entity.clients.get(&source) {
            return c
                .items
                .inv
                .get(invslot::slotSecondary)
                .filter(|i| i.item.ItemType == ITEM_SHIELD)
                .map(|i| i64::from(i.item.AC));
        }
        if !bots {
            return None;
        }
        // Bot::DoSpecialAttackDamage: the shield a bot wears
        self.bot_item_view(source, 14)
            .filter(|i| i.item_type == ITEM_SHIELD)
            .map(|i| i64::from(i.ac))
    }

    /// `Mob::DoSpecialAttackDamage`
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn do_special_attack_damage(
        &mut self,
        source: u16,
        target: u16,
        s: usize,
        base_damage: i64,
        min_damage: i64,
        hate_override: i64,
        reuse: i32,
    ) {
        Box::pin(self.special_attack_damage_by(
            source,
            target,
            s,
            (base_damage, min_damage, hate_override, reuse),
            false,
        ))
        .await;
    }

    /// `Bot::DoSpecialAttackDamage` (bot.cpp:5255-5302): the special attack of a bot's own class attacks. It is `Mob::DoSpecialAttackDamage`
    /// with a bot's worn shield and off hand focus in a bash's hate (the Mob one has them for a client only, whoever calls it: a script, a
    /// spell), no base damage looked up for a zero one and no `TryCastOnSkillUse`. Not ported: the forced invulnerable hit of the Mob one
    /// (the bot's lets `DoAttack` decide) and the second `CheckNumHitsRemaining`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn do_bot_special_attack_damage(
        &mut self,
        source: u16,
        target: u16,
        s: usize,
        base_damage: i64,
        min_damage: i64,
        hate_override: i64,
        reuse: i32,
    ) {
        Box::pin(self.special_attack_damage_by(
            source,
            target,
            s,
            (base_damage, min_damage, hate_override, reuse),
            true,
        ))
        .await;
    }

    /// `DoSpecialAttackDamage` of the `Mob` (`bot` false) or of the `Bot` (true); `(base damage, min damage, hate override, reuse)`.
    async fn special_attack_damage_by(
        &mut self,
        source: u16,
        target: u16,
        s: usize,
        (base_damage, min_damage, hate_override, reuse): (i64, i64, i64, i32),
        bot: bool,
    ) {
        if !self.attack_allowed(source, target) {
            return;
        }
        let (Some(mut a), Some(d)) = (self.fighter(source), self.fighter(target)) else {
            return;
        };
        let mut base = base_damage;
        if base == 0 && !bot {
            base = self.base_skill_damage_of(source, s);
        }
        let gm_invul = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        let mut invul = base_damage == DMG_INVULNERABLE;
        if gm_invul
            || d.special[spec::MELEE_IMMUNITY] != 0
            || (d.special[spec::MELEE_IMMUNITY_EXCEPT_BANE] != 0 && s != sk::BACKSTAB)
        {
            invul = true;
        }
        let mut hate = base;
        if hate_override > -1 {
            hate = hate_override;
        }
        if s == sk::BASH
            && let Some(ac) = self.bash_shield_ac(source, bot)
        {
            hate += ac;
        }
        if s == sk::BASH {
            hate = self.furious_bash_hate(source, hate, true, bot);
        }
        let (Some(from), Some(to)) = (self.combat_body(source), self.combat_body(target)) else {
            return;
        };
        a.behind = behind(from, to);
        let hand = if matches!(s, sk::THROWING | sk::ARCHERY) {
            SLOT_RANGE
        } else {
            SLOT_PRIMARY
        };
        let hit = DamageHitInfo {
            base_damage: if invul { -1 } else { base },
            min_damage,
            skill: s,
            hand,
            ..Default::default()
        };
        let done = Box::pin(self.finish_special_hit(
            source,
            target,
            a,
            d,
            hit,
            hate,
            from,
            to,
            (0, false),
        ))
        .await;
        // the attacker that lost its target or died stops here (GetTarget, HasDied)
        let has_target = self.entity.clients.get(&source).map_or_else(
            || self.entity.npcs.get(&source).and_then(|n| n.combat.target),
            |c| c.combat.target,
        );
        if has_target.is_none() || self.has_died(source) {
            return;
        }
        if !bot {
            Box::pin(self.try_cast_on_skill_use(source, target, s as i32)).await;
        }
        // TrySkillProc(who, skill, ReuseTime * 1000): its ReuseTime is a uint16, so the product is cut to 16 bits
        // (an NPC's reuse is in milliseconds already: kept)
        let window = u32::from((reuse as u32).wrapping_mul(1000) as u16);
        self.special_attack_skill_procs(source, target, s as i32, window, done > 0)
            .await;
    }

    /// The skill procs of `DoSpecialAttackDamage`: the attempt, then the success when it hit (boxed as a `dyn`
    /// future: a proc can lead back to a special attack, a cycle the `Send` check cannot follow).
    #[inline(never)]
    fn special_attack_skill_procs(
        &mut self,
        source: u16,
        target: u16,
        skill: i32,
        window: u32,
        hit: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            Box::pin(self.try_skill_proc(source, target, skill, window, false, 0)).await;
            if hit {
                Box::pin(self.try_skill_proc(source, target, skill, window, true, 0)).await;
            }
        })
    }

    /// A client's bash: the off hand item's furious bash focus (`GetSpellFuriousBash`: SE_SpellHateMod with
    /// the 999 effect limit) raises the hate by its percent; `tell`: "Your %1 glows red." (GLOWS_RED)
    fn furious_bash_hate(&mut self, source: u16, hate: i64, tell: bool, bots: bool) -> i64 {
        let Some((focus, name)) = self
            .entity
            .clients
            .get(&source)
            .and_then(|c| {
                c.items
                    .inv
                    .get(invslot::slotSecondary)
                    .map(|i| (i.item.Focus.Effect, crate::pod::cstr(&i.item.Name)))
            })
            // a bot's worn off hand item (its focus is told to no one), where a bot bashes
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&source)
                    .filter(|n| bots && n.bot.is_some())
                    .and_then(|n| n.equipment.get(14).and_then(|e| e.as_ref()))
                    .map(|i| (i.Focus.Effect, crate::pod::cstr(&i.Name)))
            })
        else {
            return hate;
        };
        let pct = u16::try_from(focus)
            .ok()
            .and_then(|f| self.spells.get(f))
            .map_or(0, |s| {
                let mut m = 0i64;
                let mut limit = false;
                for i in 0..12 {
                    if s.formula.effect_id[i] == 130 {
                        m = i64::from(s.formula.base_value[i]);
                    } else if s.formula.effect_id[i] == 137 && s.formula.base_value[i] == 999 {
                        limit = true;
                    }
                }
                if limit { m } else { 0 }
            });
        if tell
            && pct != 0
            && let Some(c) = self.cl(source)
        {
            // Chat::FocusEffect
            c.message_string_args(333, 9075, &[&name]);
        }
        hate * (100 + pct) / 100
    }

    /// `Mob::DoMeleeSkillAttackDmg(other, weapon_damage, skill, chance_mod, focus, can_riposte)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn do_melee_skill_attack_dmg(
        &mut self,
        source: u16,
        target: u16,
        weapon_damage: i64,
        skill: usize,
        chance_mod: i32,
        focus: i64,
        can_riposte: bool,
    ) {
        // CanDoSpecialAttack: a caster with no target takes the victim as its target
        if let Some(c) = self.entity.clients.get_mut(&source) {
            c.combat.target.get_or_insert(target);
        } else if let Some(n) = self.entity.npcs.get_mut(&source) {
            n.combat.target.get_or_insert(target);
        }
        if !self.attack_allowed(source, target) {
            return;
        }
        let Some(d) = self.fighter(target) else {
            return;
        };
        let invul = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.invulnerable)
            || self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        if invul || d.special[spec::MELEE_IMMUNITY] != 0 {
            return;
        }
        // SkillBegging (the dummy skill of the spells) is the offense skill
        let skill = if skill == 67 { skill::OFFENSE } else { skill };
        let mut weapon_damage = weapon_damage;
        let mut hate = if weapon_damage > 1 { weapon_damage } else { 0 };
        let mut hit = DamageHitInfo {
            base_damage: -1,
            skill,
            hand: SLOT_RANGE,
            ..Default::default()
        };
        if weapon_damage > 0 {
            if focus != 0 {
                weapon_damage += weapon_damage * focus / 100;
            }
            if skill == sk::BASH
                && let Some(ac) = self.bash_shield_ac(source, false)
            {
                hate += ac;
            }
            if skill == sk::BASH {
                hate = self.furious_bash_hate(source, hate, false, false);
            }
            hit.base_damage = weapon_damage;
            hit.min_damage = self
                .entity
                .npcs
                .get(&source)
                .map_or(0, |n| crate::combat::npc_damage_values(n).1);
            if can_riposte {
                hit.hand = SLOT_PRIMARY;
            }
        } else {
            hate = 0;
        }
        let (Some(mut a), Some(from), Some(to)) = (
            self.fighter(source),
            self.combat_body(source),
            self.combat_body(target),
        ) else {
            return;
        };
        a.behind = behind(from, to);
        Box::pin(self.finish_special_hit(
            source,
            target,
            a,
            d,
            hit,
            hate,
            from,
            to,
            (chance_mod, true),
        ))
        .await;
        // `if (HasDied()) return;`, then TryCastOnSkillUse with the shown skill (a Tiger Claw for the offense skill)
        if self.has_died(source) {
            return;
        }
        let shown = if skill == skill::OFFENSE {
            sk::TIGER_CLAW
        } else {
            skill
        };
        Box::pin(self.try_cast_on_skill_use(source, target, shown as i32)).await;
    }

    /// `DoAttack` and the damage that follows it (`AddToHateList`, `Damage`) for a prepared hit; `(chance to hit modifier, show the
    /// offense skill as a Tiger Claw)`.
    #[allow(clippy::too_many_arguments)]
    async fn finish_special_hit(
        &mut self,
        source: u16,
        target: u16,
        mut a: Box<Mob>,
        d: Box<Mob>,
        hit: DamageHitInfo,
        hate: i64,
        from: Body,
        to: Body,
        (chance_mod, offense_as_tiger_claw): (i32, bool),
    ) -> i64 {
        let mut d = d;
        // the state `TryHeadShot` / the archery bonus / `TryBackstab`'s chaotic stab read
        a.target_is_defender = self.entity.mob_ref(source).is_some_and(|_| {
            self.entity.clients.get(&source).map_or_else(
                || self.entity.npcs.get(&source).and_then(|n| n.combat.target),
                |c| c.combat.target,
            ) == Some(target)
        });
        if let Some(m) = self.entity.mob_ref(target) {
            d.moving = m.moving;
            d.rooted = m.is_rooted();
        }
        a.chaotic_stab = self.chaotic_stab;
        a.backstab_haste_correction = self.rules.b("Combat:RogueBackstabHasteCorrection");
        let Some(z) = self.zone.as_mut() else {
            return 0;
        };
        let (mut hit, stun) = crate::combat::resolve_chance(
            self.rules.f(),
            &mut a,
            &d,
            &self.rules.formula,
            hit,
            false,
            &mut FormulaRandom(z.spawns.random.as_mut()),
            &mut Vec::new(),
            chance_mod,
            None,
        );
        // DoMeleeSkillAttackDmg (and no other caller): the offense skill hits with its own numbers and is shown (and dealt) as a
        // Tiger Claw, "strike"
        if offense_as_tiger_claw && hit.skill == skill::OFFENSE {
            hit.skill = sk::TIGER_CLAW;
        }
        // CommonOutgoingHitSuccess's messages (MessageCloseString, 200 units)
        for (bit, string) in [(1u8, 143u32), (2, 5745), (4, 1016)] {
            if hit.outgoing & bit == 0 {
                continue;
            }
            if bit == 1 {
                // MessageString: only the shooter hears "Your bow shot did double dmg."
                if let Some(c) = self.entity.clients.get_mut(&source) {
                    c.message_string(CHAT_MELEE_CRIT, string);
                }
            } else {
                let name = self.clean_name(source);
                self.message_close_string(from, 200.0, CHAT_MELEE_CRIT, string, &[&name]);
            }
        }
        self.melee_hit_messages(source, target, &hit, stun.is_some());
        if let Some(ms) = stun {
            self.stun_mob(target, ms);
        }
        // DoAttack -> DoRiposte: the defender's counter lands before the riposted damage message
        if hit.damage_done == DMG_RIPOSTED && !is_facing(to, from) {
            self.riposter_cannot_see(target);
        }
        if hit.damage_done == DMG_RIPOSTED && is_facing(to, from) {
            if let Some((h, hate)) = self.single_swing_ex(target, source, SLOT_PRIMARY, true, true)
            {
                Box::pin(self.deliver_hit(target, source, h, hate)).await;
            }
            // `DoRiposte` goes on (attack.cpp:5655-5693) with the double ripostes and the skill riposte, each swing landing as it is made and
            // `HasDied()` of the attacker ending it
            // shortcut: these counter swings go through `deliver_hit`, so they miss what the full `Attack()` of C++ runs after a hit: the
            // life tap, the invisibility break, the defensive procs and the pet-vs-player halving (attack.cpp:5655)
            for chance in self.riposte_chances(target) {
                if self.has_died(source) {
                    break;
                }
                if chance != 0
                    && self.roll(chance)
                    && let Some((h, hate)) =
                        self.single_swing_ex(target, source, SLOT_PRIMARY, true, true)
                {
                    Box::pin(self.deliver_hit(target, source, h, hate)).await;
                }
            }
            if !self.has_died(source)
                && let Some(skill) = self.riposte_skill_roll(target)
                && !self.has_died(target)
            {
                Box::pin(self.riposte_skill_attack(target, source, skill)).await;
            }
        }
        let hit_mod = hit;
        let no_hate = crate::combat::aggro_immune(&a, &d);
        let done = hit_mod.damage_done;
        Box::pin(self.deliver_hit(source, target, hit_mod, (!no_hate).then_some(hate))).await;
        done
    }

    // ---------------------------------------------------------------------------------------
    // Client::OPCombatAbility and what it calls
    // ---------------------------------------------------------------------------------------

    /// `Handle_OP_CombatAbility`: `CombatAbility_Struct { m_target, m_atk, m_skill }`.
    pub(crate) async fn handle_combat_ability(&mut self, id: u16, body: &[u8]) {
        let Ok(b) = <[u8; 12]>::try_from(body) else {
            return;
        };
        let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        Box::pin(self.op_combat_ability(id, word(0), word(4), word(8) as usize)).await;
    }

    /// The 100-based reuse factor of `Client::OPCombatAbility` (special_attacks.cpp:412): `GetHaste()` is the client's,
    /// `Client::CalcHaste`'s (upstream client.h:600), not `Mob::GetHaste`. Stock halves every reuse time at no haste.
    fn ability_reuse_haste_modifier(&self, m: &Mob) -> i32 {
        let haste = self.rules.f().client_calc_haste(m, &self.rules.formula);
        if haste >= 0 {
            10000 / (100 + haste)
        } else {
            100 - haste
        }
    }

    /// `Client::DoClassAttacks`' ReuseTime for the skill procs (special_attacks.cpp:2057), bash's and frenzy's:
    /// `(reuse - 1) / (GetHaste() * 0.01)` cut to an int, with the client's `GetHaste()` (`Client::CalcHaste`).
    fn class_attack_reuses(&self, id: u16) -> (i32, i32) {
        let haste = self.fighter(id).map_or(100, |m| {
            self.rules.f().client_calc_haste(&m, &self.rules.formula)
        });
        let reuse = |r: i32| ((r - 1) as f32 / (haste as f32 * 0.01)) as i32;
        (reuse(BASH_REUSE), reuse(FRENZY_REUSE))
    }

    pub(crate) async fn op_combat_ability(
        &mut self,
        id: u16,
        m_target: u32,
        m_atk: u32,
        m_skill: usize,
    ) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some(target) = c.combat.target else {
            return;
        };
        // spellend_timer, fear, stun, mez, divine aura, dead
        if (c.casting.is_casting() && c.class_ != class::BARD)
            || (c.combat.stun.active() || c.buffs.mezzed)
            || (c.buffs.feared || c.buffs.divine_aura)
            || c.combat.dead
        {
            return;
        }
        let timer_two = m_skill == sk::TIGER_CLAW;
        let bypass = m_skill == sk::BASH && matches!(c.race, 128 | 9 | 2);
        let (class_id, level) = (c.class_, c.level);
        if m_skill > HIGHEST_SKILL
            || (self.combat_data.cap(class_id, level, m_skill) == 0 && !bypass)
        {
            return;
        }
        if u32::from(target) != m_target || !self.attack_allowed(id, target) {
            return;
        }
        // throwing and archery are not subject to the combat ability timer
        if m_atk == SLOT_RANGE as u32 {
            // `SetAttackTimer()` before the shot (special_attacks.cpp:381, 393): it switches a disabled ranged timer on again
            // shortcut: its primary and dual wield timers are not enabled here (`SetAtTrigger(4000, true)`); upgrade with the
            // attack timer's own enable
            if matches!(m_skill, sk::THROWING | sk::ARCHERY)
                && let Some(c) = self.entity.clients.get_mut(&id)
            {
                reenable_ranged_timer(c, &self.combat_data, &self.rules);
            }
            if m_skill == sk::THROWING {
                Box::pin(self.throwing_volley(id, target)).await;
                return;
            }
            if m_skill == sk::ARCHERY {
                Box::pin(self.ranged_volley(id, target)).await;
                return;
            }
        }
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return;
        };
        let los = self.melee_los(a, b);
        if !self.melee_range(a, b, los) {
            return;
        }
        let c = self.entity.clients.get_mut(&id).unwrap();
        let t = if timer_two {
            &mut c.combat.ability2
        } else {
            &mut c.combat.ability
        };
        if t.active() {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        let Some(m) = self.fighter(id) else { return };
        let haste_modifier = self.ability_reuse_haste_modifier(&m);
        let skill_reduction = self.skill_reuse_time(id, m_skill);
        let mut reuse;
        if m_atk == 100 && m_skill == sk::BASH {
            if target != id {
                self.check_increase_skill(id, sk::BASH, Some(target), 10);
                self.do_anim(id, ANIM_TAIL_RAKE);
                let t = self.fighter(target).unwrap_or_default();
                let blocked = {
                    let c = &self.entity.clients[&id];
                    let (sec, sho) = (item_view(c, invslot::slotSecondary), item_view(c, 6));
                    let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
                    self.weapon_damage_against(id, &t, sec.as_ref(), gm) <= 0
                        && self.weapon_damage_against(id, &t, sho.as_ref(), gm) <= 0
                };
                let (damage, hate) = if blocked {
                    (-5, 0)
                } else {
                    let d = self.base_skill_damage_of(id, sk::BASH);
                    (d, d)
                };
                reuse = BASH_REUSE - 1 - skill_reduction;
                reuse = reuse * haste_modifier / 100;
                Box::pin(self.do_special_attack_damage(
                    id,
                    target,
                    sk::BASH,
                    damage,
                    0,
                    hate,
                    reuse,
                ))
                .await;
                self.start_ability_timer(id, timer_two, reuse);
            }
            Box::pin(self.flush_skill_saves()).await;
            return;
        }
        if m_atk == 100 && m_skill == sk::FRENZY {
            let mut rounds = 1;
            let mut max_dmg = self.base_skill_damage_of(id, sk::FRENZY);
            self.check_increase_skill(id, sk::FRENZY, Some(target), 10);
            self.do_anim(id, ANIM_1H_WEAPON);
            if class_id == class::BERSERKER {
                let chance = i32::from(level) * 2 + m.get_skill(sk::FRENZY);
                for _ in 0..2 {
                    if self.roll_int(0, 449) < chance {
                        rounds += 1;
                    }
                }
            }
            reuse = FRENZY_REUSE - 1 - skill_reduction;
            reuse = reuse * haste_modifier / 100;
            let primary_blocked = {
                let c = &self.entity.clients[&id];
                let p = item_view(c, invslot::slotPrimary);
                let t = self.fighter(target).unwrap_or_default();
                let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
                p.is_some() && self.weapon_damage_against(id, &t, p.as_ref(), gm) <= 0
            };
            if primary_blocked {
                max_dmg = DMG_INVULNERABLE;
            }
            for _ in 0..rounds {
                if self
                    .entity
                    .clients
                    .get(&id)
                    .and_then(|c| c.combat.target)
                    .is_some()
                {
                    Box::pin(self.do_special_attack_damage(
                        id,
                        target,
                        sk::FRENZY,
                        max_dmg,
                        0,
                        max_dmg,
                        reuse,
                    ))
                    .await;
                }
            }
            self.start_ability_timer(id, timer_two, reuse);
            Box::pin(self.flush_skill_saves()).await;
            return;
        }
        let allowed_kick = self.rules.i("Combat:ExtraAllowedKickClassesBitmask") as u32;
        let can_kick = matches!(
            class_id,
            class::WARRIOR | class::RANGER | class::MONK | class::BEASTLORD | class::BERSERKER
        ) || (class_id >= 1
            && allowed_kick & 1u32.checked_shl(u32::from(class_id) - 1).unwrap_or(0) != 0);
        let mut found = false;
        reuse = 0;
        if class_id == class::MONK {
            reuse =
                Box::pin(self.monk_special_attack(id, target, m_skill)).await - 1 - skill_reduction;
            // Technique of Master Wu (SE 283): each success, at a quarter of the chance every time, is one more
            // monk special attack
            let mut wu_chance = self.bonus_sum_limit(id, 283, None);
            if wu_chance != 0 {
                let mut extra = 0;
                while wu_chance > 0 && self.roll_percent(i64::from(wu_chance)) {
                    extra += 1;
                    wu_chance /= 4;
                }
                if extra > 0 {
                    let plural = if extra != 1 { "s" } else { "" };
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.message(
                            400,
                            &format!(
                                "The spirit of Master Wu fills you! You gain {extra} additional attack{plural}."
                            ),
                        );
                    }
                }
                let classic = self.rules.b("Combat:ClassicMasterWu");
                for _ in 0..extra {
                    let skill = if classic {
                        [
                            sk::FLYING_KICK,
                            sk::DRAGON_PUNCH,
                            sk::EAGLE_STRIKE,
                            sk::TIGER_CLAW,
                            sk::ROUND_KICK,
                        ][self.roll_int(0, 4) as usize]
                    } else {
                        m_skill
                    };
                    Box::pin(self.monk_special_attack(id, target, skill)).await;
                }
            }
            if reuse < 100 {
                self.check_increase_skill(id, m_skill, Some(target), 10);
            }
            found = true;
        } else if m_atk == 100 && m_skill == sk::KICK && can_kick && target != id {
            self.check_increase_skill(id, sk::KICK, Some(target), 10);
            self.do_anim(id, ANIM_KICK);
            let (damage, hate) =
                if self.slot_weapon_damage(id, target, Some(invslot::slotFeet)) <= 0 {
                    (-5, 0)
                } else {
                    let d = self.base_skill_damage_of(id, sk::KICK);
                    (d, d)
                };
            reuse = KICK_REUSE - 1 - skill_reduction;
            Box::pin(self.do_special_attack_damage(id, target, sk::KICK, damage, 0, hate, reuse))
                .await;
            found = true;
        }
        if m_atk == 100 && m_skill == sk::BACKSTAB && class_id == class::ROGUE {
            reuse = BACKSTAB_REUSE - 1 - skill_reduction;
            Box::pin(self.try_backstab(id, target, reuse)).await;
            found = true;
        }
        if !found {
            reuse = 9 - skill_reduction;
        }
        reuse = (reuse * haste_modifier / 100).max(0);
        self.start_ability_timer(id, timer_two, reuse);
        Box::pin(self.flush_skill_saves()).await;
    }

    /// The skill attack of a riposte (`Mob::DoRiposte`, the Return Kick line of AAs): a monk does its
    /// `Mob::MonkSpecialAttack`, any other client the `Client::DoClassAttacks` of a riposte, which neither
    /// checks nor starts the combat ability timer. (`Client::DoClassAttacks` calls `MonkSpecialAttack` twice
    /// for a monk skill, once for the reuse time it then drops on a riposte: one attack here. No stock AA
    /// gives a class other than the monk such a skill.)
    pub(crate) async fn riposte_skill_attack(&mut self, id: u16, target: u16, skill: usize) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.class_ == class::MONK {
            Box::pin(self.monk_special_attack(id, target, skill)).await;
            return;
        }
        if c.casting.is_casting()
            || (c.buffs.feared || c.buffs.mezzed || c.buffs.divine_aura)
            || (c.combat.stun.active() || c.combat.dead)
            || target == id
            || !self.attack_allowed(id, target)
        {
            return;
        }
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return;
        };
        let los = self.melee_los(a, b);
        if !self.melee_range(a, b, los) {
            return;
        }
        // Client::DoClassAttacks' ReuseTime for the skill procs: (reuse - 1) / (GetHaste() * 0.01), cut to an int
        let (bash_reuse, frenzy_reuse) = self.class_attack_reuses(id);
        match skill {
            sk::BASH => {
                self.do_anim(id, ANIM_TAIL_RAKE);
                let blocked = self.slot_weapon_damage(id, target, Some(invslot::slotSecondary))
                    <= 0
                    && self.slot_weapon_damage(id, target, Some(6)) <= 0;
                let damage = if blocked {
                    DMG_INVULNERABLE
                } else {
                    self.base_skill_damage_of(id, sk::BASH)
                };
                Box::pin(self.do_special_attack_damage(
                    id,
                    target,
                    sk::BASH,
                    damage,
                    0,
                    damage,
                    bash_reuse,
                ))
                .await;
            }
            sk::FRENZY => {
                self.check_increase_skill(id, sk::FRENZY, Some(target), 10);
                self.do_anim(id, ANIM_1H_WEAPON);
                let damage = self.base_skill_damage_of(id, sk::FRENZY);
                Box::pin(self.do_special_attack_damage(
                    id,
                    target,
                    sk::FRENZY,
                    damage,
                    0,
                    damage,
                    frenzy_reuse,
                ))
                .await;
            }
            sk::KICK => {
                self.do_anim(id, ANIM_KICK);
                let damage = if self.slot_weapon_damage(id, target, Some(invslot::slotFeet)) <= 0 {
                    DMG_INVULNERABLE
                } else {
                    self.base_skill_damage_of(id, sk::KICK)
                };
                Box::pin(self.do_special_attack_damage(
                    id,
                    target,
                    sk::KICK,
                    damage,
                    0,
                    damage,
                    KICK_REUSE - 1,
                ))
                .await;
            }
            sk::FLYING_KICK
            | sk::DRAGON_PUNCH
            | sk::EAGLE_STRIKE
            | sk::TIGER_CLAW
            | sk::ROUND_KICK => {
                Box::pin(self.monk_special_attack(id, target, skill)).await;
            }
            // a riposte's backstab has no reuse
            sk::BACKSTAB => Box::pin(self.try_backstab(id, target, 0)).await,
            _ => {}
        }
        Box::pin(self.flush_skill_saves()).await;
    }

    fn start_ability_timer(&mut self, id: u16, second: bool, seconds: i32) {
        if seconds <= 0 {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            let t = if second {
                &mut c.combat.ability2
            } else {
                &mut c.combat.ability
            };
            t.start(seconds * 1000);
        }
    }

    /// `Mob::MonkSpecialAttack`: the reuse time in seconds (1000 for an invalid skill).
    pub(crate) async fn monk_special_attack(
        &mut self,
        source: u16,
        target: u16,
        unchecked: usize,
    ) -> i32 {
        let (s, anim, reuse, slot) = match unchecked {
            sk::FLYING_KICK => (
                sk::FLYING_KICK,
                ANIM_FLYING_KICK,
                FLYING_KICK_REUSE,
                invslot::slotFeet,
            ),
            sk::DRAGON_PUNCH => (
                sk::DRAGON_PUNCH,
                ANIM_TAIL_RAKE,
                TAIL_RAKE_REUSE,
                invslot::slotHands,
            ),
            sk::EAGLE_STRIKE => (
                sk::EAGLE_STRIKE,
                ANIM_EAGLE_STRIKE,
                EAGLE_STRIKE_REUSE,
                invslot::slotHands,
            ),
            sk::TIGER_CLAW => (
                sk::TIGER_CLAW,
                ANIM_TIGER_CLAW,
                TIGER_CLAW_REUSE,
                invslot::slotHands,
            ),
            sk::ROUND_KICK => (
                sk::ROUND_KICK,
                ANIM_ROUND_KICK,
                ROUND_KICK_REUSE,
                invslot::slotFeet,
            ),
            sk::KICK => (sk::KICK, ANIM_KICK, KICK_REUSE, invslot::slotFeet),
            _ => return 1000,
        };
        let mut min_dmg = self
            .entity
            .npcs
            .get(&source)
            .map_or(0, |n| crate::combat::npc_damage_values(n).1);
        let mut max_dmg = self.base_skill_damage_of(source, s);
        self.do_anim(source, anim);
        if s == sk::FLYING_KICK {
            min_dmg = 0;
        }
        let is_client = self.entity.clients.contains_key(&source);
        let w = self.slot_weapon_damage(source, target, is_client.then_some(slot));
        if w <= 0 {
            max_dmg = DMG_INVULNERABLE;
        }
        let ht = max_dmg.max(0);
        Box::pin(self.do_special_attack_damage(source, target, s, max_dmg, min_dmg, ht, reuse))
            .await;
        reuse
    }

    /// `Mob::TryBackstab`
    pub(crate) async fn try_backstab(&mut self, source: u16, target: u16, reuse: i32) {
        if let Some(c) = self.entity.clients.get_mut(&source) {
            let ok =
                item_view(c, invslot::slotPrimary).is_some_and(|w| w.item_type == ITEM_1H_PIERCING);
            if !ok {
                c.message_string(CHAT_RED, BACKSTAB_WEAPON);
                return;
            }
        }
        // a bot needs a one hand piercer too, and says so once a combat round
        if self
            .entity
            .npcs
            .get(&source)
            .is_some_and(|n| n.bot.is_some())
            && !self
                .bot_item_view(source, invslot::slotPrimary as usize)
                .is_some_and(|w| w.item_type == ITEM_1H_PIERCING)
        {
            self.bot_alert_once(source, "I can't backstab with this weapon!");
            return;
        }
        let (Some(a), Some(b)) = (self.combat_body(source), self.combat_body(target)) else {
            return;
        };
        // Triple Backstab (258), Seized Opportunity (252: a chance to stab from the front); an NPC with a
        // weapon from its loot stabs from the front too (CanFacestab, unless Combat:ClassicNPCBackstab)
        let triple = self.bonus_sum_limit(source, 258, None);
        let is_behind = behind(a, b);
        let frontal = if is_behind {
            false
        } else {
            let chance = self.bonus_sum_limit(source, 252, None);
            chance != 0 && self.roll(chance)
        };
        let facestab = !self.rules.b("Combat:ClassicNPCBackstab")
            && self
                .entity
                .npcs
                .get(&source)
                .is_some_and(|n| n.can_facestab);
        if is_behind || frontal || facestab {
            if frontal && let Some(c) = self.entity.clients.get_mut(&source) {
                c.message(
                    CHAT_WHITE,
                    "Your fierce attack is executed with such grace, your target did not see it coming!",
                );
            }
            Box::pin(self.rogue_backstab(source, target, reuse)).await;
            if i32::from(self.fighter(source).map_or(0, |m| m.level))
                >= self.rules.i("Combat:DoubleBackstabLevelRequirement")
                && self.entity.clients.contains_key(&source)
            {
                let m = self.fighter(source).unwrap();
                let double = self.rules.f().can_this_class_double_attack(&m)
                    && self.rules.f().client_check_double_attack(
                        &m,
                        &self.rules.formula,
                        &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
                    );
                if double {
                    if self.fighter_hp(target) > 0 {
                        Box::pin(self.rogue_backstab(source, target, reuse)).await;
                    }
                    if triple != 0 && self.fighter_hp(target) > 0 && self.roll(triple) {
                        Box::pin(self.rogue_backstab(source, target, reuse)).await;
                    }
                }
            }
            if self.entity.clients.contains_key(&source) {
                self.check_increase_skill(source, sk::BACKSTAB, Some(target), 10);
            }
        } else if self.fighter(source).is_some_and(|m| {
            m.aabonuses.more.frontal_backstab_min_dmg
                || m.spellbonuses.more.frontal_backstab_min_dmg
                || m.itembonuses.more.frontal_backstab_min_dmg
        }) {
            // Chaotic Backstab: a stab from any angle for the minimum damage, no double or triple
            self.chaotic_stab = true;
            Box::pin(self.rogue_backstab(source, target, reuse)).await;
            if self.entity.clients.contains_key(&source) {
                self.check_increase_skill(source, sk::BACKSTAB, Some(target), 10);
            }
            self.chaotic_stab = false;
            let double_front = self.bonus_sum_limit(source, 473, None);
            if double_front != 0 && self.fighter_hp(target) > 0 && self.roll(double_front) {
                Box::pin(self.rogue_backstab(source, target, reuse)).await;
            }
        } else {
            Box::pin(self.melee_swing(source, target, SLOT_PRIMARY)).await;
        }
    }

    /// `Mob::RogueBackstab`
    async fn rogue_backstab(&mut self, source: u16, target: u16, reuse: i32) {
        let wpn = self
            .entity
            .clients
            .get(&source)
            .map(|_| invslot::slotPrimary);
        if self.slot_weapon_damage(source, target, wpn) == 0 {
            return;
        }
        let base = self.base_skill_damage_vs(source, sk::BACKSTAB, target);
        Box::pin(self.do_special_attack_damage(source, target, sk::BACKSTAB, base, 0, base, reuse))
            .await;
        self.do_anim(source, ANIM_1H_PIERCING);
    }

    // ---------------------------------------------------------------------------------------
    // taunt, hide, sneak
    // ---------------------------------------------------------------------------------------

    /// `Mob::Taunt(NPC* who, always_succeed, chance_bonus, from_spell, bonus_hate)` for a client
    /// or an NPC taunter, with the modern system's `TryCastOnSkillUse` and skill procs (attempt, and success
    /// when it took) over a `TauntReuseTime * 1000` window. Boxed as a `dyn` future: a proc can lead back here.
    pub(crate) fn taunt(
        &mut self,
        taunter: u16,
        who: u16,
        always_succeed: bool,
        chance_bonus: i32,
        from_spell: bool,
        bonus_hate: i64,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let (Some(t), Some(w)) = (self.fighter(taunter), self.fighter(who)) else {
                return;
            };
            let (Some(a), Some(b)) = (self.combat_body(taunter), self.combat_body(who)) else {
                return;
            };
            if !from_spell && !self.melee_range(a, b, self.melee_los(a, b)) {
                return;
            }
            let is_client = self.entity.clients.contains_key(&taunter);
            // `DivineAura() || (IsNPC() && IsCharmed())` return before anything else (special_attacks.cpp:2240)
            let divine_aura = self
                .entity
                .mob_ref(taunter)
                .is_some_and(|m| m.buffs.divine_aura);
            let charmed = self
                .entity
                .npcs
                .get(&taunter)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED);
            if divine_aura || charmed {
                return;
            }
            if !always_succeed && is_client {
                self.check_increase_skill(taunter, sk::TAUNT, Some(who), 10);
            }
            let hate_top = self
                .entity
                .npcs
                .get(&who)
                .and_then(|n| n.combat.hate.target());
            let level_difference = i32::from(t.level) - i32::from(w.level);
            if (!self.rules.b("Combat:TauntOverLevel") && level_difference < 0)
                || w.special[spec::TAUNT_IMMUNITY] != 0
            {
                if let Some(c) = self.entity.clients.get_mut(&taunter) {
                    c.message_string(CHAT_SPELL_FAILURE, FAILED_TAUNT);
                }
                return;
            }
            let mut chance = if always_succeed { 100 } else { 0 };
            if !self.rules.b("Combat:ClassicTauntSystem") {
                let top_ratio = hate_top.map(|h| self.fighter_hp_ratio(h));
                if top_ratio.is_none_or(|r| r >= 20.0) || chance_bonus != 0 {
                    chance = if chance_bonus != 0 { chance_bonus } else { 50 };
                } else {
                    if level_difference < 0 {
                        chance += level_difference * 3;
                        chance = chance.max(20);
                    } else {
                        chance += level_difference * 5;
                        chance = chance.min(65);
                    }
                    if is_client && !always_succeed {
                        let max = i32::from(self.combat_data.cap(t.class, t.level, sk::TAUNT));
                        let falloff = f64::from(self.rules.r("Combat:TauntSkillFalloff"))
                            * f64::from(max - t.get_skill(sk::TAUNT));
                        chance = (f64::from(chance) - falloff) as i32;
                    }
                    chance = chance.max(1);
                }
            } else {
                if t.level >= 60 && level_difference < 0 {
                    chance = match level_difference {
                        d if d < -5 => 0,
                        -5 => 10,
                        d => 50 + d * 10,
                    };
                } else {
                    chance = 50 * t.get_skill(sk::TAUNT) / (i32::from(w.level) * 5 + 5);
                    chance += level_difference * 5;
                    chance = chance.clamp(10, 50);
                }
                chance += self.rules.i("Combat:TauntChanceBonus");
            }
            let success = self.roll(chance);
            if success {
                let (their, mine) = self.entity.npcs.get(&who).map_or((0, 0), |n| {
                    (
                        hate_top.map_or(0, |h| n.combat.hate.hate_of(h)),
                        n.combat.hate.hate_of(taunter),
                    )
                });
                let amount = match hate_top {
                    Some(h) if h != taunter => {
                        their - mine
                            + bonus_hate
                            + i64::from(self.rules.i("Combat:TauntOverAggro"))
                            + 1
                    }
                    _ => 12,
                };
                if let Some(n) = self.entity.npcs.get_mut(&who) {
                    let rampage = n.rampage_ability();
                    n.combat.add_hate(taunter, amount, 0, rampage);
                }
                // who->SayString(SUCCESSFUL_TAUNT, taunter): an NPC of a race that speaks (NPC::CanTalk)
                let talks = self
                    .entity
                    .npcs
                    .get(&who)
                    .is_some_and(|n| TALKING_RACES.binary_search(&n.race).is_ok());
                if talks {
                    let name = self.clean_name(taunter);
                    // SUCCESSFUL_TAUNT: "I'll teach you to interfere with me %3."
                    self.pet_say_close(who, 1095, &[name]);
                }
            } else if let Some(c) = self.entity.clients.get_mut(&taunter) {
                c.message_string(CHAT_SKILLS, FAILED_TAUNT);
            }
            if !self.rules.b("Combat:ClassicTauntSystem") {
                Box::pin(self.try_cast_on_skill_use(taunter, who, sk::TAUNT as i32)).await;
                let window = (TAUNT_REUSE * 1000) as u32;
                self.special_attack_skill_procs(taunter, who, sk::TAUNT as i32, window, success)
                    .await;
            }
        })
    }

    /// `Handle_OP_Taunt`
    pub(crate) async fn handle_taunt(&mut self, id: u16, body: &[u8]) {
        if body.len() != 4 {
            return;
        }
        if !self.has_skill(id, sk::TAUNT) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.combat.taunt.active() {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        c.combat.taunt.start((TAUNT_REUSE - 1) * 1000);
        let Some(target) = c.combat.target else {
            return;
        };
        if !self.entity.npcs.contains_key(&target) {
            return;
        }
        if !self.zone.as_ref().is_some_and(|z| z.can_combat) {
            self.entity
                .clients
                .get_mut(&id)
                .unwrap()
                .message(CHAT_RED, "You cannot taunt in a no combat zone.");
            return;
        }
        let max = self.rules.i("Skills:MaximumTauntDistance");
        let (Some(a), Some(b)) = (self.combat_body(id), self.combat_body(target)) else {
            return;
        };
        if dist_squared(a, b) > (max * max) as f32 {
            self.entity
                .clients
                .get_mut(&id)
                .unwrap()
                .message_string(CHAT_TOO_FAR_AWAY, TAUNT_TOO_FAR);
            return;
        }
        self.taunt(id, target, false, 0, false, 0).await;
    }

    /// `Handle_OP_Hide` and `Handle_OP_Sneak` (`handle_hide_sneak`: the skill roll, the reuse timer, the
    /// appearance, the rogue messages, rogue evade and shroud of stealth; combat breaks stealth in
    /// `common_break_invisible_from_combat`).
    /// `Mob::RogueEvade`: the NPC keeps 40 to 70 percent of its hate for the rogue, at least 100.
    pub(crate) fn rogue_evade(&mut self, id: u16, target: u16) {
        let percent = i64::from(self.roll_int(40, 70));
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            let amount = n.combat.hate.hate_of(id) * percent / 100;
            n.combat.hate.set_hate(id, amount.max(100));
        }
    }

    pub(crate) async fn handle_hide_sneak(&mut self, id: u16, sneak: bool, body: &[u8]) {
        if !sneak && body.len() == 4 {
            // the newer clients answer OP_CancelSneakHide with a four byte OP_Hide
            return;
        }
        let s = if sneak { sk::SNEAK } else { sk::HIDE };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // `!HasSkill(x) && GetSkill(x) == 0` (client_packet.cpp:8885, 14712): a skill of 0 is refused whatever the cap,
        // a trained one goes on even without a cap
        let have = c.skill_value(s, &self.rules);
        if have == 0 {
            return;
        }
        let rogue = c.has_class(class::ROGUE);
        let reduction = self.skill_reuse_time(id, sk::HIDE);
        let c = self.entity.clients.get_mut(&id).unwrap();
        let timer = if sneak {
            &mut c.combat.sneak
        } else {
            &mut c.combat.hide
        };
        if timer.active() {
            c.message(CHAT_RED, "Ability recovery time not yet met.");
            return;
        }
        let reuse = if sneak {
            SNEAK_REUSE - 1
        } else {
            (HIDE_REUSE - reduction).max(1) - 1
        };
        let timer = if sneak {
            &mut c.combat.sneak
        } else {
            &mut c.combat.hide
        };
        timer.start(reuse * 1000);
        let appearance = |id: u16, ty: u16, param: u32| {
            let mut b = id.to_le_bytes().to_vec();
            b.extend(ty.to_le_bytes());
            b.extend(param.to_le_bytes());
            b
        };
        if sneak {
            let was = c.combat.sneaking;
            if was {
                c.combat.sneaking = false;
                c.combat.hidden = false;
                c.combat.improved_hidden = false;
                let p = appearance(id, 3, 0);
                self.entity
                    .queue_clients(Some(id), true, OP_SpawnAppearance, &p);
            } else {
                self.check_increase_skill(id, s, None, 5);
            }
            let skillv = self.entity.clients[&id].skill_value(s, &self.rules) as f32;
            let hidechance = if self.rules.b("Character:SneakAlwaysSucceedOver100") {
                skillv.max(10.0)
            } else {
                (skillv / 300.0 + 0.25) * 100.0
            };
            let random = self.roll_real(0.0, 99.0) as f32;
            let c = self.entity.clients.get_mut(&id).unwrap();
            if !was && random < hidechance {
                c.combat.sneaking = true;
            }
            let sneaking = c.combat.sneaking;
            c.queue(
                OP_SpawnAppearance,
                appearance(id, 0x0f, u32::from(sneaking)),
            );
            if rogue {
                c.message_string(0x010e, if sneaking { SNEAK_SUCCESS } else { SNEAK_FAIL });
            }
        } else {
            let hidechance = (have as f32 / 250.0 + 0.25) * 100.0;
            let random = self.roll_real(0.0, 100.0) as f32;
            self.check_increase_skill(id, s, None, 5);
            let shroud = self.bonus_sum_limit(id, 256, None) != 0;
            let c = self.entity.clients.get_mut(&id).unwrap();
            if random < hidechance {
                c.combat.hidden = true;
                c.combat.improved_hidden = shroud;
                c.combat.tm_hidden = crate::timer::current_time();
                let p = appearance(id, 3, 1);
                self.entity
                    .queue_clients(Some(id), true, OP_SpawnAppearance, &p);
            }
            if rogue {
                let c = &self.entity.clients[&id];
                let hidden = c.combat.hidden;
                // a rogue who is not auto attacking and has a target that hates them tries to evade
                let evade_target = c
                    .combat
                    .target
                    .filter(|_| !c.combat.auto_attack)
                    .filter(|t| {
                        self.entity
                            .npcs
                            .get(t)
                            .is_some_and(|n| n.combat.hate.contains(id))
                    });
                let string = if let Some(t) = evade_target {
                    if self.roll_int(0, 260) < have as i32 {
                        self.rogue_evade(id, t);
                        EVADE_SUCCESS
                    } else {
                        EVADE_FAIL
                    }
                } else if hidden {
                    HIDE_SUCCESS
                } else {
                    HIDE_FAIL
                };
                self.entity
                    .clients
                    .get_mut(&id)
                    .unwrap()
                    .message_string(0x010e, string);
            }
        }
        Box::pin(self.flush_skill_saves()).await;
    }
}

fn clean_name(n: &[u8]) -> Vec<u8> {
    let end = n.iter().position(|&b| b == 0).unwrap_or(n.len());
    n[..end]
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_digit())
        .map(|b| if b == b'_' { b' ' } else { b })
        .collect()
}

/// `Mob:DoArcheryAttackDmg` / `Mob:DoThrowingAttackDmg` of a script: the shot of the given items (by item id, 0
/// for none) or of `weapon_damage`, with the script's to hit and damage modifiers.
pub(crate) struct ScriptShot {
    pub throwing: bool,
    pub range_id: u32,
    pub ammo_id: u32,
    pub weapon_damage: i64,
    pub chance_mod: i32,
    pub focus: i64,
    /// `DisableProcs` (the shot of a spell effect): no weapon, ammo or skill procs
    pub disable_procs: bool,
}

impl Server {
    /// `Mob::DoArcheryAttackDmg` / `Mob::DoThrowingAttackDmg` called by a script (no projectile of a bow shot: the
    /// script hands no ammo item; a thrown item with `Combat:ProjectileDmgOnImpact` flies first).
    /// (boxed: see `Server::swap_world_container`)
    #[inline(never)]
    pub(crate) fn quest_ranged_attack_dmg(
        &mut self,
        source: u16,
        target: u16,
        shot: ScriptShot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.quest_ranged_attack_dmg_body(source, target, shot))
    }

    async fn quest_ranged_attack_dmg_body(&mut self, source: u16, target: u16, shot: ScriptShot) {
        // (the attacker's `HasDied()`, and `attack_allowed`: the target's `dead` flag, and also the attacker (`fighter_alive`, the
        // `GetHP() < 0` of `Mob::Attack`); the Lua DoArcheryAttackDmg and DoThrowingAttackDmg and SE_SkillAttack run
        // `Mob::DoArcheryAttackDmg` and `Mob::DoThrowingAttackDmg` for any shooter, special_attacks.cpp:1020-1022, 1624-1626)
        if self.has_died(source) || !self.attack_allowed(source, target) {
            return;
        }
        let (Some(mut a), Some(d)) = (self.fighter(source), self.fighter(target)) else {
            return;
        };
        let gm = self.entity.clients.get(&target).is_some_and(|c| c.gminvul);
        let invul = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.invulnerable);
        if d.special[spec::MELEE_IMMUNITY] != 0 || gm || invul {
            return;
        }
        let ids: Vec<u32> = [shot.range_id, shot.ammo_id]
            .into_iter()
            .filter(|&i| i != 0)
            .collect();
        Box::pin(self.load_items(ids)).await;
        let (race, class) = self
            .entity
            .mob_ref(source)
            .map_or((0, 0), |m| (m.race, m.class_));
        let mask = self.entity.clients.get(&source).map_or(0, |c| c.class_mask);
        let view = |s: &Self, id: u32| {
            s.get_item(id).map(|data| {
                let inst =
                    ItemInstance::new(data, 0, &mut crate::item_instance::Serials::default());
                view_of(&inst, race, class, mask)
            })
        };
        let (range, ammo) = (view(self, shot.range_id), view(self, shot.ammo_id));
        let skill = if shot.throwing {
            sk::THROWING
        } else {
            sk::ARCHERY
        };
        let (w, am) = if shot.weapon_damage != 0 {
            (shot.weapon_damage, 0)
        } else if shot.throwing {
            let client = self.entity.clients.contains_key(&source);
            let item = if client && range.is_some() {
                &range
            } else {
                &ammo
            };
            let w = match item {
                Some(v) => self.weapon_damage_rolled(source, &d, Some(v), gm),
                None => 0,
            };
            if ammo.is_some() && self.rules.b("Combat:ProjectileDmgOnImpact") {
                if Box::pin(self.try_projectile_attack(source, target, skill, w, shot.ammo_id, 4.0))
                    .await
                {
                    let items = ShotItems {
                        range_id: shot.range_id,
                        ammo_id: 0,
                        ammo_slot: invslot::slotRange,
                    };
                    self.set_shot_items(source, items);
                }
                return;
            }
            (w, 0)
        } else {
            let mut roll = |v: &Option<ItemView>| match v {
                Some(v) => self.weapon_damage_rolled(source, &d, Some(v), gm),
                None => 0,
            };
            (roll(&range), roll(&ammo))
        };
        let w = w + w * shot.focus / 100;
        let (Some(from), Some(to)) = (self.combat_body(source), self.combat_body(target)) else {
            return;
        };
        a.behind = behind(from, to);
        let some = w > 0 || am > 0;
        let total = w.max(0) + am.max(0);
        let hit = DamageHitInfo {
            base_damage: if !some { -1 } else { total.max(1) },
            min_damage: 0,
            skill,
            hand: SLOT_RANGE,
            ..Default::default()
        };
        // the hate: bow and arrow damage, a thrown item's damage; only a client hates the target for it (an NPC's shot adds none)
        let client = self.entity.clients.contains_key(&source);
        let hate = if some && client { total } else { 0 };
        Box::pin(self.finish_special_hit(
            source,
            target,
            a,
            d,
            hit,
            hate,
            from,
            to,
            (shot.chance_mod, false),
        ))
        .await;
        // a throw casts on skill use once, in `ranged_procs` after its combat procs (the procs are off for a spell's)
        if !(shot.throwing && !shot.disable_procs) {
            Box::pin(self.try_cast_on_skill_use(source, target, skill as i32)).await;
        }
        let items = ShotItems {
            range_id: shot.range_id,
            ammo_id: shot.ammo_id,
            ammo_slot: if shot.throwing {
                invslot::slotRange
            } else {
                invslot::slotAmmo
            },
        };
        if !shot.disable_procs {
            Box::pin(self.ranged_procs(source, target, skill, items)).await;
        }
        // DoThrowingAttackDmg ends with CheckIncreaseSkill (the archery one is in RangedAttack)
        if shot.throwing && client {
            let against = self
                .entity
                .clients
                .get(&source)
                .and_then(|c| c.combat.target);
            self.check_increase_skill(source, sk::THROWING, against, 0);
            Box::pin(self.flush_skill_saves()).await;
        }
    }
}

/// The class a guildmaster class (`Class::WarriorGM` 20 to `BerserkerGM` 35) shares its `switch` cases with
fn player_class(class_: u8) -> u8 {
    match class_ {
        20..=35 => class_ - 19,
        c => c,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod attack_allowed_tests;

#[cfg(test)]
mod slow_skill_save;
