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
        let owner_of = |id: u16| self.entity.npcs.get(&id).and_then(Self::owner_of_npc);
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
    async fn ranged_procs(&mut self, source: u16, target: u16, skill: usize, shot: ShotItems) {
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
    async fn npc_area_rampage(&mut self, id: u16, params: [i32; 9]) {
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
mod tests {
    use super::*;

    /// `Mob::AI_Process` returns before the tether and the leash while the NPC runs (mob_ai.cpp:992-1018), and
    /// under divine aura (mob_ai.cpp:1115). Before, a fleeing leashed NPC snapped home and healed.
    #[tokio::test]
    async fn a_fleeing_or_divine_aura_npc_is_not_leashed() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type).special_abilities = "32,1,10".into();
        n.combat.hate.add(client, 10, 0);
        n.combat.target = Some(client);
        n.position = [100.0, 100.0, 1.0, 0.0];
        n.ai.currently_fleeing = true;
        let here = |s: &crate::Server| s.entity.npcs[&npc].position[0];
        s.npc_engaged_upkeep(npc);
        assert_eq!(here(&s), 100.0, "running");
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.ai.currently_fleeing = false;
        n.buffs.divine_aura = true;
        s.npc_engaged_upkeep(npc);
        assert_eq!(here(&s), 100.0, "divine aura");
        // a rooted runner is still in the engaged code
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.buffs.divine_aura = false;
        n.ai.currently_fleeing = true;
        n.buffs.rooted = true;
        s.npc_engaged_upkeep(npc);
        assert_eq!(here(&s), 1.0);
    }

    fn rules() -> Rules {
        Rules::default()
    }

    #[test]
    fn base_damage_matches_the_cpp_formulas() {
        let r = rules();
        let mut d = DamageSource {
            level: 50,
            skill_level: 100,
            is_client: true,
            primary: true,
            feet_ac: 50,
            bash_ac: Some(100),
            backstab_base: Some(20),
            ..Default::default()
        };
        // kick: 3 + (skill 100 / 10 = 10 + boots 50 / 25 = 2) = 15, plus 1 at skill 75
        assert_eq!(base_skill_damage(&r, sk::KICK, &d), 3 + 1 + 12);
        // flying kick: 25 + int(min(50 / 25, 100 / 9) + 100 / 9)
        assert_eq!(
            base_skill_damage(&r, sk::FLYING_KICK, &d),
            25 + (2.0f32 + 100.0 / 9.0) as i64
        );
        // bash: 2 + int(min(100 / 25, 10) + 10); no shield or two-hander bashes for 0
        assert_eq!(base_skill_damage(&r, sk::BASH, &d), 2 + 14);
        d.bash_ac = None;
        assert_eq!(base_skill_damage(&r, sk::BASH, &d), 0);
        // tiger claw gets +1 at skill 25, 75 (not at 125)
        assert_eq!(base_skill_damage(&r, sk::TIGER_CLAW, &d), 4 + 2);
        // frenzy with a primary: 10 + (50 - 15) capped at 23 -> 23 (the cap is on the sum)
        assert_eq!(base_skill_damage(&r, sk::FRENZY, &d), 23);
        // backstab: int(20 * (100 * 0.02 + 2)) = 80; without a piercer the base is 3
        assert_eq!(base_skill_damage(&r, sk::BACKSTAB, &d), 80);
        d.backstab_base = None;
        assert_eq!(base_skill_damage(&r, sk::BACKSTAB, &d), 12);
        // an NPC backstabs for round((max - min) / 1.9) at a third of the skill bonus
        let n = DamageSource {
            level: 40,
            skill_level: 150,
            npc_damage: Some((10, 48)),
            ..Default::default()
        };
        assert_eq!(
            base_skill_damage(&r, sk::BACKSTAB, &n),
            (20.0f32 * (150.0 * 0.02 / 3.0 + 2.0)) as i64
        );
        assert_eq!(base_skill_damage(&r, 1, &n), 0);
    }

    #[test]
    fn range_mod_steps_with_the_larger_size() {
        assert_eq!(range_size_mod(5.0, 6.0), 20.0);
        assert_eq!(range_size_mod(12.0, 3.0), 20.0 + 8.0 + 2.0);
        assert_eq!(range_size_mod(15.0, 9.0), 44.0);
        assert_eq!(range_size_mod(30.0, 9.0), 77.0);
    }

    #[test]
    fn skill_up_chance_decays_with_skill_and_floors_at_the_minimum() {
        let r = rules();
        // (25 - 2 + 10) * 0.99^0 + 2 = 35 at skill 0, scaled by SkillUpModifier 100
        assert!((skill_up_chance(&r, 0, 10) - 35.0).abs() < 1e-9);
        assert!(skill_up_chance(&r, 200, 10) < skill_up_chance(&r, 50, 10));
        // a modifier low enough to sit at or under the minimum uses the minimum
        assert_eq!(skill_up_chance(&r, 100, -40), 2.0);
    }

    #[test]
    fn damage_packet_types_follow_the_skill_damage_table() {
        use crate::combat::damage_type;
        assert_eq!(damage_type(skill::ONE_HAND_SLASHING), 1);
        assert_eq!(damage_type(sk::KICK), 30);
        assert_eq!(damage_type(sk::ROUND_KICK), 30);
        assert_eq!(damage_type(sk::BASH), 10);
        assert_eq!(damage_type(sk::BACKSTAB), 8);
        assert_eq!(damage_type(sk::ARCHERY), 7);
        assert_eq!(damage_type(sk::TIGER_CLAW), 23);
        assert_eq!(damage_type(skill::TWO_HAND_PIERCING), 36);
        assert_eq!(damage_type(skill::HAND_TO_HAND), 4);
        // outside 0..=77 the packet says hand to hand
        assert_eq!(damage_type(90), 4);
    }

    #[test]
    fn rampage_params_become_attack_options() {
        let p = [20, 3, 150, 40, 0, 0, 0, 0, 0];
        let flurry = extra_options(&p, true, Special::None);
        assert_eq!(flurry.damage_percent, 1.5);
        assert_eq!(flurry.damage_flat, 40);
        assert_eq!(flurry.spec_mod, 0);
        let rampage = extra_options(&p, false, Special::Rampage);
        assert_eq!(rampage.damage_percent, 1.0);
        assert_eq!(rampage.spec_mod, 150);
        assert_eq!(rampage.packet_special(), 2);
        assert_eq!(
            extra_options(&p, false, Special::AreaRampage).packet_special(),
            1
        ); // no armor penetration: MeleeMitigation gets no options
        assert_eq!(flurry.armor_pen(), None);
        // parameters 4 and 5: the armor penetration MeleeMitigation reads
        let pen = extra_options(&[20, 3, 0, 0, 25, 10, 0, 0, 0], true, Special::None);
        assert_eq!(
            pen.armor_pen(),
            Some(eq_formulas::combat::ArmorPen {
                armor_pen_percent: 0.25,
                armor_pen_flat: 10
            })
        );
    }

    /// GetItemBaneDamageBody/Race(.., true) and GetItemRequired/RecommendedLevel(true): a weapon's augments add
    /// their bane damage and raise its level requirements.
    #[test]
    fn augments_add_bane_damage_and_raise_the_weapon_levels() {
        let mut ids = Serials::default();
        let sword = test_item(1001, |d| {
            d.BaneDmgBody = 3;
            d.BaneDmgAmt = 10;
            d.ReqLevel = 20;
            d.RecLevel = 30;
        });
        let aug = test_item(1002, |d| {
            d.BaneDmgBody = 3;
            d.BaneDmgAmt = 5;
            d.BaneDmgRace = 7;
            d.BaneDmgRaceAmt = 4;
            d.ReqLevel = 40;
            d.RecLevel = 25;
        });
        let mut inst = ItemInstance::new(sword, 0, &mut ids);
        inst.put_augment(0, ItemInstance::new(aug, 0, &mut ids));
        let w = view_of(&inst, 1, 1, 0);
        assert_eq!((w.req_level, w.rec_level), (40, 30));
        let mut m = eq_formulas::Mob {
            bodytype: 3,
            race: 7,
            ..Default::default()
        };
        assert_eq!(Server::bane_damage(&w, &m), 19);
        m.race = 1;
        assert_eq!(Server::bane_damage(&w, &m), 15);
    }

    /// Lord Inquisitor Seru's second phase has "melee immune except bane" (special 22, race 236, bodytype 16). Against him
    /// `GetWeaponDamage` (attack.cpp:1179) gives a plain bow and a plain arrow 0, so a shot with both is DMG_INVULNERABLE
    /// (special_attacks.cpp:1091-1127), but the Yttrium-Imbued Oak Bow (item 9243: bane damage 10 against race 236) alone
    /// is enough: the arrow's 0 changes nothing. A thrown item with bane damage hurts him, a plain one does not.
    #[test]
    fn a_yttrium_bow_and_a_thrown_bane_item_hurt_a_target_that_only_bane_hurts() {
        let mut s = server_with_zone(&[]);
        let me = add_client(&mut s, 1, 65, [0.0; 4]);
        let seru = add_npc(&mut s, 66, 1_000_000, "22,1", [5.0, 0.0, 0.0, 0.0]);
        {
            let n = s.entity.npcs.get_mut(&seru).unwrap();
            n.race = 236;
            n.bodytype = 16;
        }
        let d = s.fighter(seru).unwrap();
        let mut ids = Serials::default();
        let mut view = |s: &mut Server, id: u32, f: &dyn Fn(&mut crate::item_data::ItemData)| {
            let item = test_item(id, |d| {
                d.Damage = 30;
                d.Delay = 35;
                d.Magic = 1;
                d.Slots = 0xffff_ffff;
                d.Races = 0xffff;
                d.Classes = 0xffff;
                f(d);
            });
            let _ = &s;
            view_of(&ItemInstance::new(item, 0, &mut ids), 1, 1, 0)
        };
        let bow_plain = view(&mut s, 9000, &|d| d.ItemType = 5);
        let bow_yttrium = view(&mut s, 9243, &|d| {
            d.ItemType = 5;
            d.BaneDmgRace = 236;
            d.BaneDmgRaceAmt = 10;
        });
        let arrow = view(&mut s, 9001, &|d| {
            d.ItemType = 27;
            d.Damage = 8;
            d.Delay = 0;
        });
        let thrown_bane = view(&mut s, 9002, &|d| {
            d.ItemType = 11;
            d.BaneDmgRace = 236;
            d.BaneDmgRaceAmt = 7;
        });
        let thrown_plain = view(&mut s, 9003, &|d| d.ItemType = 11);
        let dmg = |s: &mut Server, w: &ItemView| s.weapon_damage_rolled(me, &d, Some(w), false);
        // plain bow and arrow: nothing from either, the shot is invulnerable
        assert_eq!(dmg(&mut s, &bow_plain), 0);
        assert_eq!(dmg(&mut s, &arrow), 0);
        // the Yttrium bow: its damage and its bane (30 + 10), whatever the arrow gives
        assert_eq!(dmg(&mut s, &bow_yttrium), 40);
        // thrown items
        assert_eq!(dmg(&mut s, &thrown_plain), 0);
        assert_eq!(dmg(&mut s, &thrown_bane), 37);
    }

    /// special_attacks.cpp:238: against a target that only bane hurts (special 22) a kick is DMG_INVULNERABLE whatever
    /// the foot wears, but a backstab (`skill != SkillBackstab`) goes on: with a piercer that has bane damage against the
    /// target it hurts, with a plain one it never starts (`GetWeaponDamage` is 0).
    #[tokio::test]
    async fn against_a_bane_only_target_a_kick_is_invulnerable_and_a_bane_backstab_hurts() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::ROGUE, 50, NEAR);
        let k = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, k, sk::KICK, 100, 200);
        give_skill(&mut s, c, sk::BACKSTAB, 100, 200);
        let n = add_npc(&mut s, 50, 100_000, "22,1", npc_at(2.0, 0.0));
        s.entity.npcs.get_mut(&n).unwrap().race = 236;
        let from = Body::from(&s.entity.clients[&c]);
        let behind_heading = [0.0f32, 256.0]
            .into_iter()
            .find(|&h| {
                let mut to = Body::from(&s.entity.npcs[&n]);
                to.pos[3] = h;
                behind(from, to)
            })
            .expect("one of the two headings is behind");
        s.entity.npcs.get_mut(&n).unwrap().position[3] = behind_heading;
        target(&mut s, c, n);
        let wield = |s: &mut Server, bane: bool| {
            give_item(s, c, invslot::slotPrimary, 1, |d| {
                d.ItemType = ITEM_1H_PIERCING;
                d.Damage = 10;
                d.BackstabDmg = 20;
                d.Delay = 20;
                if bane {
                    d.BaneDmgRace = 236;
                    d.BaneDmgRaceAmt = 6;
                }
            });
        };
        // the kick: invulnerable
        target(&mut s, k, n);
        s.op_combat_ability(k, u32::from(n), 100, sk::KICK).await;
        let kick = damage_packets(&mut s, k)
            .into_iter()
            .find(|h| h.source == k)
            .expect("the kick");
        assert_eq!({ kick.damage } as i32, -5, "DMG_INVULNERABLE");
        // a plain piercer: no backstab at all
        clear(&mut s, c);
        crate::timer::set_for_test(20_000);
        wield(&mut s, false);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        assert!(
            damage_packets(&mut s, c)
                .iter()
                .all(|h| h.source != c || h.r#type != 8),
            "no backstab with a plain weapon"
        );
        // a bane piercer: the backstab hurts
        clear(&mut s, c);
        crate::timer::set_for_test(40_000);
        wield(&mut s, true);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        let stab = damage_packets(&mut s, c)
            .into_iter()
            .find(|h| h.source == c && h.r#type == 8)
            .expect("the backstab");
        assert!({ stab.damage } as i32 > 0, "the backstab hurts: {}", {
            stab.damage
        });
    }

    /// The whole shot (`DoArcheryAttackDmg`, special_attacks.cpp:1091-1127) at Seru: a plain bow and arrow is DMG_INVULNERABLE, the
    /// Yttrium-Imbued Oak Bow (bane damage against race 236) hurts. Ranged hits go through `DoAttack`, not
    /// `DoSpecialAttackDamage`, so special 22 does not make the shot invulnerable by itself.
    #[tokio::test]
    async fn a_shot_at_a_bane_only_target_hurts_only_with_a_bane_bow() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::RANGER, 65, NEAR);
        give_skill(&mut s, c, sk::ARCHERY, 200, 240);
        let n = add_npc(&mut s, 66, 1_000_000, "22,1", npc_at(5.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().race = 236;
        s.entity.npcs.get_mut(&n).unwrap().bodytype = 16;
        target(&mut s, c, n);
        let mut ids = Serials::default();
        let mut view = |id: u32, f: &dyn Fn(&mut crate::item_data::ItemData)| {
            let item = test_item(id, |d| {
                d.Magic = 1;
                d.Slots = 0xffff_ffff;
                d.Races = 0xffff;
                d.Classes = 0xffff;
                f(d);
            });
            view_of(&ItemInstance::new(item, 0, &mut ids), 1, class::RANGER, 0)
        };
        let plain = view(9000, &|d| {
            d.ItemType = 5;
            d.Damage = 30;
            d.Delay = 35;
        });
        let yttrium = view(9243, &|d| {
            d.ItemType = 5;
            d.Damage = 30;
            d.Delay = 35;
            d.BaneDmgRace = 236;
            d.BaneDmgRaceAmt = 10;
        });
        let arrow = view(9001, &|d| {
            d.ItemType = 27;
            d.Damage = 8;
        });
        async fn shot(
            s: &mut Server,
            c: u16,
            n: u16,
            bow: &ItemView,
            arrow: &ItemView,
        ) -> Vec<i32> {
            s.entity.clients.get_mut(&c).unwrap().outbox.clear();
            s.do_archery_attack_damage(c, n, bow, arrow, 21).await;
            super::tests::damage_packets(s, c)
                .into_iter()
                .filter(|h| h.source == c)
                .map(|h| { h.damage } as i32)
                .collect()
        }
        let none = shot(&mut s, c, n, &plain, &arrow).await;
        assert!(
            none.iter().all(|&d| d == -5),
            "a plain shot is invulnerable: {none:?}"
        );
        let mut landed = false;
        for _ in 0..60 {
            crate::timer::set_for_test(10_000);
            if shot(&mut s, c, n, &yttrium, &arrow)
                .await
                .iter()
                .any(|&d| d > 0)
            {
                landed = true;
                break;
            }
        }
        assert!(landed, "the Yttrium bow hurts him");
    }

    // ---- fixtures -------------------------------------------------------------------------

    use crate::client::{ClientState, ConnState};
    use crate::item_instance::{Serials, test_item};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::random::Scripted;
    use eq_rof2::structs::emu::CombatDamage_Struct;
    use std::sync::Arc;

    fn server_with_zone(values: &[f64]) -> Server {
        let (mut s, _rx) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        z.spawns.random = Box::new(Scripted::new(values));
        s.zone = Some(z);
        // the tests below see the damage at once; the shot that flies has its own test
        s.rules.set("Combat:ProjectileDmgOnImpact", "false");
        crate::timer::set_for_test(10_000);
        s
    }

    fn add_client(s: &mut Server, class_: u8, level: u8, pos: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = class_;
        c.level = level;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = pos;
        c.pp.gm = 1;
        c.current_hp = 5000;
        c.pp.race = 1;
        c.race = 1;
        s.entity.add_client(c)
    }

    fn add_npc(s: &mut Server, level: u8, hp: i64, special: &str, pos: [f32; 4]) -> u16 {
        let mut t = NpcType {
            class_: 1,
            level,
            max_hp: hp,
            current_hp: hp,
            special_abilities: special.into(),
            ..Default::default()
        };
        t.combat.min_damage = 5;
        t.combat.max_damage = 20;
        t.aggroradius = 70;
        s.add_npc(Npc::new(Arc::new(t), 0, pos, None))
    }

    fn give_skill(s: &mut Server, id: u16, skill: usize, value: u32, cap: u16) {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.pp.skills[skill] = value;
        let (class_, level) = (c.class_, c.level);
        // (and at `Character:MaxLevel`, where `CanHaveSkill` reads it)
        let max_level = s.rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
        caps.insert((class_, level, skill as u8), cap);
        caps.insert((class_, max_level, skill as u8), cap);
    }

    fn give_item(
        s: &mut Server,
        id: u16,
        slot: i16,
        charges: i16,
        f: impl FnOnce(&mut crate::item_data::ItemData),
    ) {
        let item = test_item(1000 + slot as u32, |d| {
            d.Classes = 0xffff;
            d.Races = 0xffff;
            d.Slots = 0x7f_ffff;
            f(d)
        });
        let inst = ItemInstance::new(item, charges, &mut Serials::default());
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.items.inv.put_item(slot, inst);
    }

    fn damage_packets(s: &mut Server, id: u16) -> Vec<CombatDamage_Struct> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Damage)
            .filter_map(|(_, p)| pod::read::<CombatDamage_Struct>(p).ok())
            .collect()
    }

    fn has_op(s: &Server, id: u16, op: eq_rof2::EmuOp) -> bool {
        s.entity.clients[&id].outbox.iter().any(|(o, _)| *o == op)
    }

    fn skill_of(s: &Server, id: u16, skill: usize) -> u32 {
        let skills = s.entity.clients[&id].pp.skills;
        skills[skill]
    }

    fn clear(s: &mut Server, id: u16) {
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    }

    fn target(s: &mut Server, c: u16, n: u16) {
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
    }

    fn hate(s: &mut Server, n: u16, c: u16, amount: i64) {
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        let rampage = npc.rampage_ability();
        npc.combat.add_hate(c, amount, 0, rampage);
    }

    // the client stands at the origin; an NPC two units away is in reach
    const NEAR: [f32; 4] = [0.0, 0.0, 3.0, 0.0];
    fn npc_at(y: f32, heading: f32) -> [f32; 4] {
        [0.0, y, 3.0, heading]
    }
    const RANGED: u32 = SLOT_RANGE as u32;

    // ---- Mob::HateSummon ---------------------------------------------------------------------

    #[test]
    fn a_summon_in_an_instance_keeps_the_client_in_that_instance() {
        let mut s = server_with_zone(&[]);
        s.zone.as_mut().unwrap().instance_id = 7;
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 40.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "1,1", NEAR);
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 50_000;
        hate(&mut s, n, c, 100);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        clear(&mut s, c);
        assert!(s.hate_summon(n));
        let z = s.entity.clients[&c]
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_RequestClientZoneChange)
            .map(|(_, p)| p.clone())
            .expect("the summon moves the client");
        // RequestClientZoneChange_Struct {zone_id u16, instance_id u16, ..}: Mob::HateSummon
        // passes zone->GetZoneID(), zone->GetInstanceID(); instance 0 zoned the client out
        assert_eq!(u16::from_le_bytes([z[0], z[1]]), 2);
        assert_eq!(u16::from_le_bytes([z[2], z[3]]), 7);
    }

    // ---- Mob::DoMeleeSkillAttackDmg ---------------------------------------------------------

    #[tokio::test]
    async fn a_melee_skill_attack_from_a_script_hits_with_the_given_skill_and_raises_hate() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        // a chance modifier that makes the to-hit certain: the swing lands on some random-free path
        // or misses, but the target is on the hate list either way and no damage packet is skipped
        s.do_melee_skill_attack_dmg(c, n, 100, sk::KICK, 1000, 0, false)
            .await;
        assert!(s.entity.npcs[&n].combat.hate.contains(c));
        // the C++ returns before anything when the target is immune to melee
        let n2 = add_npc(&mut s, 50, 100_000, "19,1", npc_at(2.0, 128.0));
        s.do_melee_skill_attack_dmg(c, n2, 100, sk::KICK, 1000, 0, false)
            .await;
        assert!(!s.entity.npcs[&n2].combat.hate.contains(c));
        // an invulnerable one too
        let n3 = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n3).unwrap().invulnerable = true;
        s.do_melee_skill_attack_dmg(c, n3, 100, sk::KICK, 1000, 0, false)
            .await;
        assert!(!s.entity.npcs[&n3].combat.hate.contains(c));
    }

    /// A crippling blow's stun is `defender->Stun()` here too: a longer stun is kept.
    #[tokio::test]
    async fn a_crippling_skill_attack_keeps_a_longer_stun() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        s.entity.clients.get_mut(&c).unwrap().combat.berserk = true;
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.stun.start(60_000);
        s.do_melee_skill_attack_dmg(c, n, 100, sk::KICK, 10_000, 0, false)
            .await;
        assert_eq!(s.entity.npcs[&n].combat.stun.remaining(), 60_000);
    }

    /// `DoMeleeSkillAttackDmg` (special_attacks.cpp:2598): the offense skill (the dummy skill 67 of a script or a spell) is shown as a Tiger
    /// Claw, "strike": its damage packet has that skill's type.
    #[tokio::test]
    async fn an_offense_skill_attack_is_shown_as_a_tiger_claw() {
        let mut types = vec![];
        for skill in [67, sk::TIGER_CLAW] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            s.do_melee_skill_attack_dmg(c, n, 100, skill, 10_000, 0, false)
                .await;
            let t: Vec<u8> = damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == c)
                .map(|h| h.r#type)
                .collect();
            assert_eq!(t.len(), 1, "skill {skill}");
            types.push(t[0]);
        }
        // the Tiger Claw's damage type (SkillDamageTypes[52])
        assert_eq!(types, [23, 23]);
    }

    /// `CanDoSpecialAttack` (special_attacks.cpp:2620): a caster with no target takes the victim as its target.
    #[tokio::test]
    async fn a_melee_skill_attack_targets_a_caster_without_a_target() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        assert_eq!(s.entity.clients[&c].combat.target, None);
        s.do_melee_skill_attack_dmg(c, n, 100, sk::KICK, 10_000, 0, false)
            .await;
        assert_eq!(s.entity.clients[&c].combat.target, Some(n));
    }

    /// `Mob::DoSpecialAttackDamage` leaves the offense skill (33) as it is (255); only `DoMeleeSkillAttackDmg` switches it to a Tiger Claw.
    #[tokio::test]
    async fn a_special_attack_with_the_offense_skill_keeps_its_damage_type() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.do_special_attack_damage(c, n, 33, 100, 1, -1, 0).await;
        let t: Vec<u8> = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == c)
            .map(|h| h.r#type)
            .collect();
        assert_eq!(t, [255]);
    }

    /// SE_SkillAttack with the throwing or archery skill is `DoThrowingAttackDmg` / `DoArcheryAttackDmg` (spell_effects.cpp:2444): their hit has
    /// no minimum damage (an NPC's own minimum is not part of it, as it is in `DoMeleeSkillAttackDmg`'s), so a one point shot of an NPC with a
    /// minimum of 50 does not hit for 50.
    #[tokio::test]
    async fn a_ranged_skill_attack_spell_of_an_npc_has_no_minimum_damage() {
        for skill in [sk::ARCHERY, sk::THROWING] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 10_000_000, "", npc_at(2.0, 128.0));
            let mut t = (*s.entity.npcs[&n].npc_type).clone();
            t.combat.min_damage = 50;
            t.combat.max_damage = 100;
            s.entity.npcs.get_mut(&n).unwrap().npc_type = std::sync::Arc::new(t);
            s.rules.set("Combat:ProjectileDmgOnImpact", "false");
            let mut spell = crate::spell_effects::tests::spell(5300, 193, 1, 0, true);
            spell.formula.skill = skill as i32;
            s.spells.insert_for_test(spell.clone());
            let mob = s.spell_mob(n).unwrap();
            for _ in 0..20 {
                s.land_spell(n, c, &mob, &spell).await;
            }
            let hits: Vec<u32> = damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == n && h.damage as i32 > 0)
                .map(|h| h.damage)
                .collect();
            assert!(!hits.is_empty(), "skill {skill}: it hit");
            assert!(hits.iter().all(|&d| d < 50), "skill {skill}: {hits:?}");
        }
    }

    // ---- class abilities ------------------------------------------------------------------

    #[tokio::test]
    async fn kick_damages_an_npc_with_the_kick_packet_type_and_honours_the_reuse_timer() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        give_skill(&mut s, c, sk::KICK, 100, 200);
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
        let hits = damage_packets(&mut s, c);
        let kick = hits.iter().find(|h| h.source == c).expect("the kick");
        assert_eq!(kick.r#type, 30);
        assert_eq!({ kick.target }, n);
        assert!(s.entity.npcs[&n].combat.hate.contains(c));
        assert!(
            s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .ability
                .active()
        );
        // a second kick inside the reuse time only prints the recovery message
        clear(&mut s, c);
        s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
        assert!(damage_packets(&mut s, c).is_empty());
        assert!(has_op(&s, c, OP_SpecialMesg));
        // after the timer (5 s - 1, halved by the 100-based haste quirk = 2 s) it kicks again
        crate::timer::set_for_test(10_000 + 2_100);
        clear(&mut s, c);
        s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
        assert!(!damage_packets(&mut s, c).is_empty());
    }

    #[tokio::test]
    async fn an_ability_needs_the_skill_the_target_and_reach() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        target(&mut s, c, n);
        // no skill cap: nothing happens
        s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
        assert!(damage_packets(&mut s, c).is_empty());
        give_skill(&mut s, c, sk::KICK, 100, 200);
        // the packet names another target
        s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
        s.op_combat_ability(c, u32::from(n) + 1, 100, sk::KICK)
            .await;
        assert_eq!(
            damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == c)
                .count(),
            1
        );
        // out of reach
        clear(&mut s, c);
        crate::timer::set_for_test(20_000);
        s.entity.npcs.get_mut(&n).unwrap().position = npc_at(300.0, 0.0);
        s.op_combat_ability(c, u32::from(n), 100, sk::KICK).await;
        assert!(damage_packets(&mut s, c).is_empty());
        // a class that cannot kick
        let w = add_client(&mut s, class::WIZARD, 50, NEAR);
        s.entity.npcs.get_mut(&n).unwrap().position = npc_at(2.0, 128.0);
        give_skill(&mut s, w, sk::KICK, 100, 200);
        target(&mut s, w, n);
        s.op_combat_ability(w, u32::from(n), 100, sk::KICK).await;
        assert!(damage_packets(&mut s, w).iter().all(|h| h.source != w));
    }

    #[tokio::test]
    async fn bash_with_a_shield_and_frenzy_use_their_own_damage_and_timers() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        give_skill(&mut s, c, sk::BASH, 100, 200);
        give_item(&mut s, c, invslot::slotSecondary, 1, |d| {
            d.ItemType = ITEM_SHIELD;
            d.AC = 50;
        });
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), 100, sk::BASH).await;
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the bash")
                .r#type,
            10
        );
        // bash hate: base 2 + int(min(50 / 25, 10) + 10) = 14, plus the shield's 50 AC
        assert!(s.entity.npcs[&n].combat.hate.hate_of(c) >= 64);
        assert!(
            s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .ability
                .active()
        );
        // a berserker's frenzy goes out as the frenzy damage type's table entry
        let b = add_client(&mut s, class::BERSERKER, 50, NEAR);
        give_skill(&mut s, b, sk::FRENZY, 100, 200);
        target(&mut s, b, n);
        s.op_combat_ability(b, u32::from(n), 100, sk::FRENZY).await;
        assert!(
            damage_packets(&mut s, b)
                .iter()
                .any(|h| h.source == b && h.r#type == 74)
        );
        assert!(
            s.entity
                .clients
                .get_mut(&b)
                .unwrap()
                .combat
                .ability
                .active()
        );
    }

    /// `GetSpellFuriousBash`: an off hand focus with SE_SpellHateMod and the 999 limit raises a bash's hate by
    /// its percent, and the client hears "Your %1 glows red.".
    #[tokio::test]
    async fn a_furious_bash_focus_raises_the_bash_hate() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        give_skill(&mut s, c, sk::BASH, 100, 200);
        let mut focus = crate::spell_effects::tests::spell(4000, 130, 100, 0, false);
        focus.formula.effect_id[1] = 137;
        focus.formula.base_value[1] = 999;
        s.spells.insert_for_test(focus);
        give_item(&mut s, c, invslot::slotSecondary, 1, |d| {
            d.ItemType = ITEM_SHIELD;
            d.AC = 50;
            d.Focus.Effect = 4000;
        });
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), 100, sk::BASH).await;
        // (14 + 50) doubled
        assert!(s.entity.npcs[&n].combat.hate.hate_of(c) >= 128);
        assert!(
            s.entity.clients[&c]
                .outbox
                .iter()
                .any(|(_, b)| b.len() > 8 && b[4..8] == 9075u32.to_le_bytes())
        );
    }

    /// `Mob::DoSpecialAttackDamage`: a bash adds the shield's own armor class to its hate (`item->GetItem()->AC`); the armor class of the
    /// augments in the shield is not part of it.
    #[tokio::test]
    async fn the_armor_class_of_a_shields_augments_is_not_bash_hate() {
        let mut hate = vec![];
        for augmented in [false, true] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            give_skill(&mut s, c, sk::BASH, 100, 200);
            give_item(&mut s, c, invslot::slotSecondary, 1, |d| {
                d.ItemType = ITEM_SHIELD;
                d.AC = 50;
            });
            if augmented {
                let aug = ItemInstance::new(
                    test_item(7777, |d| {
                        d.AC = 30;
                        d.Classes = 0xffff;
                        d.Races = 0xffff;
                    }),
                    0,
                    &mut Serials::default(),
                );
                let shield = s
                    .entity
                    .clients
                    .get_mut(&c)
                    .unwrap()
                    .items
                    .inv
                    .get_mut(invslot::slotSecondary)
                    .unwrap();
                shield.put_augment(0, aug);
                assert_eq!(
                    item_view(&s.entity.clients[&c], invslot::slotSecondary).map(|v| v.ac),
                    Some(80),
                    "the view of the shield counts the augment"
                );
            }
            target(&mut s, c, n);
            s.op_combat_ability(c, u32::from(n), 100, sk::BASH).await;
            hate.push(s.entity.npcs[&n].combat.hate.hate_of(c));
        }
        assert!(
            hate[0] > 50,
            "the shield's armor class is in the hate: {hate:?}"
        );
        // (the hit's own damage is in the hate too and is a point more with the augment worn: the augment's 30 would show)
        assert_eq!(
            hate[1] - hate[0],
            1,
            "the augment's armor class is not: {hate:?}"
        );
    }

    /// The hate a bot's bash puts on a target through `route` (0: the melee skill attack, a client's, as a script or a spell calls it; 1: the
    /// `Mob` special attack, as a script calls it; 2: the bot's own special attack), with a shield of armor class 50 and a furious bash focus
    /// worn in the off hand (`shield`), or with an empty one.
    async fn bot_bash_hate(route: u8, shield: bool) -> i64 {
        let mut s = server_with_zone(&[]);
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 60,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        let mut focus = crate::spell_effects::tests::spell(4000, 130, 100, 0, false);
        focus.formula.effect_id[1] = 137;
        focus.formula.base_value[1] = 999;
        s.spells.insert_for_test(focus);
        if shield {
            let item = test_item(8800, |d| {
                d.ItemType = ITEM_SHIELD;
                d.AC = 50;
                d.Focus.Effect = 4000;
                d.Classes = 0xffff;
                d.Races = 0xffff;
            });
            let bn = s.entity.npcs.get_mut(&bot).unwrap();
            bn.equipment[14] = Some(item.clone());
            bn.bot.as_mut().unwrap().worn.push(crate::bot::WornItem {
                slot: 14,
                item,
                color: 0,
                inst: None,
                charges: 1,
            });
        }
        {
            let b = s.entity.npcs.get_mut(&bot).unwrap();
            (b.max_hp, b.current_hp) = (5000, 5000);
            b.combat.target = Some(n);
        }
        match route {
            0 => {
                s.do_melee_skill_attack_dmg(bot, n, 10, sk::BASH, 0, 0, false)
                    .await;
            }
            1 => {
                s.do_special_attack_damage(bot, n, sk::BASH, 10, 1, -1, 0)
                    .await;
            }
            _ => {
                s.do_bot_special_attack_damage(bot, n, sk::BASH, 10, 1, -1, 0)
                    .await;
            }
        }
        s.entity.npcs[&n].combat.hate.hate_of(bot)
    }

    /// `Mob::DoMeleeSkillAttackDmg` and `Mob::DoSpecialAttackDamage` add a shield's armor class and its furious bash focus to a bash's hate for
    /// a client only (special_attacks.cpp:250, 2567); a bot has them only in its own `Bot::DoSpecialAttackDamage`. A bot with a shield bashes
    /// for the hate of one without through the first two and for more through its own.
    #[tokio::test]
    async fn a_bots_shield_adds_bash_hate_only_to_the_bots_own_special_attack() {
        for route in [0, 1] {
            assert_eq!(
                bot_bash_hate(route, true).await,
                bot_bash_hate(route, false).await,
                "route {route}"
            );
        }
        // (10 + 50) * 2 against 10, both with the same initial aggro bonus: the shield's armor class, doubled by its furious bash focus
        let (with, without) = (bot_bash_hate(2, true).await, bot_bash_hate(2, false).await);
        assert_eq!(with - without, (10 + 50) * 2 - 10, "{with} {without}");
    }

    #[tokio::test]
    async fn a_monk_special_attack_uses_the_monk_table_and_skill_ups() {
        // the first real draw is the skill-up roll (0 < chance), later draws are the swing's
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        give_skill(&mut s, c, sk::FLYING_KICK, 10, 200);
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), 100, sk::FLYING_KICK)
            .await;
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the flying kick")
                .r#type,
            30
        );
        assert_eq!(skill_of(&s, c, sk::FLYING_KICK), 11);
        assert!(has_op(&s, c, OP_SkillUpdate));
        // tiger claw has its own timer, so the flying kick's does not block it
        give_skill(&mut s, c, sk::TIGER_CLAW, 100, 200);
        clear(&mut s, c);
        s.op_combat_ability(c, u32::from(n), 100, sk::TIGER_CLAW)
            .await;
        assert!(damage_packets(&mut s, c).iter().any(|h| h.source == c));
    }

    /// SE 288 SkillAttackProc: a buff with the effect (1000 = always, limit value = the skill, max value = the
    /// spell) casts its spell on the target after a kick.
    #[tokio::test]
    async fn a_skill_attack_proc_casts_after_the_skill() {
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        target(&mut s, c, n);
        // the proc spell: a snare of 35 %
        let mut snare = crate::spell_effects::tests::spell(981, 3, -35, 100, true);
        snare.formula.no_resist = 1;
        snare.formula.target_type = 5;
        snare.range = 200.0;
        s.spells.insert_for_test(snare);
        let mut proc = crate::spell_effects::tests::spell(980, 288, 1000, 100, false);
        proc.limit_value[0] = sk::KICK as i32;
        proc.formula.max_value[0] = 981;
        s.spells.insert_for_test(proc);
        crate::bonus_consumers::tests::put(&mut s, c, 0, 980);
        // a skill that is not the proc's does nothing
        s.do_special_attack_damage(c, n, sk::BASH, 10, 0, 0, 10)
            .await;
        assert_eq!(s.entity.npcs[&n].buffs.speed, 0);
        s.do_special_attack_damage(c, n, sk::KICK, 10, 0, 0, 10)
            .await;
        assert_eq!(s.entity.npcs[&n].buffs.speed, -35);
    }

    /// A miss on an NPC an EVENT_DEATH kept at 0 hit points does not kill it again: `SetHP`, `HasDied` and `Death` are inside
    /// `if (damage > 0)` (attack.cpp:4086, 4265-4290), the damage before the runes; a hit does.
    #[tokio::test]
    async fn a_miss_does_not_kill_an_npc_at_0_hit_points() {
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 0;
        assert!(
            s.attack_allowed(c, n),
            "IsAttackAllowed has no hit point check"
        );
        let miss = DamageHitInfo {
            damage_done: 0,
            ..Default::default()
        };
        s.apply_melee_damage(c, n, &miss).await;
        assert!(s.entity.npcs.contains_key(&n), "a miss");
        let hit = DamageHitInfo {
            damage_done: 5,
            ..Default::default()
        };
        s.apply_melee_damage(c, n, &hit).await;
        assert!(!s.entity.npcs.contains_key(&n), "a hit");
    }

    /// `AEAttack` runs `Client::DoAttackRounds(target, slot_id)` for a client that is no monk or ranger (effects.cpp:1327-1337): the rounds
    /// are those of the hand the slot names. The off hand rounds try the Double Attack skill-up only with 150 skill (or a bonus): a
    /// warrior at 100 raises it with the primary slot and not with the secondary one.
    #[tokio::test]
    async fn an_area_attack_runs_the_rounds_of_the_slot_it_was_given() {
        use eq_formulas::mob::skill::DOUBLE_ATTACK;
        for (slot, skill_value, raised) in [
            (SLOT_PRIMARY, 100, true),
            (eq_formulas::combat::SLOT_SECONDARY, 100, false),
            (eq_formulas::combat::SLOT_SECONDARY, 150, true),
        ] {
            let mut s = server_with_zone(&[0.0; 64]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            give_skill(&mut s, c, DOUBLE_ATTACK, skill_value, 250);
            add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            s.ae_attack(c, 40.0, slot, 0, false, 1).await;
            assert_eq!(
                skill_of(&s, c, DOUBLE_ATTACK) > skill_value,
                raised,
                "slot {slot} at {skill_value}"
            );
        }
    }

    /// `Mob::Attack` refuses a swing while its attacker casts, unless that is a bard or the attack is a spell's own (`IsCasting() &&
    /// GetClass() != Class::Bard && !IsFromSpell`, attack.cpp:1578-1587): an area attack of a quest does not swing, the one of a spell does
    /// (Rampage), and a bard's does.
    #[tokio::test]
    async fn a_player_that_casts_swings_only_as_a_bard_or_from_a_spell() {
        // (the class, whether the attack is the spell's own) -> whether it swings
        for (class_, from_spell, swings) in [
            (class::WARRIOR, false, false),
            (class::WARRIOR, true, true),
            (class::BARD, false, true),
        ] {
            let mut s = server_with_zone(&[0.0; 16]);
            let c = add_client(&mut s, class_, 50, NEAR);
            add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            s.entity.clients.get_mut(&c).unwrap().casting.active =
                Some(crate::spells::Cast::for_test(std::sync::Arc::new(
                    crate::spell_effects::tests::spell(1, 0, 0, 0, false),
                )));
            s.ae_attack(c, 40.0, SLOT_PRIMARY, 0, from_spell, 1).await;
            assert_eq!(
                has_op(&s, c, OP_Damage),
                swings,
                "class {class_}, from a spell {from_spell}"
            );
            // the flag is the attack's own: it is off again
            assert!(!s.entity.clients[&c].combat.attack_from_spell);
        }
    }

    /// The exemption of a spell's own attack is not the riposte's: a counter swing of a casting player inside a spell's area attack is
    /// refused (`DoRiposte` calls `Attack` with `IsFromSpell` false), and the same player's own swing is not.
    #[tokio::test]
    async fn a_spells_attack_does_not_exempt_the_riposte_counter_swing() {
        let mut s = server_with_zone(&[0.0; 16]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.casting.active = Some(crate::spells::Cast::for_test(std::sync::Arc::new(
            crate::spell_effects::tests::spell(1, 0, 0, 0, false),
        )));
        cl.combat.attack_from_spell = true;
        let swing = |s: &mut Server, riposte, counter| {
            s.single_swing_ex(c, n, SLOT_PRIMARY, riposte, counter)
        };
        assert!(swing(&mut s, false, false).is_some(), "its own swing");
        assert!(
            swing(&mut s, true, false).is_some(),
            "a script's from_riposte swing"
        );
        assert!(swing(&mut s, true, true).is_none(), "the counter swing");
    }

    /// `Mob:Attack(.., is_from_spell)` of a script: a casting player swings only when the call says it is a spell's attack, and the
    /// flag is what it was before the call (a nested one keeps the outer flag).
    #[tokio::test]
    async fn a_scripts_attack_from_a_spell_swings_while_the_player_casts() {
        use eq_quest_lua::ActOp;
        // (from_spell, the flag before the call) -> swings
        for (from_spell, outer) in [(false, false), (true, false), (false, true)] {
            let mut s = server_with_zone(&[0.0; 16]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.casting.active = Some(crate::spells::Cast::for_test(std::sync::Arc::new(
                crate::spell_effects::tests::spell(1, 0, 0, 0, false),
            )));
            cl.combat.attack_from_spell = outer;
            s.quest_act(
                c,
                ActOp::Attack {
                    target: u32::from(n),
                    hand: 13,
                    from_riposte: false,
                    from_spell,
                    opts: None,
                },
            )
            .await;
            assert_eq!(
                has_op(&s, c, OP_Damage),
                from_spell,
                "from a spell {from_spell}"
            );
            assert_eq!(
                s.entity.clients[&c].combat.attack_from_spell, outer,
                "restored"
            );
        }
        // a spell's area attack inside another one: the outer flag is what is left
        let mut s = server_with_zone(&[0.0; 16]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .combat
            .attack_from_spell = true;
        s.ae_attack(c, 40.0, SLOT_PRIMARY, 0, false, 1).await;
        assert!(s.entity.clients[&c].combat.attack_from_spell);
    }

    /// `DoRiposte` rolls the skill riposte (the Return Kick AAs, SE 224 with a skill) after its counter swing, also when `Mob::Attack`
    /// refused that swing (a casting player): the monk ripostes an NPC's swing, does not swing back while it casts, and still makes
    /// its special attack (a monk's has no casting check, `Client::DoClassAttacks`'s `spellend_timer` is the other classes', attack.cpp:5655-5693).
    #[tokio::test]
    async fn a_casting_player_that_ripostes_still_makes_its_skill_riposte() {
        use crate::aa::AaData;
        use eq_db_repos::tables::{
            aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
        };
        use eq_formulas::mob::skill::RIPOSTE;
        // (casting, the AA) -> the packets of the player's own attacks (the counter swing and the special attack)
        let mut counts = std::collections::HashMap::new();
        for (casting, aa) in [(false, true), (true, true), (true, false)] {
            let mut s = server_with_zone(&[0.0; 64]);
            s.rules.set("Combat:UseLiveRiposteMechanics", "true");
            let c = add_client(&mut s, class::MONK, 50, NEAR);
            give_skill(&mut s, c, RIPOSTE, 250, 250);
            give_skill(&mut s, c, sk::KICK, 100, 250);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            if aa {
                s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
                    vec![AaAbility {
                        id: 10,
                        first_rank_id: 100,
                        ..Default::default()
                    }],
                    vec![AaRanks {
                        id: 100,
                        cost: 1,
                        next_id: -1,
                        ..Default::default()
                    }],
                    vec![AaRankEffects {
                        rank_id: 100,
                        slot: 1,
                        effect_id: 224,
                        base1: 100,
                        base2: sk::KICK as i32,
                    }],
                    vec![],
                ));
                s.entity
                    .clients
                    .get_mut(&c)
                    .unwrap()
                    .aa
                    .ranks
                    .insert(10, (1, 0));
            }
            if casting {
                s.entity.clients.get_mut(&c).unwrap().casting.active =
                    Some(crate::spells::Cast::for_test(std::sync::Arc::new(
                        crate::spell_effects::tests::spell(1, 0, 0, 0, false),
                    )));
            }
            s.melee_swing(n, c, SLOT_PRIMARY).await;
            let riposted = damage_packets(&mut s, c)
                .iter()
                .any(|h| h.source == n && i64::from(h.damage as i32) == DMG_RIPOSTED);
            assert!(riposted, "casting {casting}: the warrior ripostes");
            let own = damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == c)
                .count();
            counts.insert((casting, aa), own);
        }
        assert_eq!(counts[&(true, false)], 0, "no swing back while it casts");
        assert!(counts[&(true, true)] > 0, "the skill riposte is rolled");
        assert!(
            counts[&(false, true)] > counts[&(true, true)],
            "and the counter swing is made when it does not"
        );
    }

    /// The refused counter swing of `DoRiposte` rolls what it would (attack.cpp:5655-5693) and in its order: the double riposte (SE 223)
    /// first, the skill riposte (the Return Kick AA) second. A casting monk with each at 50: the draws 99, 0 give the kick only if the
    /// skill riposte is the second.
    #[tokio::test]
    async fn the_followups_of_a_riposte_roll_the_double_riposte_before_the_skill_attack() {
        use crate::aa::AaData;
        use eq_db_repos::tables::{
            aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
        };
        for (draws, kick) in [([99.0, 0.0], true), ([0.0, 99.0], false)] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::MONK, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
                vec![AaAbility {
                    id: 10,
                    first_rank_id: 100,
                    ..Default::default()
                }],
                vec![AaRanks {
                    id: 100,
                    cost: 1,
                    next_id: -1,
                    ..Default::default()
                }],
                vec![AaRankEffects {
                    rank_id: 100,
                    slot: 1,
                    effect_id: 224,
                    base1: 50,
                    base2: sk::KICK as i32,
                }],
                vec![],
            ));
            s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .aa
                .ranks
                .insert(10, (1, 0));
            let double = crate::spell_effects::tests::spell(5300, 223, 50, 100, false);
            s.spells.insert_for_test(double.clone());
            let mob = s.spell_mob(c).unwrap();
            s.land_spell(c, c, &mob, &double).await;
            s.entity.clients.get_mut(&c).unwrap().casting.active =
                Some(crate::spells::Cast::for_test(std::sync::Arc::new(
                    crate::spell_effects::tests::spell(1, 0, 0, 0, false),
                )));
            s.zone.as_mut().unwrap().spawns.random = Box::new(Scripted::new(&draws));
            let (swings, skill) = s.riposte_followups(c, n);
            assert!(
                swings.is_empty(),
                "the swings of a casting player are refused"
            );
            assert_eq!(skill.is_some(), kick, "draws {draws:?}");
        }
    }

    /// A special attack that is riposted gets the whole `DoRiposte` (attack.cpp:5655-5693): the double riposte gives a second counter
    /// swing too.
    #[tokio::test]
    async fn a_riposted_special_attack_gets_the_double_riposte_too() {
        let double = crate::spell_effects::tests::spell(5300, 223, 100, 100, false);
        let mut counters = [0, 0];
        for (i, buffed) in [false, true].into_iter().enumerate() {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 256.0));
            s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
            s.rules.set("Combat:UseLiveRiposteMechanics", "true");
            s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
            if buffed {
                s.spells.insert_for_test(double.clone());
                let mob = s.spell_mob(n).unwrap();
                s.land_spell(n, n, &mob, &double).await;
            }
            s.do_special_attack_damage(c, n, sk::KICK, 30, 1, -1, 0)
                .await;
            counters[i] = damage_packets(&mut s, c)
                .iter()
                // (the packets of the NPC's counter swings at the player, not of the spell it was buffed with)
                .filter(|h| {
                    h.source == n && h.target == c && i64::from(h.damage as i32) != DMG_RIPOSTED
                })
                .count();
        }
        assert!(counters[0] >= 1, "the counter swing");
        assert_eq!(counters[1], counters[0] + 1, "the double riposte's swing");
    }

    /// `DoRiposte` stops when the attacker dies (`HasDied()`, attack.cpp:5667, 5678): a player that its second counter swing (the double
    /// riposte of SE 223) kills takes no third one (SE 224's), both at 100 %. The swing that did not happen draws nothing: the draws of
    /// the riposted kick are the same with the second double riposte and without it.
    #[tokio::test]
    async fn the_riposte_of_a_special_attack_stops_when_its_attacker_dies() {
        let mut draws = [0, 0];
        for (i, effects) in [&[223][..], &[223, 224][..]].into_iter().enumerate() {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 256.0));
            s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
            s.rules.set("Combat:UseLiveRiposteMechanics", "true");
            s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
            // (a counter swing of 11 leaves it at -1, and the second takes it to -12, where a player dies)
            s.entity.clients.get_mut(&c).unwrap().set_combat_hp(10);
            for (id, &effect) in (5300..).zip(effects) {
                let buff = crate::spell_effects::tests::spell(id, effect, 100, 100, false);
                s.spells.insert_for_test(buff.clone());
                let mob = s.spell_mob(n).unwrap();
                s.land_spell(n, n, &mob, &buff).await;
            }
            let log = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
            s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
            s.do_special_attack_damage(c, n, sk::KICK, 30, 1, -1, 0)
                .await;
            assert!(
                s.entity.clients[&c].combat.dead,
                "the second counter swing killed it"
            );
            draws[i] = log.lock().unwrap().len();
        }
        assert!(draws[0] > 0);
        assert_eq!(draws[1], draws[0], "and no third counter swing was made");
    }

    /// Technique of Master Wu (SE 283): a monk special attack with the bonus at 100 % gains an extra attack.
    #[tokio::test]
    async fn master_wu_adds_extra_monk_attacks() {
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        give_skill(&mut s, c, sk::FLYING_KICK, 10, 200);
        target(&mut s, c, n);
        s.spells.insert_for_test(crate::spell_effects::tests::spell(
            950, 283, 100, 100, false,
        ));
        crate::bonus_consumers::tests::put(&mut s, c, 0, 950);
        s.op_combat_ability(c, u32::from(n), 100, sk::FLYING_KICK)
            .await;
        let said = s
            .cl(c)
            .unwrap()
            .outbox
            .iter()
            .any(|(_, b)| String::from_utf8_lossy(b).contains("spirit of Master Wu fills you"));
        assert!(said);
    }

    /// `Client::DoManaRegen`: below full mana, sitting or on a horse that stands still (not attacking)
    /// trains Meditate. Before, nothing raised Meditate.
    #[tokio::test]
    async fn meditating_below_full_mana_trains_meditate() {
        const MEDITATE: usize = 31;
        let mut s = server_with_zone(&[0.0; 8]);
        let c = add_client(&mut s, class::WIZARD, 20, NEAR);
        give_skill(&mut s, c, MEDITATE, 5, 100);
        let set = |s: &mut Server, f: &dyn Fn(&mut Client)| f(s.cl(c).unwrap());
        set(&mut s, &|c| (c.max_mana, c.mana) = (500, 100));
        // standing
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 5);
        // sitting at full mana
        set(&mut s, &|c| {
            (c.combat.playeraction, c.mana) = (crate::npc::EA_SITTING, 500)
        });
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 5);
        // sitting below full mana
        set(&mut s, &|c| c.mana = 100);
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 6);
        // on a horse: standing still, then walking, then attacking
        set(&mut s, &|c| {
            (c.combat.playeraction, c.horse_id) = (crate::npc::EA_STANDING, 9)
        });
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 7);
        set(&mut s, &|c| c.delta = [1.0, 0.0, 0.0, 0.0]);
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 7);
        set(&mut s, &|c| {
            (c.delta, c.combat.auto_attack) = ([0.0; 4], true)
        });
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 7);
        // a class without the skill learns nothing
        set(&mut s, &|c| {
            (c.combat.auto_attack, c.combat.playeraction) = (false, crate::npc::EA_SITTING)
        });
        s.cl(c).unwrap().pp.skills[MEDITATE] = 0;
        s.meditate_skill_check(c);
        assert_eq!(skill_of(&s, c, MEDITATE), 0);
    }

    /// `Client::Process`: every off hand tick of a dual wielder tries to raise Dual Wield (`CheckIncreaseSkill(
    /// SkillDualWield, target, -10)`) before the dual wield check. Before, nothing in a fight raised it.
    #[tokio::test]
    async fn an_off_hand_tick_raises_dual_wield() {
        // every roll is 0: the skill up and the checks pass
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, skill::DUAL_WIELD, 100, 200);
        let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.combat.target = Some(n);
        cl.combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        let delay = s.entity.clients[&c]
            .combat
            .timers
            .secondary
            .duration()
            .max(1);
        crate::timer::set_for_test(10_000 + 2 * delay + 2);
        s.client_melee_tick(c).await;
        assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 101);
    }

    /// A melee tick of a client against a new NPC of `npc_hp` hit points: the primary hand is due or not, the off hand is.
    async fn tick_with(s: &mut Server, c: u16, npc_hp: i64, main_due: bool) -> u16 {
        let n = add_npc(s, 50, npc_hp, "", npc_at(2.0, 0.0));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.combat.target = Some(n);
        cl.combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        let cl = s.entity.clients.get_mut(&c).unwrap();
        if !main_due {
            cl.combat.timers.primary.start(1_000_000);
        }
        let delay = cl.combat.timers.secondary.duration().max(1);
        crate::timer::set_for_test(10_000 + 2 * delay + 2);
        s.client_melee_tick(c).await;
        n
    }

    /// An off hand tick of a client with the primary hand not due.
    async fn off_hand_tick_only(s: &mut Server, c: u16) -> u16 {
        tick_with(s, c, 1_000_000, false).await
    }

    /// The Dual Wield raise of an off hand tick is seen by the dual wield check that follows it (`CheckDualWield` reads `GetSkill`,
    /// client_process.cpp:485-486): a roll of 151 against 100 skill + 50 levels passes only with the raised 101. Before, the check
    /// used the mob made before the raise.
    #[tokio::test]
    async fn the_dual_wield_check_of_an_off_hand_tick_uses_the_raised_skill() {
        // the raise's roll (0, a pass), then the dual wield roll of 151
        let mut s = server_with_zone(&[0.0, 151.0]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, skill::DUAL_WIELD, 100, 200);
        let n = off_hand_tick_only(&mut s, c).await;
        assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 101);
        assert!(
            s.entity.npcs[&n].current_hp < 1_000_000,
            "the off hand swung"
        );
    }

    /// `Client::Process` asks `CombatRange` first and says TARGET_TOO_FAR (string 124) whatever the target is (client_process.cpp:430-439):
    /// a target out of reach that `IsAttackAllowed` refuses (an NPC of the NoTarget body type, aggro.cpp:798-811), or a corpse
    /// (`IsAttackAllowed` refuses it later, aggro.cpp:871-878), is still told, and one in reach is not.
    #[tokio::test]
    async fn the_too_far_message_comes_before_the_target_is_checked() {
        // (the target: an NPC of body type NoTarget, a corpse; where it is) -> told
        for (corpse, spot, said) in [
            (false, npc_at(900.0, 0.0), true),
            (false, npc_at(2.0, 0.0), false),
            (true, npc_at(900.0, 0.0), true),
            (true, npc_at(2.0, 0.0), false),
        ] {
            let mut s = server_with_zone(&[0.0; 8]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 1000, "", spot);
            if corpse {
                s.entity.npcs.remove(&n);
                s.entity.corpses.insert(
                    n,
                    crate::death::Corpse {
                        position: spot,
                        spawn: crate::pod::zeroed(),
                        decay: crate::timer::Timer::new(60_000),
                        loot: crate::corpse::CorpseLoot::empty(10, 0),
                        player: None,
                    },
                );
            } else {
                s.entity.npcs.get_mut(&n).unwrap().bodytype = 11;
            }
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.combat.target = Some(n);
            cl.combat.auto_attack = true;
            s.refresh_client_attack_timers(c);
            crate::timer::set_for_test(20_000);
            s.client_melee_tick(c).await;
            let told = s.entity.clients[&c]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
                .any(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()) == 124);
            assert_eq!(told, said, "corpse {corpse} at {spot:?}");
        }
    }

    /// `Client::Process` asks `CombatRange` (TARGET_TOO_FAR) before `Mob::Attack` says DIVINE_AURA_NO_ATK (client_process.cpp:430,
    /// attack.cpp:1589-1592): a player under Divine Aura is told it is too far when out of reach, and told it cannot attack when in reach.
    #[tokio::test]
    async fn under_divine_aura_the_range_is_asked_before_the_aura() {
        let said = |s: &Server, c: u16, id: u32| {
            s.entity.clients[&c]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
                .any(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()) == id)
        };
        for (spot, far) in [(npc_at(900.0, 0.0), true), (npc_at(2.0, 0.0), false)] {
            let mut s = server_with_zone(&[0.0; 8]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 1000, "", spot);
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.pp.gm = 0;
            cl.buffs.divine_aura = true;
            cl.combat.target = Some(n);
            cl.combat.auto_attack = true;
            s.refresh_client_attack_timers(c);
            crate::timer::set_for_test(20_000);
            s.client_melee_tick(c).await;
            assert_eq!(said(&s, c, 124), far, "too far, at {spot:?}");
            assert_eq!(said(&s, c, 12695), !far, "divine aura, at {spot:?}");
        }
    }

    /// `Client::DoAttackRounds` triple attacks in the primary hand only (attack.cpp:6831): a round of the off hand neither rolls nor
    /// raises Triple Attack, and a primary round does.
    #[tokio::test]
    async fn an_off_hand_round_does_not_triple_attack() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, TRIPLE_ATTACK};
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 250, 250);
        give_skill(&mut s, c, TRIPLE_ATTACK, 100, 250);
        let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
        for (hand, raised) in [
            (eq_formulas::combat::SLOT_SECONDARY, 100),
            (SLOT_PRIMARY, 101),
        ] {
            let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
            let against = s.skill_target(n);
            s.client_attack_rounds_hand(c, n, &mut m, &against, hand)
                .await;
            assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), raised, "hand {hand}");
        }
    }

    /// In the tick: the primary round's hit makes the target harm immune (its EVENT_ATTACK script says so), and the off hand block, which
    /// asks `IsAttackAllowed` again (client_process.cpp:475-489), neither tries Dual Wield nor swings; the primary round's own tries went on.
    #[tokio::test]
    async fn the_off_hand_of_a_tick_asks_again_after_the_primary_round() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, DUAL_WIELD, 100, 200);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
        let dir = std::env::temp_dir().join(format!("zz_off_hand_again_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_use_skill(e) e.self:SetEntityVariable('s' .. e.skill_id, 'x') end\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_damage_taken(e) e.self:SetSpecialAbility(35, 1) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.combat.target = Some(n);
        cl.combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        let delay = s.entity.clients[&c]
            .combat
            .timers
            .secondary
            .duration()
            .max(1);
        crate::timer::set_for_test(10_000 + 2 * delay + 2);
        s.client_melee_tick(c).await;
        s.quest_flush().await;
        let used = |s: &Server, skill: usize| {
            s.quest_prox
                .npc_vars
                .contains_key(&(c, format!("s{skill}")))
        };
        assert_eq!(s.entity.npcs[&n].ai.special[35], 1, "the script ran");
        assert!(used(&s, DOUBLE_ATTACK), "the primary round's try");
        assert!(!used(&s, DUAL_WIELD), "no try of the off hand");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The off hand block asks again after the primary rounds, with no message (client_process.cpp:475-489): the target out of reach,
    /// out of sight or no longer attackable ends it; a target that is gone (an NPC the rounds killed) does not.
    #[tokio::test]
    async fn the_off_hand_asks_again_after_the_primary_rounds() {
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        let n = add_npc(&mut s, 50, 1000, "", npc_at(2.0, 0.0));
        assert!(s.melee_target_still_valid(c, n), "in reach");
        // an attacker that is gone has died, and the off hand's roll is still drawn
        let gone = c.wrapping_add(500);
        assert!(s.melee_target_still_valid(gone, n), "a gone attacker");
        // `IsAttackAllowed` has no check of either one's life (aggro.cpp:722-760): an attacker that has died with no corpse (`dead`),
        // or a target that is leaving, still draws the off hand's Dual Wield roll
        s.entity.clients.get_mut(&c).unwrap().combat.dead = true;
        assert!(s.melee_target_still_valid(c, n), "a dead attacker");
        s.entity.clients.get_mut(&c).unwrap().combat.dead = false;
        s.entity.npcs.get_mut(&n).unwrap().p_depop = true;
        assert!(s.melee_target_still_valid(c, n), "a target that is leaving");
        s.entity.npcs.get_mut(&n).unwrap().p_depop = false;
        s.entity.clients.get_mut(&c).unwrap().position[3] = 256.0;
        assert!(!s.melee_target_still_valid(c, n), "facing away");
        s.entity.clients.get_mut(&c).unwrap().position[3] = 0.0;
        s.entity.npcs.get_mut(&n).unwrap().ai.special[35] = 1;
        assert!(!s.melee_target_still_valid(c, n), "HarmFromClientImmunity");
        s.entity.npcs.get_mut(&n).unwrap().ai.special[35] = 0;
        // (beyond the reach, in sight)
        s.entity.npcs.get_mut(&n).unwrap().position = npc_at(40.0, 0.0);
        assert!(!s.melee_target_still_valid(c, n), "out of reach");
        s.entity.npcs.remove(&n);
        assert!(
            s.melee_target_still_valid(c, n),
            "gone: the C++ mob outlives its death"
        );
    }

    /// A PvP melee tick: a monk (both hands due, or the off hand only) against a flagged warrior with `victim_hp` hit points. A script
    /// notes the skills EVENT_USE_SKILL is raised for.
    async fn pvp_tick(victim_hp: i64, main_due: bool) -> (Server, u16, u16) {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
        static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, DUAL_WIELD, 100, 200);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        let victim = add_client(&mut s, class::WARRIOR, 50, npc_at(2.0, 0.0));
        for id in [c, victim] {
            s.entity.clients.get_mut(&id).unwrap().pp.pvp = 1;
        }
        s.entity
            .clients
            .get_mut(&victim)
            .unwrap()
            .set_combat_hp(victim_hp);
        let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zz_pvp_tick_{}_{run}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_use_skill(e) e.self:SetEntityVariable('s' .. e.skill_id, 'x') end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.combat.target = Some(victim);
        cl.combat.auto_attack = true;
        s.refresh_client_attack_timers(c);
        let cl = s.entity.clients.get_mut(&c).unwrap();
        if !main_due {
            cl.combat.timers.primary.start(1_000_000);
        }
        let delay = cl.combat.timers.secondary.duration().max(1);
        crate::timer::set_for_test(10_000 + 2 * delay + 2);
        s.client_melee_tick(c).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        (s, c, victim)
    }

    /// Whether EVENT_USE_SKILL was raised for `skill` in a [`pvp_tick`].
    fn used_skill(s: &Server, c: u16, skill: usize) -> bool {
        s.quest_prox
            .npc_vars
            .contains_key(&(c, format!("s{skill}")))
    }

    /// The primary round of a tick kills a player: the off hand block does not run (`GetHP() > -10`, client_process.cpp:484; a dead player
    /// sits at -500), so the Dual Wield try, EVENT_USE_SKILL of skill 22 and all, never happens. The Double Attack try of the round
    /// itself still raises its event (the swing is over by the time it is tried, client.cpp:3047-3077).
    #[tokio::test]
    async fn the_off_hand_does_not_try_for_a_player_the_main_hand_killed() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
        let (s, c, victim) = pvp_tick(1, true).await;
        // (dead at -500, and the test makes no corpse: the victim keeps its id)
        assert!(
            s.entity
                .clients
                .get(&victim)
                .is_some_and(|v| v.combat.dead && v.combat_hp() <= -10),
            "the main hand killed the player"
        );
        assert!(used_skill(&s, c, DOUBLE_ATTACK), "the round's try");
        assert!(!used_skill(&s, c, DUAL_WIELD), "no try of the off hand");
        assert_eq!(skill_of(&s, c, DUAL_WIELD), 100);
    }

    /// `Mob::HasDied` is `GetHP() <= -GetDelayDeath()` (attack.cpp:5724-5733): 11 and the Delay Death bonuses for a player, 0 for an NPC;
    /// what `IsAttackAllowed` asks of the target is that it is no corpse and no `dead` client, whatever its hit points.
    #[tokio::test]
    async fn a_player_has_died_at_minus_delay_death_and_is_attackable_until_dead() {
        let mut s = server_with_zone(&[0.0]);
        let p = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let hp = |s: &mut Server, hp: i64| s.entity.clients.get_mut(&p).unwrap().set_combat_hp(hp);
        for (at, died) in [(0, false), (-10, false), (-11, true), (-500, true)] {
            hp(&mut s, at);
            assert_eq!(s.has_died(p), died, "at {at}");
            assert!(s.attackable_target(p), "attackable at {at}");
        }
        // a Delay Death AA of 10 keeps it alive down to -20
        s.entity.clients.get_mut(&p).unwrap().aa.bonuses.delay_death = 10;
        hp(&mut s, -20);
        assert!(!s.has_died(p));
        hp(&mut s, -21);
        assert!(s.has_died(p));
        // dead is dead; the one that has `dead` set cannot be attacked
        hp(&mut s, 100);
        s.entity.clients.get_mut(&p).unwrap().combat.dead = true;
        assert!(s.has_died(p) && !s.attackable_target(p));
        // an NPC's delay is 0, and one that is gone has died
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        assert!(!s.has_died(n) && s.attackable_target(n) && !s.corpse_or_gone(n));
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 0;
        // (`IsAttackAllowed` has no hit point check: an NPC at 0 is attackable, and has died)
        assert!(s.has_died(n) && s.attackable_target(n));
        s.entity.npcs.remove(&n);
        assert!(s.has_died(n) && s.corpse_or_gone(n) && !s.attackable_target(n));
    }

    /// A player a delayed death keeps at -5 is alive for the melee tick: the primary round and the off hand both try (`GetHP() > -10`,
    /// client_process.cpp:439, :484), and one at -9 is hit by the main hand; the off hand alone raises its Dual Wield try.
    #[tokio::test]
    async fn a_player_at_minus_5_takes_both_hands() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
        let (s, c, _) = pvp_tick(-5, false).await;
        assert!(used_skill(&s, c, DUAL_WIELD), "the off hand alone, at -5");
        let (s, c, victim) = pvp_tick(-9, true).await;
        assert!(used_skill(&s, c, DOUBLE_ATTACK), "the primary round, at -9");
        assert!(
            s.entity
                .clients
                .get(&victim)
                .is_some_and(|v| v.combat_hp() < -9),
            "and it was hit"
        );
    }

    /// A player at -10 is no target of either hand.
    #[tokio::test]
    async fn a_player_at_minus_10_takes_no_swing_from_either_hand() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD};
        let (s, c, victim) = pvp_tick(-10, true).await;
        assert!(!used_skill(&s, c, DOUBLE_ATTACK), "primary");
        assert!(!used_skill(&s, c, DUAL_WIELD), "off hand");
        assert_eq!(s.entity.clients[&victim].combat_hp(), -10, "untouched");
    }

    /// The off hand gate of a player seen at the start of the tick: gone from the client list (its corpse has the id, the way a death
    /// leaves it) is dead, as is a player at -10 or less; what is not a player passes.
    #[tokio::test]
    async fn the_off_hand_gate_reads_the_player_that_is_left() {
        let mut s = server_with_zone(&[0.0]);
        let victim = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let seen = s.skill_target(victim);
        let npc = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        let seen_npc = s.skill_target(npc);
        s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(-5);
        assert!(s.off_hand_target_alive(&seen, victim), "at -5");
        s.entity
            .clients
            .get_mut(&victim)
            .unwrap()
            .set_combat_hp(-10);
        assert!(!s.off_hand_target_alive(&seen, victim), "at -10");
        s.entity.clients.remove(&victim);
        s.entity.corpses.insert(
            victim,
            crate::death::Corpse {
                position: [0.0; 4],
                spawn: crate::pod::zeroed(),
                decay: crate::timer::Timer::new(60_000),
                loot: crate::corpse::CorpseLoot::empty(10, 0),
                player: None,
            },
        );
        assert!(
            !s.off_hand_target_alive(&seen, victim),
            "its corpse has the id"
        );
        assert!(s.off_hand_target_alive(&seen_npc, npc), "an NPC passes");
    }

    /// The primary round takes a player as its target only above -10 (client_process.cpp:439): a delayed death (-9 to -1 still lives)
    /// is a target, one at -10 or less is not, nor a dead one.
    #[tokio::test]
    async fn a_player_at_minus_10_is_no_target_of_the_primary_round() {
        let mut s = server_with_zone(&[0.0]);
        let victim = add_client(&mut s, class::WARRIOR, 50, NEAR);
        for (hp, ok) in [(-1, true), (-9, true), (-10, false), (-500, false)] {
            s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(hp);
            assert_eq!(
                Server::client_target_ok(&s.entity.clients[&victim]),
                ok,
                "at {hp}"
            );
        }
        s.entity.clients.get_mut(&victim).unwrap().set_combat_hp(5);
        s.entity.clients.get_mut(&victim).unwrap().combat.dead = true;
        assert!(
            !Server::client_target_ok(&s.entity.clients[&victim]),
            "dead"
        );
    }

    /// The tick goes on after the main hand killed the NPC (client_process.cpp:441-489: the C++ mob outlives its death): the Dual Wield
    /// try of the off hand and the Triple Attack try of the main hand's round still see it.
    #[tokio::test]
    async fn the_off_hand_and_the_triple_attack_still_try_to_raise_after_a_kill() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, DUAL_WIELD, TRIPLE_ATTACK};
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, DUAL_WIELD, 100, 200);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        give_skill(&mut s, c, TRIPLE_ATTACK, 100, 250);
        let n = tick_with(&mut s, c, 1, true).await;
        assert!(!s.entity.npcs.contains_key(&n), "the main hand killed it");
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101);
        assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 101, "triple attack");
        assert_eq!(skill_of(&s, c, DUAL_WIELD), 101, "dual wield");
    }

    /// `TryDoubleMeleeRoundEffect` (SE 471) gives a second `DoAttackRounds` whether or not the first killed the target
    /// (client_process.cpp:447-448): its Double Attack try is made against the dead NPC. Before, the round was skipped.
    #[tokio::test]
    async fn the_second_round_of_se_471_comes_after_a_kill_too() {
        use eq_formulas::mob::skill::DOUBLE_ATTACK;
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .aa
            .bonuses
            .more
            .double_melee_round = [100, 0];
        let n = tick_with(&mut s, c, 1, true).await;
        assert!(!s.entity.npcs.contains_key(&n), "the first round killed it");
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 102, "two rounds tried");
    }

    /// A combat proc of the main hand that kills the target does not end the tick (client_process.cpp:441-444: `DoAttackRounds`
    /// goes on with the target that is dead): the rounds' skill-up tries are made against it. Before, the tick returned.
    #[tokio::test]
    async fn a_proc_that_kills_the_target_does_not_end_the_tick() {
        use eq_formulas::mob::skill::DOUBLE_ATTACK;
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        // a nuke (SE_CurrentHPOnce)
        let mut nuke = crate::spell_data::SpellData::from_row(
            eq_db_repos::tables::spells_new::SpellsNew::default(),
            31_900,
        );
        nuke.formula.effect_id = [254; 12];
        nuke.formula.effect_id[0] = 79;
        nuke.formula.formula[0] = 100;
        nuke.formula.base_value[0] = -400;
        nuke.formula.target_type = 5;
        nuke.formula.detrimental = true;
        nuke.formula.classes = [255; 16];
        s.spells.insert_for_test(nuke);
        give_item(&mut s, c, SLOT_PRIMARY as i16, 1, |d| {
            d.ItemType = 0;
            d.Delay = 20;
            d.Proc.Effect = 31_900;
            d.Proc.Type = 0; // a combat proc
        });
        let n = tick_with(&mut s, c, 1, true).await;
        assert!(!s.entity.npcs.contains_key(&n), "dead");
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101);
    }

    /// The off hand's round tries to raise Double Attack at 150 skill (attack.cpp:6783-6790) in a tick, as the main hand's does.
    #[tokio::test]
    async fn an_off_hand_tick_raises_double_attack_at_150() {
        let mut s = server_with_zone(&[0.0; 32]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, skill::DUAL_WIELD, 100, 200);
        give_skill(&mut s, c, skill::DOUBLE_ATTACK, 150, 250);
        off_hand_tick_only(&mut s, c).await;
        assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 101);
        assert_eq!(skill_of(&s, c, skill::DOUBLE_ATTACK), 151);
    }

    /// The rolls of a round still see the NPC the main hand's swing killed (the C++ mob outlives its death for the rest of the
    /// round, client.cpp:3038-3090): the Double Attack raise is tried against it. Before, it was lost with the NPC.
    #[tokio::test]
    async fn the_rounds_after_a_kill_still_try_to_raise_double_attack() {
        use eq_formulas::mob::skill::DOUBLE_ATTACK;
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        let n = add_npc(&mut s, 50, 1, "", npc_at(2.0, 0.0));
        target(&mut s, c, n);
        let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
        let against = s.skill_target(n);
        s.client_attack_rounds(c, n, &mut m, &against).await;
        assert!(!s.entity.npcs.contains_key(&n), "the swing killed it");
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101);
    }

    /// `Mob::CanThisClassDualWield` is `Client::HasSkill(DualWield)`: a skill value above 0 (client.cpp:3171). A monk
    /// whose class has the cap but who has not trained it (found by the melee differential scenarios: the Rust zone
    /// raised the skill from 0 to 1 and could swing the off hand) neither tries to raise it nor swings.
    #[tokio::test]
    async fn an_untrained_dual_wield_is_not_had_whatever_the_class_cap() {
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::MONK, 50, NEAR);
        give_skill(&mut s, c, skill::DUAL_WIELD, 0, 200);
        let n = add_npc(&mut s, 50, 1_000_000, "", npc_at(2.0, 0.0));
        let cl = s.entity.clients.get_mut(&c).unwrap();
        cl.combat.target = Some(n);
        cl.combat.auto_attack = true;
        assert!(!crate::combat::can_dual_wield(
            &s.entity.clients[&c],
            &s.combat_data,
            &s.rules
        ));
        s.refresh_client_attack_timers(c);
        crate::timer::set_for_test(20_000);
        s.client_melee_tick(c).await;
        assert_eq!(skill_of(&s, c, skill::DUAL_WIELD), 0);
    }

    /// `Client::CheckIncreaseSkill`: "no skillups while charmed" (`IsAIControlled`). Before, a charmed client's
    /// skills went up.
    #[tokio::test]
    async fn a_charmed_client_gets_no_skill_ups() {
        let mut s = server_with_zone(&[0.0]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, sk::KICK, 100, 150);
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        s.entity.clients.get_mut(&c).unwrap().charmed_by = Some(n);
        assert!(!s.check_increase_skill(c, sk::KICK, Some(n), 10));
        assert_eq!(skill_of(&s, c, sk::KICK), 100);
    }

    /// `Client::DoAttackRounds` tries to raise Double Attack against the target (-10) before it rolls the double attack, and Triple
    /// Attack before the triple one unless `Combat:ClassicTripleAttack` (attack.cpp:6789 and 6831); the off hand does so only with
    /// 150 skill or a GiveDoubleAttack bonus. Before, the rounds never raised either skill.
    #[tokio::test]
    async fn the_attack_rounds_raise_double_and_triple_attack() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, TRIPLE_ATTACK};
        let mut s = server_with_zone(&[0.0; 16]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        give_skill(&mut s, c, TRIPLE_ATTACK, 100, 250);
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        let mob =
            |s: &Server| crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
        // the main hand
        let mut m = mob(&s);
        s.client_double_attack_round(c, &s.skill_target(n), &mut m, false);
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101, "main hand");
        // the off hand: below 150 and without a bonus the class cannot double attack there: nothing is tried
        s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 101, "off hand, 101 skill");
        // with a GiveDoubleAttack bonus it can
        let mut m = mob(&s);
        m.itembonuses.give_double_attack = 5;
        s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
        assert_eq!(
            skill_of(&s, c, DOUBLE_ATTACK),
            102,
            "off hand, with the bonus"
        );
        // or with 150 skill
        give_skill(&mut s, c, DOUBLE_ATTACK, 150, 250);
        let mut m = mob(&s);
        s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 151, "off hand, 150 skill");
        // triple attack by skill raises, the classic rule (a level 60 warrior has it) does not
        s.client_triple_attack_round(c, &s.skill_target(n), &mut m);
        assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 101, "triple attack");
        s.rules.set("Combat:ClassicTripleAttack", "true");
        s.entity.clients.get_mut(&c).unwrap().level = 60;
        let mut m = mob(&s);
        s.client_triple_attack_round(c, &s.skill_target(n), &mut m);
        assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 101, "classic triple attack");
    }

    /// `CheckDoubleAttack` and `CheckTripleAttack` read `GetSkill` right after `CheckIncreaseSkill` raised it (attack.cpp:3927, 6831-6834),
    /// and the off hand's 150 skill gate (:6783) sees a main hand raise of the same tick: the rolls and the gate use the new value.
    /// Before, the rounds kept the mob made before the raise.
    #[tokio::test]
    async fn the_rolls_after_a_skill_up_use_the_new_skill() {
        use eq_formulas::mob::skill::{DOUBLE_ATTACK, TRIPLE_ATTACK};
        let mut s = server_with_zone(&[0.0; 16]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 149, 250);
        give_skill(&mut s, c, TRIPLE_ATTACK, 99, 250);
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
        // the main hand raises 149 to 150: the mob the rounds hold has it
        s.client_double_attack_round(c, &s.skill_target(n), &mut m, false);
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 150);
        assert_eq!(m.skill[DOUBLE_ATTACK], 150, "the mob after the raise");
        // so the off hand's gate (above 149) is open in the same tick, and raises it again
        s.client_double_attack_round(c, &s.skill_target(n), &mut m, true);
        assert_eq!(skill_of(&s, c, DOUBLE_ATTACK), 151, "the off hand");
        s.client_triple_attack_round(c, &s.skill_target(n), &mut m);
        assert_eq!(skill_of(&s, c, TRIPLE_ATTACK), 100);
        assert_eq!(m.skill[TRIPLE_ATTACK], 100);
        // the classic rule: no raise for a warrior under 60, nor for a class that is not on its list
        s.rules.set("Combat:ClassicTripleAttack", "true");
        for (class_, level) in [(class::WARRIOR, 59), (class::ROGUE, 60)] {
            let r = add_client(&mut s, class_, level, NEAR);
            give_skill(&mut s, r, TRIPLE_ATTACK, 50, 250);
            let mut m = crate::combat::client_mob(&s.entity.clients[&r], &s.combat_data, &s.rules);
            assert!(
                !s.client_triple_attack_round(r, &s.skill_target(n), &mut m),
                "{class_} at {level}"
            );
            assert_eq!(skill_of(&s, r, TRIPLE_ATTACK), 50, "{class_} at {level}");
        }
    }

    /// The attack rounds themselves call the double attack helper: one pass of `client_attack_rounds` raises Double Attack.
    #[tokio::test]
    async fn a_pass_of_the_attack_rounds_tries_to_raise_double_attack() {
        use eq_formulas::mob::skill::DOUBLE_ATTACK;
        let mut s = server_with_zone(&[0.0; 64]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, DOUBLE_ATTACK, 100, 250);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        target(&mut s, c, n);
        let mut m = crate::combat::client_mob(&s.entity.clients[&c], &s.combat_data, &s.rules);
        let against = s.skill_target(n);
        s.client_attack_rounds(c, n, &mut m, &against).await;
        assert!(skill_of(&s, c, DOUBLE_ATTACK) >= 101, "the pass raised it");
    }

    /// A target seen before a swing is read live while it lives (client.cpp:3067-3076, after EVENT_USE_SKILL): an ability set since
    /// is honoured, and the snapshot only stands in once the NPC is gone.
    #[tokio::test]
    async fn a_target_seen_earlier_is_read_as_it_is_when_the_roll_comes() {
        let mut s = server_with_zone(&[0.0; 4]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, sk::KICK, 100, 150);
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        let seen = s.skill_target(n);
        s.entity.npcs.get_mut(&n).unwrap().ai.special[spec::AGGRO_IMMUNITY] = 1;
        assert!(!s.check_increase_skill_target(c, sk::KICK, &seen, 10));
        assert_eq!(skill_of(&s, c, sk::KICK), 100, "aggro immune now");
        s.entity.npcs.remove(&n);
        assert!(s.check_increase_skill_target(c, sk::KICK, &seen, 10));
        assert_eq!(skill_of(&s, c, sk::KICK), 101, "the snapshot of the dead");
    }

    #[tokio::test]
    async fn skill_ups_need_room_below_the_cap_and_a_target_that_is_not_gray() {
        let mut s = server_with_zone(&[0.0, 0.0, 0.0]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, sk::KICK, 100, 100);
        let n = add_npc(&mut s, 50, 100, "", npc_at(2.0, 0.0));
        // at the cap: no
        assert!(!s.check_increase_skill(c, sk::KICK, Some(n), 10));
        give_skill(&mut s, c, sk::KICK, 100, 150);
        assert!(s.check_increase_skill(c, sk::KICK, Some(n), 10));
        assert_eq!(skill_of(&s, c, sk::KICK), 101);
        // a level 1 target is gray to level 50
        let gray = add_npc(&mut s, 1, 100, "", npc_at(5.0, 0.0));
        assert!(!s.check_increase_skill(c, sk::KICK, Some(gray), 10));
        // an aggro immune NPC never skills anyone up
        let imm = add_npc(&mut s, 50, 100, "24,1", npc_at(6.0, 0.0));
        assert!(!s.check_increase_skill(c, sk::KICK, Some(imm), 10));
        // a failed roll: the scripted real is above the chance
        let mut s = server_with_zone(&[99.0]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        give_skill(&mut s, c, sk::KICK, 100, 150);
        assert!(!s.check_increase_skill(c, sk::KICK, None, 10));
        assert_eq!(skill_of(&s, c, sk::KICK), 100);
    }

    #[tokio::test]
    async fn a_rogue_backstabs_from_behind_with_a_piercer_and_swings_normally_from_the_front() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::ROGUE, 50, NEAR);
        give_skill(&mut s, c, sk::BACKSTAB, 100, 200);
        give_item(&mut s, c, invslot::slotPrimary, 1, |d| {
            d.ItemType = ITEM_1H_PIERCING;
            d.Damage = 10;
            d.BackstabDmg = 20;
            d.Delay = 20;
        });
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        // the heading that puts the rogue behind the NPC
        let from = Body::from(&s.entity.clients[&c]);
        let behind_heading = [0.0f32, 256.0]
            .into_iter()
            .find(|&h| {
                let mut to = Body::from(&s.entity.npcs[&n]);
                to.pos[3] = h;
                behind(from, to)
            })
            .expect("one of the two headings is behind");
        s.entity.npcs.get_mut(&n).unwrap().position[3] = behind_heading;
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the backstab")
                .r#type,
            8
        );
        assert!(
            s.entity
                .clients
                .get_mut(&c)
                .unwrap()
                .combat
                .ability
                .active()
        );
        // from the front there is only an ordinary swing (the piercer's weapon skill)
        s.entity.npcs.get_mut(&n).unwrap().position[3] =
            if behind_heading == 0.0 { 256.0 } else { 0.0 };
        clear(&mut s, c);
        crate::timer::set_for_test(20_000);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the swing")
                .r#type,
            36
        );
        // Seized Opportunity (SE 252, 100 percent) turns the frontal swing into a backstab
        {
            use crate::buffs::Buff;
            use eq_db_repos::tables::character_buffs::CharacterBuffs;
            let sp = crate::spell_effects::tests::spell(252, 252, 100, 100, false);
            s.spells.insert_for_test(sp);
            let row = CharacterBuffs {
                spell_id: 252,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            };
            let b = s.buffs_mut(c).unwrap();
            b.slots.resize_with(4, || None);
            b.slots[0] = Some(Buff { row, caster: 0 });
        }
        clear(&mut s, c);
        crate::timer::set_for_test(40_000);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the frontal backstab")
                .r#type,
            8
        );
        // without a piercer: the message and nothing else
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .delete_item(invslot::slotPrimary, 0);
        clear(&mut s, c);
        crate::timer::set_for_test(60_000);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        assert!(damage_packets(&mut s, c).is_empty());
        assert!(has_op(&s, c, OP_SimpleMessage));
    }

    #[tokio::test]
    async fn a_chaotic_stab_backstabs_from_the_front_for_the_minimum_and_clears_its_flag() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::ROGUE, 60, NEAR);
        give_skill(&mut s, c, sk::BACKSTAB, 100, 200);
        give_item(&mut s, c, invslot::slotPrimary, 1, |d| {
            d.ItemType = ITEM_1H_PIERCING;
            d.Damage = 1;
            d.Delay = 20;
        });
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        // face the rogue's back to the front: the heading that is NOT behind
        let from = Body::from(&s.entity.clients[&c]);
        let front = [0.0f32, 256.0]
            .into_iter()
            .find(|&h| {
                let mut to = Body::from(&s.entity.npcs[&n]);
                to.pos[3] = h;
                !behind(from, to)
            })
            .expect("one of the two headings is in front");
        s.entity.npcs.get_mut(&n).unwrap().position[3] = front;
        target(&mut s, c, n);
        // SE 253 (FrontalBackstabMinDmg)
        let sp = crate::spell_effects::tests::spell(253, 253, 1, 0, false);
        s.spells.insert_for_test(sp);
        let row = CharacterBuffs {
            spell_id: 253,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
        s.recalculate_buffs(c);
        s.op_combat_ability(c, u32::from(n), 100, sk::BACKSTAB)
            .await;
        let hit = damage_packets(&mut s, c)
            .into_iter()
            .find(|h| h.source == c)
            .expect("the chaotic stab");
        assert_eq!(hit.r#type, 8);
        // level 60+: the minimum is level * 2
        let dmg = { hit.damage };
        assert!(dmg >= 120, "{dmg}");
        assert!(!s.chaotic_stab);
    }

    #[tokio::test]
    async fn a_bash_stuns_unless_it_misses_the_roll_or_the_target_resists_or_is_immune() {
        let stunned =
            |s: &mut Server, n: u16| s.entity.npcs.get_mut(&n).unwrap().combat.stun.active();
        let scripts: [(&[f64], bool); 4] = [
            (&[99.0, 1.0, 0.0], true),  // roll over 98, frontal resist 0, stun resist 0
            (&[0.0], false),            // roll 0 (not over 55)
            (&[99.0, 1.0, 0.0], false), // StunResist 100 below
            (&[99.0, 1.0, 0.0], false), // StunImmunity below
        ];
        for (i, (vals, want)) in scripts.into_iter().enumerate() {
            let mut s = server_with_zone(vals);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let special = if i == 3 { "15,1" } else { "" };
            let n = add_npc(&mut s, 50, 100_000, special, npc_at(2.0, 0.0));
            if i == 2 {
                s.entity
                    .npcs
                    .get_mut(&n)
                    .unwrap()
                    .mob
                    .buffs
                    .stats
                    .more
                    .stun_resist = 100;
            }
            s.common_damage_bash_stun(c, n, sk::BASH);
            assert_eq!(stunned(&mut s, n), want, "case {i}");
        }
        // StunBashChance 10 lowers the bar from 55 to 45: a roll of 50 stuns
        let mut s = server_with_zone(&[50.0, 1.0, 0.0]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .mob
            .buffs
            .stats
            .more
            .stun_bash_chance = 10;
        s.common_damage_bash_stun(c, n, sk::BASH);
        assert!(stunned(&mut s, n));
        // a kick stuns only from a warrior of PCKickStunLevel (56)
        let mut s = server_with_zone(&[99.0, 1.0, 0.0]);
        let c = add_client(&mut s, class::WARRIOR, 55, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        s.common_damage_bash_stun(c, n, sk::KICK);
        assert!(!stunned(&mut s, n));
        s.entity.clients.get_mut(&c).unwrap().level = 56;
        s.zone.as_mut().unwrap().spawns.random =
            Box::new(crate::random::Scripted::new(&[99.0, 1.0, 0.0]));
        s.common_damage_bash_stun(c, n, sk::KICK);
        assert!(stunned(&mut s, n));
    }

    #[tokio::test]
    async fn immune_fleeing_stops_a_flee_and_sanctuary_fades_on_a_detrimental_cast() {
        // AlwaysFlee 36, FleePercent 100: flees once hurt, unless SPA 342 is on it
        for immune in [false, true] {
            let mut s = server_with_zone(&[]);
            let n = add_npc(&mut s, 50, 100, "36,1^37,100", npc_at(2.0, 0.0));
            let npc = s.entity.npcs.get_mut(&n).unwrap();
            npc.current_hp = 50;
            npc.mob.buffs.stats.more.immune_to_flee = immune;
            s.check_flee(n);
            assert_eq!(s.entity.npcs[&n].ai.flee_mode, !immune, "immune {immune}");
        }
    }

    #[tokio::test]
    async fn taunt_moves_the_taunter_to_the_top_of_the_hate_list() {
        let mut s = server_with_zone(&[]);
        let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let other = add_client(&mut s, class::WARRIOR, 50, [1.0, 0.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        hate(&mut s, n, other, 500);
        hate(&mut s, n, tank, 10);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(other);
        give_skill(&mut s, tank, sk::TAUNT, 100, 200);
        target(&mut s, tank, n);
        // the scripted roll draws the lowest value, so the 50 % modern taunt lands
        s.handle_taunt(tank, &u32::from(n).to_le_bytes()).await;
        assert_eq!(s.entity.npcs[&n].combat.hate.target(), Some(tank));
        // (500 - 10) + 0 + TauntOverAggro 0 + 1 on top of the 10 it had
        assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(tank), 10 + 491);
        // the timer blocks the next one
        clear(&mut s, tank);
        s.handle_taunt(tank, &u32::from(n).to_le_bytes()).await;
        assert!(has_op(&s, tank, OP_SpecialMesg));
        // taunt immune NPCs cannot be taunted
        let imm = add_npc(&mut s, 50, 100, "28,1", npc_at(2.5, 0.0));
        hate(&mut s, imm, other, 500);
        s.taunt(tank, imm, true, 0, false, 0).await;
        assert_eq!(s.entity.npcs[&imm].combat.hate.target(), Some(other));
    }

    /// `IsAttackAllowed`: "can't damage own pet" is `GetOwner()` of any kind, an NPC's pet included (aggro.cpp:763-770).
    #[tokio::test]
    async fn an_npc_cannot_attack_its_own_pet_nor_the_pet_its_owner() {
        let mut s = server_with_zone(&[]);
        let owner = add_npc(&mut s, 50, 100_000, "", NEAR);
        let mut pet = Npc::new(Arc::new(NpcType::default()), 0, [1.0, 1.0, 3.0, 0.0], None);
        pet.max_hp = 100;
        pet.current_hp = 100;
        pet.pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let pet = s.add_npc(pet);
        assert!(!s.attack_allowed(owner, pet));
        assert!(!s.attack_allowed(pet, owner));
        let stranger = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 2.0));
        assert!(s.attack_allowed(stranger, pet), "a stranger's NPC may");
        // a swarm pet has only the swarm owner (`GetOwner` falls back to it)
        let mut swarm = Npc::new(Arc::new(NpcType::default()), 0, [1.0, 1.0, 3.0, 0.0], None);
        swarm.max_hp = 100;
        swarm.current_hp = 100;
        swarm.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        let swarm = s.add_npc(swarm);
        assert!(!s.attack_allowed(owner, swarm));
        assert!(!s.attack_allowed(swarm, owner));
        assert!(s.attack_allowed(stranger, swarm));
    }

    /// `Mob::Taunt` returns at once for a taunter under Divine Aura and for a charmed NPC (special_attacks.cpp:2240).
    #[tokio::test]
    async fn a_divine_aura_taunter_and_a_charmed_npc_taunt_nothing() {
        for (aura, charmed, taunts) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let mut s = server_with_zone(&[]);
            let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let other = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
            hate(&mut s, n, other, 500);
            let taunter = if charmed {
                let mut c = Npc::new(Arc::new(Default::default()), 0, [2.0, 0.0, 0.0, 0.0], None);
                c.level = 50;
                c.pet = Some(crate::pets::PetState::new(
                    tank,
                    b"Tank".to_vec(),
                    crate::pets::pet_type::CHARMED,
                    0,
                    0,
                ));
                s.add_npc(c)
            } else {
                tank
            };
            if aura {
                s.entity.clients.get_mut(&tank).unwrap().buffs.divine_aura = true;
            }
            s.taunt(taunter, n, true, 0, true, 0).await;
            assert_eq!(
                s.entity.npcs[&n].combat.hate.contains(taunter),
                taunts,
                "aura {aura} charmed {charmed}"
            );
        }
    }

    /// A taunted NPC of a race that speaks answers SUCCESSFUL_TAUNT (1095, the GENERIC_STRINGID_SAY argument) to the
    /// clients near
    /// (`NPC::CanTalk`); one that does not (race 0) stays quiet. Before, no NPC said anything.
    #[tokio::test]
    async fn a_taunted_npc_that_can_talk_answers() {
        let mut s = server_with_zone(&[]);
        let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let said = |s: &mut Server| {
            let c = s.entity.clients.get_mut(&tank).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(op, d)| {
                    *op == OP_FormattedMessage && d.windows(5).any(|w| w == b"1095\0")
                })
                .count();
            c.outbox.clear();
            n
        };
        for (race, want) in [(1u16, 1), (0, 0)] {
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
            s.entity.npcs.get_mut(&n).unwrap().race = race;
            said(&mut s);
            s.taunt(tank, n, true, 0, false, 0).await;
            assert_eq!(said(&mut s), want, "race {race}");
        }
    }

    // ---- ranged ---------------------------------------------------------------------------

    fn archer(s: &mut Server) -> u16 {
        let c = add_client(s, class::RANGER, 50, NEAR);
        give_skill(s, c, sk::ARCHERY, 100, 200);
        give_item(s, c, invslot::slotRange, 1, |d| {
            d.ItemType = ITEM_BOW;
            d.Range = 100;
            d.Delay = 30;
            d.Damage = 20;
        });
        give_item(s, c, invslot::slotAmmo, 20, |d| {
            d.ItemType = ITEM_ARROW;
            d.Range = 100;
            d.Damage = 8;
        });
        c
    }

    /// `Client::Process`: `ranged_timer.Start()` after every look at the auto fire, the shot or not. A bow without arrows said
    /// "you have no ammo" once per shot delay (C++: 24 times in 30 s); before, it said it on every tick (938 times).
    #[tokio::test]
    async fn auto_fire_without_ammo_complains_once_per_shot_delay() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::RANGER, 50, NEAR);
        give_skill(&mut s, c, sk::ARCHERY, 100, 200);
        give_item(&mut s, c, invslot::slotRange, 1, |d| {
            d.ItemType = ITEM_BOW;
            d.Range = 100;
            d.Delay = 30;
            d.Damage = 20;
        });
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.entity.clients.get_mut(&c).unwrap().combat.auto_fire = true;
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        for _ in 0..5 {
            s.auto_fire_tick(c).await;
        }
        let said = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(_, d)| d.windows(8).any(|w| w == b"no ammo!"))
            .count();
        assert_eq!(said, 1, "one complaint, then the ranged timer runs");
    }

    #[tokio::test]
    async fn archery_shoots_in_range_consumes_an_arrow_and_obeys_the_ranged_timer() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        // Mob::SendItemAnimation: the arrow's picture flies with the hit
        let (_, b) = s.entity.clients[&c]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_SomeItemPacketMaybe)
            .expect("the arrow animation");
        let p: eq_rof2::structs::emu::Arrow_Struct = eq_rof2::pod::read(b).unwrap();
        assert_eq!(
            ({ p.skill }, { p.item_type }),
            (7, 27),
            "Archery on the wire"
        );
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the arrow")
                .r#type,
            7
        );
        assert!(s.entity.npcs[&n].combat.hate.contains(c));
        assert_eq!(
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotAmmo)
                .unwrap()
                .charges,
            19
        );
        // the shot delay (30 * 100 ms) blocks the next
        clear(&mut s, c);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(damage_packets(&mut s, c).is_empty());
        crate::timer::set_for_test(10_000 + 3_100);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(!damage_packets(&mut s, c).is_empty());
        assert_eq!(
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotAmmo)
                .unwrap()
                .charges,
            18
        );
    }

    /// `Client::RangedAttack` returns for a feared player, one under Divine Aura (a GM may shoot) and one feigning death
    /// (special_attacks.cpp:975-985): no arrow flies and none is used.
    #[tokio::test]
    async fn a_feared_or_divine_aura_archer_does_not_shoot() {
        // (feared, divine aura, gm, feigned, lies, shoots); lies: special_attacks.cpp:982, GetAppearance() == eaDead
        for (feared, aura, gm, feigned, lies, shoots) in [
            (false, false, false, false, false, true),
            (true, false, false, false, false, false),
            (false, true, false, false, false, false),
            (false, true, true, false, false, true),
            (false, false, false, true, false, false),
            (false, false, false, false, true, false),
        ] {
            let mut s = server_with_zone(&[]);
            let c = archer(&mut s);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
            target(&mut s, c, n);
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.buffs.feared = feared;
            cl.buffs.divine_aura = aura;
            cl.pp.gm = u8::from(gm);
            cl.combat.feigned = feigned;
            if lies {
                cl.combat.appearance = crate::npc::EA_DEAD;
            }
            // (the auto fire reaches it with no earlier fear test: client_process.cpp:363)
            s.ranged_volley(c, n).await;
            assert_eq!(
                !damage_packets(&mut s, c).is_empty(),
                shoots,
                "feared {feared} aura {aura} gm {gm} feigned {feigned} lies {lies}"
            );
        }
    }

    /// `Client::ThrowingAttack` lets a bard throw in the middle of a cast (`IsCasting() && GetClass() != Bard`), while a bard's arrow
    /// and another class's throw are stopped by the cast (special_attacks.cpp:975-985, 1599-1605).
    #[tokio::test]
    async fn only_a_bard_throws_while_casting() {
        // (class, throws a thrown item, shoots)
        for (bard, thrown, shoots) in [
            (true, true, true),
            (false, true, false),
            (true, false, false),
        ] {
            let mut s = server_with_zone(&[]);
            s.rules.set("Combat:ProjectileDmgOnImpact", "false");
            let c = add_client(
                &mut s,
                if bard { class::BARD } else { class::RANGER },
                50,
                NEAR,
            );
            if thrown {
                give_skill(&mut s, c, sk::THROWING, 100, 200);
                give_item(&mut s, c, invslot::slotRange, 20, |d| {
                    d.ItemType = ITEM_SMALL_THROWING;
                    d.Range = 100;
                    d.Delay = 30;
                    d.Damage = 20;
                });
            } else {
                give_skill(&mut s, c, sk::ARCHERY, 100, 200);
                give_item(&mut s, c, invslot::slotRange, 1, |d| {
                    d.ItemType = ITEM_BOW;
                    d.Range = 100;
                    d.Delay = 30;
                    d.Damage = 20;
                });
                give_item(&mut s, c, invslot::slotAmmo, 20, |d| {
                    d.ItemType = ITEM_ARROW;
                    d.Range = 100;
                    d.Damage = 8;
                });
            }
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
            target(&mut s, c, n);
            s.entity.clients.get_mut(&c).unwrap().casting.active = Some(crate::spells::Cast::npc(
                std::sync::Arc::new(crate::spell_effects::tests::spell(5301, 193, 1, 0, true)),
                n,
                3000,
                0,
                0,
            ));
            if thrown {
                s.throwing_volley(c, n).await;
            } else {
                s.ranged_volley(c, n).await;
            }
            assert_eq!(
                !damage_packets(&mut s, c).is_empty(),
                shoots,
                "bard {bard} thrown {thrown}"
            );
        }
    }

    /// A fork's ranged skill: its client's shots read, train and cap on that skill (id 78 here), the
    /// stock archer next to it still trains Archery, and a skill id past the profile is refused.
    struct Gun(u16);
    impl crate::hooks::ZoneHooks for Gun {
        fn extra_skills(&self) -> &'static [(u8, &'static str)] {
            &[(78, "Fork Ranged")]
        }
        fn ranged_skill(&self, _: &Server, client: u16, item: u32) -> Option<usize> {
            (client == self.0 && item != 0).then_some(78)
        }
    }

    #[tokio::test]
    async fn a_forks_ranged_skill_trains_on_its_own_slot_and_stock_archers_keep_archery() {
        let mut s = server_with_zone(&[]);
        let gun = archer(&mut s);
        let bow = archer(&mut s);
        s.hooks = std::sync::Arc::new(Gun(gun));
        for c in [gun, bow] {
            give_skill(&mut s, c, 78, 1, 200);
            give_skill(&mut s, c, sk::ARCHERY, 1, 200);
            give_item(&mut s, c, invslot::slotAmmo, 1000, |d| {
                d.ItemType = ITEM_ARROW;
                d.Range = 100;
                d.Damage = 8;
            });
        }
        assert_eq!(s.highest_skill(), 78);
        assert!(s.skill_names().contains(&(78, "Fork Ranged")));
        // the shot of the gun reads the skill's value as its Archery value, the bow's its own
        s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = 150;
        let range = |s: &Server, c| {
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotRange)
                .unwrap()
                .id()
        };
        assert_eq!(
            s.shooter(gun, range(&s, gun)).unwrap().skill[sk::ARCHERY],
            150
        );
        assert_eq!(
            s.shooter(bow, range(&s, bow)).unwrap().skill[sk::ARCHERY],
            1
        );
        s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = 1;
        // an unusable skill (0xFFFFFFFF) reads as no skill, a slot past the profile is never used
        s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = u32::MAX;
        assert_eq!(
            s.shooter(gun, range(&s, gun)).unwrap().skill[sk::ARCHERY],
            0
        );
        s.entity.clients.get_mut(&gun).unwrap().pp.skills[78] = 1;
        assert!(!s.check_increase_skill(gun, crate::zonedb::MAX_PP_SKILL, None, 0));
        let n = add_npc(&mut s, 50, 10_000_000, "", npc_at(80.0, 0.0));
        for c in [gun, bow] {
            target(&mut s, c, n);
        }
        for i in 0..400u32 {
            crate::timer::set_for_test(10_000 + 3_100 * (i + 1));
            for c in [gun, bow] {
                s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
                    .await;
            }
        }
        let skills = |c| {
            let p = s.entity.clients[&c].pp.skills;
            (p[sk::ARCHERY], p[78])
        };
        let (g, b) = (skills(gun), skills(bow));
        assert_eq!(g.0, 1, "the gun never trains Archery");
        assert!(g.1 > 1, "the gun trains its skill: {g:?}");
        assert!(b.0 > 1, "the stock archer trains Archery: {b:?}");
        assert_eq!(b.1, 1, "and not the fork's skill");
    }

    /// `Combat:ProjectileDmgOnImpact` (upstream's default): the arrow leaves at once (and is used up), the damage
    /// comes when it arrives.
    #[tokio::test]
    async fn archery_with_projectile_damage_on_impact_hurts_when_the_arrow_arrives() {
        let mut s = server_with_zone(&[]);
        s.rules.set("Combat:ProjectileDmgOnImpact", "true");
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(damage_packets(&mut s, c).is_empty(), "nothing yet");
        assert_eq!(s.spell_projectiles[&c].len(), 1);
        let ammo = |s: &Server| {
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotAmmo)
                .unwrap()
                .charges
        };
        assert_eq!(ammo(&s), 19, "the arrow is spent when it leaves");
        s.zone.as_mut().unwrap().spawns.frame_time = 10.0;
        s.process_spell_projectiles().await;
        s.process_spell_projectiles().await;
        assert!(s.spell_projectiles.is_empty());
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the arrow")
                .r#type,
            7
        );
        assert!(s.entity.npcs[&n].combat.hate.contains(c));
    }

    /// The combat proc of a bow fires when the arrow hits: at once, or when the arrow that flies arrives
    /// (the tail of `Mob::DoArcheryAttackDmg`). A thrown item's proc fires too (`Mob::DoThrowingAttackDmg`).
    #[tokio::test]
    async fn a_bow_and_a_thrown_item_proc_when_the_shot_lands() {
        fn nuke(id: u16, damage: i32) -> crate::spell_data::SpellData {
            let mut n = crate::spell_data::SpellData::from_row(Default::default(), id);
            n.formula.effect_id = [254; 12];
            // SE_CurrentHPOnce: direct damage
            n.formula.effect_id[0] = 79;
            n.formula.formula[0] = 100;
            n.formula.base_value[0] = -damage;
            n.formula.target_type = 5;
            n.formula.detrimental = true;
            n.formula.classes = [255; 16];
            n
        }
        for (flies, thrown) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut s = server_with_zone(&[]);
            s.rules.set(
                "Combat:ProjectileDmgOnImpact",
                if flies { "true" } else { "false" },
            );
            s.spells.insert_for_test(nuke(800, 5000));
            let c = archer(&mut s);
            if thrown {
                give_skill(&mut s, c, sk::THROWING, 100, 200);
                give_item(&mut s, c, invslot::slotRange, 20, |d| {
                    d.ItemType = ITEM_SMALL_THROWING;
                    d.Range = 100;
                    d.Delay = 30;
                    d.Damage = 20;
                    d.Proc.Effect = 800;
                });
            } else {
                give_item(&mut s, c, invslot::slotRange, 1, |d| {
                    d.ItemType = ITEM_BOW;
                    d.Range = 100;
                    d.Delay = 30;
                    d.Damage = 20;
                    d.Proc.Effect = 800;
                });
            }
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
            target(&mut s, c, n);
            let skill = if thrown { sk::THROWING } else { sk::ARCHERY };
            s.op_combat_ability(c, u32::from(n), RANGED, skill).await;
            if flies {
                assert_eq!(s.entity.npcs[&n].current_hp, 100_000, "still in the air");
                s.zone.as_mut().unwrap().spawns.frame_time = 10.0;
                s.process_spell_projectiles().await;
                s.process_spell_projectiles().await;
            }
            let hp = s.entity.npcs[&n].current_hp;
            assert!(
                hp <= 95_000,
                "the proc of 5000 hit (flies {flies}, thrown {thrown}): {hp}"
            );
        }
    }

    /// A server with a double ranged attack of 100 percent on a client with a thrown stack of 20 (or a bow and 20 arrows).
    fn double_ranged_thrower(s: &mut Server, thrown: bool) -> (u16, u16) {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let c = archer(s);
        if thrown {
            give_skill(s, c, sk::THROWING, 100, 200);
            give_item(s, c, invslot::slotRange, 20, |d| {
                d.ItemType = ITEM_SMALL_THROWING;
                d.Range = 100;
                d.Delay = 30;
                d.Damage = 20;
            });
        }
        let n = add_npc(s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(s, c, n);
        s.spells.insert_for_test(crate::spell_effects::tests::spell(
            347, 347, 100, 100, false,
        ));
        let row = CharacterBuffs {
            spell_id: 347,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
        (c, n)
    }

    /// The second throw of a double ranged attack waits for the ranged timer the first throw has just started: upstream
    /// special_attacks.cpp:1537 reads `(!CanDoubleAttack && attack timer) || ranged timer`, so only the attack timer is skipped.
    /// A double arrow is not held back, its check is `!CanDoubleAttack && (attack timer || ranged timer)` (:872).
    #[tokio::test]
    async fn a_double_throw_waits_for_the_ranged_timer_a_double_arrow_does_not() {
        for (thrown, left) in [(false, 18), (true, 19)] {
            let mut s = server_with_zone(&[]);
            let (c, n) = double_ranged_thrower(&mut s, thrown);
            if thrown {
                s.throwing_volley(c, n).await;
            } else {
                s.ranged_volley(c, n).await;
            }
            let slot = if thrown {
                invslot::slotRange
            } else {
                invslot::slotAmmo
            };
            let charges = s.entity.clients[&c].items.inv.get(slot).unwrap().charges;
            assert_eq!(charges, left, "thrown {thrown}");
        }
    }

    /// The extra shot of a double ranged attack is `RangedAttack(GetTarget(), true)`: a target the first shot killed is no longer
    /// the client's (`NPC::Death`, attack.cpp:2973-2974), so the shot at nobody is silent. A bow whose last arrow killed its
    /// target did not complain "you have no ammo!" about an arrow that was not meant to be shot.
    #[tokio::test]
    async fn the_extra_shot_after_a_kill_is_at_nobody_and_says_nothing() {
        let mut s = server_with_zone(&[]);
        let (c, n) = double_ranged_thrower(&mut s, false);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .get_mut(invslot::slotAmmo)
            .unwrap()
            .charges = 1;
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 1;
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.ranged_volley(c, n).await;
        assert!(!s.entity.npcs.contains_key(&n), "the arrow killed it");
        let said = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(_, d)| d.windows(8).any(|w| w == b"no ammo!"))
            .count();
        assert_eq!(said, 0, "no second shot, no complaint");
    }

    /// `Client::RangedAttack` and `ThrowingAttack` wait for the attack timer as well (upstream special_attacks.cpp:872, 1537): a
    /// client whose auto attack timer is running and not up does not shoot or throw until it is.
    #[tokio::test]
    async fn the_first_shot_waits_for_the_attack_timer() {
        for thrown in [false, true] {
            let mut s = server_with_zone(&[]);
            let (c, n) = double_ranged_thrower(&mut s, thrown);
            let slot = if thrown {
                invslot::slotRange
            } else {
                invslot::slotAmmo
            };
            let charges = |s: &Server| s.entity.clients[&c].items.inv.get(slot).unwrap().charges;
            crate::timer::set_for_test(10_000);
            s.cl(c).unwrap().combat.timers.primary.start(4_000);
            if thrown {
                s.throwing_attack(c, n, false).await;
            } else {
                s.ranged_attack(c, n, false).await;
            }
            assert_eq!(
                charges(&s),
                20,
                "thrown {thrown}: the attack timer is running"
            );
            crate::timer::set_for_test(15_000);
            if thrown {
                s.throwing_attack(c, n, false).await;
            } else {
                s.ranged_attack(c, n, false).await;
            }
            assert_eq!(charges(&s), 19, "thrown {thrown}: the attack timer is up");
        }
    }

    /// `Handle_OP_AutoAttack(0)` disables the ranged timer without touching its clock (client_packet.cpp:3530), and
    /// `SetAttackTimer()` (a `CalcBonuses`, the auto attack or fire starting, the ranged command) enables it again with the shot
    /// delay: a timer whose time ran out is up at once, one still running keeps its clock. While it is off the auto fire does not
    /// shoot (`ranged_timer.Check(false)`).
    #[tokio::test]
    async fn auto_attack_off_disables_the_ranged_timer_and_set_attack_timer_enables_it_with_its_clock()
     {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.cl(c).unwrap().combat.auto_fire = true;
        let ammo = |s: &Server| {
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotAmmo)
                .unwrap()
                .charges
        };
        // a ranged timer running for 5 s since t = 10 000, disabled at 11 000
        crate::timer::set_for_test(10_000);
        s.cl(c).unwrap().combat.ranged.start(5_000);
        crate::timer::set_for_test(11_000);
        s.handle_auto_attack(c, &[0, 0, 0, 0]);
        assert!(s.entity.clients[&c].combat.ranged.is_off());
        assert!(
            !s.cl(c).unwrap().combat.ranged.active(),
            "off holds nothing back"
        );
        // the auto fire does not shoot while it is off, however long it waits
        crate::timer::set_for_test(30_000);
        s.auto_fire_tick(c).await;
        assert_eq!(ammo(&s), 20, "no shot with the timer off");
        // `CalcBonuses` ends in `SetAttackTimer()`: on again, its clock kept, so the time that ran out while it was off is up
        let (d, r) = (&s.combat_data.clone(), &s.rules.clone());
        s.cl(c).unwrap().calc_bonuses(d, r);
        let t = &mut s.cl(c).unwrap().combat.ranged;
        assert!(!t.is_off() && !t.active(), "up at once, not a new delay");
        s.auto_fire_tick(c).await;
        assert_eq!(ammo(&s), 19, "the next look shoots");
        // a timer still running when it is switched off and on again keeps its clock: the rest of the delay, not a new one
        crate::timer::set_for_test(40_000);
        s.cl(c).unwrap().combat.ranged.start(3_000);
        crate::timer::set_for_test(41_000);
        s.handle_auto_attack(c, &[0, 0, 0, 0]);
        s.handle_auto_attack(c, &[1, 0, 0, 0]);
        let t = &mut s.cl(c).unwrap().combat.ranged;
        assert!(!t.is_off() && t.active(), "2 s of the 3 s are left");
        crate::timer::set_for_test(43_100);
        assert!(!s.cl(c).unwrap().combat.ranged.active());
    }

    /// The ranged command calls `SetAttackTimer()` before the shot (upstream special_attacks.cpp:381, 393): the timer a client
    /// switched off with the auto attack is enabled again with its clock where it was, so the shot waits for what is left of the
    /// delay (3 s of the bow, 1.5 s gone) and flies once it is up.
    #[tokio::test]
    async fn the_ranged_command_enables_the_ranged_timer_again_with_its_clock() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        crate::timer::set_for_test(10_000);
        s.cl(c).unwrap().combat.ranged.start(5_000);
        s.handle_auto_attack(c, &[0, 0, 0, 0]);
        assert!(s.entity.clients[&c].combat.ranged.is_off());
        crate::timer::set_for_test(11_500);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(
            damage_packets(&mut s, c).is_empty(),
            "the delay is not over"
        );
        assert!(!s.entity.clients[&c].combat.ranged.is_off());
        crate::timer::set_for_test(13_100);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(!damage_packets(&mut s, c).is_empty(), "the arrow flew");
    }

    /// `/autofire` on runs `SetAttackTimer()`, which only sets the delay of an enabled ranged timer (`SetAtTrigger(speed, false,
    /// false)`, upstream attack.cpp:6699-6700): it does not start it, so the first look shoots at once.
    #[tokio::test]
    async fn auto_fire_on_does_not_restart_the_ranged_timer() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        crate::timer::set_for_test(10_000);
        s.handle_auto_fire(c, &[1]);
        assert!(s.entity.clients[&c].combat.auto_fire);
        assert!(!s.cl(c).unwrap().combat.ranged.active(), "not started");
        s.auto_fire_tick(c).await;
        assert!(
            !damage_packets(&mut s, c).is_empty(),
            "the first look shoots"
        );
    }

    /// A client that never shot has a ranged timer whose last start is long past (`ranged_timer(2000)` starts in the `Mob`
    /// constructor, mob.cpp:107): `/autoattack` off and on again does not hold the melee back for a shot delay, and the ranged
    /// command after the off shoots at once.
    #[tokio::test]
    async fn auto_attack_off_does_not_make_a_timer_that_never_shot_wait() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        crate::timer::set_for_test(100_000);
        s.handle_auto_attack(c, &[1, 0, 0, 0]);
        crate::timer::set_for_test(100_500);
        s.handle_auto_attack(c, &[0, 0, 0, 0]);
        crate::timer::set_for_test(101_000);
        s.handle_auto_attack(c, &[1, 0, 0, 0]);
        let t = &mut s.cl(c).unwrap().combat.ranged;
        assert!(!t.is_off() && !t.is_active(), "up: it never shot");

        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        crate::timer::set_for_test(200_000);
        s.handle_auto_attack(c, &[0, 0, 0, 0]);
        crate::timer::set_for_test(200_500);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(!damage_packets(&mut s, c).is_empty(), "the arrow flew");
    }

    /// Lua `SetExtraHaste` leaves a disabled ranged timer off (upstream `Mob::SetExtraHaste`, mob.cpp:8521, calls no
    /// `SetAttackTimer`), while `Client::AI_Start` calls it (mob_ai.cpp:477) and switches it on. An AI controlled client's
    /// `/autoattack` on clears `auto_fire` too (client_packet.cpp:3536).
    #[tokio::test]
    async fn extra_haste_keeps_the_ranged_timer_off_and_ai_start_enables_it() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        s.handle_auto_attack(c, &[0, 0, 0, 0]);
        s.cl(c).unwrap().combat.ranged.start(3_000);
        s.cl(c).unwrap().combat.ranged.disable();
        s.quest_mob_more_set(c, "SetExtraHaste", [40.0, 0.0, 0.0, 0.0])
            .await;
        assert!(s.entity.clients[&c].combat.ranged.is_off());
        s.client_ai_start(c);
        assert!(!s.entity.clients[&c].combat.ranged.is_off());
        s.cl(c).unwrap().combat.auto_fire = true;
        s.handle_auto_attack(c, &[1, 0, 0, 0]);
        let cb = &s.entity.clients[&c].combat;
        assert!(cb.auto_attack && !cb.auto_fire);
    }

    /// `Handle_OP_AutoAttack(1)` has no check for the dead (client_packet.cpp:3535-3541).
    #[tokio::test]
    async fn auto_attack_on_sets_the_flag_of_a_dead_client_too() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        s.cl(c).unwrap().combat.dead = true;
        s.handle_auto_attack(c, &[1, 0, 0, 0]);
        assert!(s.entity.clients[&c].combat.auto_attack);
    }

    /// `Client::SetAttackTimer` of the range slot (upstream attack.cpp:6650-6705): an item it times gives its own delay, any other
    /// the hand to hand delay (a small thrown item is of a type it does not swing, a bow with no damage is no weapon); the Hundred
    /// Hands change goes to everything but a bow it times, which gets the quiver haste cap instead.
    #[tokio::test]
    async fn the_ranged_delay_is_the_range_items_or_the_fists_with_hundred_hands_for_all_but_a_bow()
    {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .buffs
            .stats
            .hundred_hands = 100;
        let ms = |s: &Server| s.entity.clients[&c].combat.ranged_ms;
        // the fists (35): the revamp adds a tenth of the speed per 100, the old rule 100 % of the delay
        s.rules.set("Spells:Jun182014HundredHandsRevamp", "true");
        s.start_ranged_timer(c);
        assert_eq!(ms(&s), 3850);
        s.rules.set("Spells:Jun182014HundredHandsRevamp", "false");
        s.start_ranged_timer(c);
        assert_eq!(ms(&s), 7000);
        let range_item = |s: &mut Server, item_type: u8, damage: u32| {
            give_item(s, c, invslot::slotRange, 1, |d| {
                d.ItemType = item_type;
                d.Range = 100;
                d.Delay = 30;
                d.Damage = damage;
            });
            s.start_ranged_timer(c);
            ms(s)
        };
        // a bow that is a weapon: its own delay, the quiver haste cap decides, Hundred Hands does not
        assert_eq!(range_item(&mut s, ITEM_BOW, 20), 3000);
        // a bow with no damage is no weapon to `SetAttackTimer`: the fists' delay and Hundred Hands
        assert_eq!(range_item(&mut s, ITEM_BOW, 0), 7000);
        // a small thrown item (type 19) is not a type it swings: the fists' delay too
        assert_eq!(range_item(&mut s, ITEM_SMALL_THROWING, 20), 7000);
        // a large thrown item (type 7) is: its own delay, with Hundred Hands
        assert_eq!(range_item(&mut s, ITEM_LARGE_THROWING, 20), 6000);
        // martial and two handed piercing items are types it swings too
        assert_eq!(range_item(&mut s, ITEM_MARTIAL, 20), 6000);
        assert_eq!(range_item(&mut s, ITEM_2H_PIERCING, 20), 6000);
        // an item that is not a common one (a bag) is none: the fists' delay
        give_item(&mut s, c, invslot::slotRange, 1, |d| {
            d.ItemClass = 1;
            d.ItemType = ITEM_LARGE_THROWING;
            d.Range = 100;
            d.Delay = 30;
            d.Damage = 20;
        });
        s.start_ranged_timer(c);
        assert_eq!(ms(&s), 7000);
    }

    /// The reuse factor of the combat ability command and the ReuseTime of `Client::DoClassAttacks` use the client's capped
    /// `GetHaste()` (upstream special_attacks.cpp:412, 2057): a level 20 with 60 % spell haste is at 45 %, so the factor is 40
    /// (the uncapped `Mob::GetHaste` gives 38) and a frenzy's reuse is 6 s (5 s).
    #[tokio::test]
    async fn the_ability_reuse_uses_the_clients_capped_haste() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 20, NEAR);
        s.entity.clients.get_mut(&c).unwrap().buffs.stats.haste = 60;
        let m = s.fighter(c).unwrap();
        assert_eq!(s.ability_reuse_haste_modifier(&m), 40);
        assert_eq!(s.class_attack_reuses(c).1, 6);
        // no haste: the 100-based quirk halves the factor, and the class attack's reuse is the base minus one
        s.entity.clients.get_mut(&c).unwrap().buffs.stats.haste = 0;
        let m = s.fighter(c).unwrap();
        assert_eq!(s.ability_reuse_haste_modifier(&m), 50);
        assert_eq!(s.class_attack_reuses(c).1, 9);
    }

    /// `Client::SetAttackTimer` divides by `GetHaste()` of the client, `Client::CalcHaste` (upstream client.h:600), which caps the
    /// haste of the spells at the level plus 25: a level 20 with 60 % spell haste is at 45 %, a bow of delay 30 is 2068 ms (the
    /// uncapped `Mob::GetHaste` would give 1875).
    #[tokio::test]
    async fn the_ranged_delay_uses_the_clients_capped_haste() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::RANGER, 20, NEAR);
        give_item(&mut s, c, invslot::slotRange, 1, |d| {
            d.ItemType = ITEM_BOW;
            d.Range = 100;
            d.Delay = 30;
            d.Damage = 20;
        });
        s.entity.clients.get_mut(&c).unwrap().buffs.stats.haste = 60;
        s.start_ranged_timer(c);
        assert_eq!(s.entity.clients[&c].combat.ranged_ms, 2068);
    }

    /// The auto fire does not start the ranged timer after its volley (upstream client_process.cpp:358-373): the shot's own
    /// `ranged_timer.Check()` does, past the attack timer. A shot the attack timer holds back leaves the ranged timer alone, so
    /// the next look tries again.
    #[tokio::test]
    async fn the_auto_fire_tries_again_at_once_when_the_attack_timer_held_the_shot() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.cl(c).unwrap().combat.auto_fire = true;
        let ammo = |s: &Server| {
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotAmmo)
                .unwrap()
                .charges
        };
        crate::timer::set_for_test(10_000);
        s.cl(c).unwrap().combat.timers.primary.start(4_000);
        s.auto_fire_tick(c).await;
        assert_eq!(ammo(&s), 20, "held back by the attack timer");
        assert!(
            !s.entity.clients[&c].combat.ranged.is_active(),
            "the ranged timer was not started"
        );
        crate::timer::set_for_test(14_500);
        s.auto_fire_tick(c).await;
        assert_eq!(ammo(&s), 19, "the next look shoots");
        assert!(s.entity.clients[&c].combat.ranged.is_active());
    }

    /// A throw that fails late (out of range) has started the ranged timer with its own check, so the second throw of a double
    /// ranged attack is held by it and the complaint comes once (upstream special_attacks.cpp:1537).
    #[tokio::test]
    async fn a_failed_throw_leaves_the_ranged_timer_running_and_complains_once() {
        let mut s = server_with_zone(&[]);
        let (c, _) = double_ranged_thrower(&mut s, true);
        let far = add_npc(&mut s, 50, 100_000, "", npc_at(900.0, 0.0));
        target(&mut s, c, far);
        crate::timer::set_for_test(10_000);
        clear(&mut s, c);
        s.throwing_volley(c, far).await;
        assert!(s.entity.clients[&c].combat.ranged.is_active());
        assert_eq!(
            s.entity.clients[&c].outbox.len(),
            1,
            "one complaint, not one per throw"
        );
    }

    /// Double Ranged Attack (SE 347, 100 percent): one command looses two arrows, the second one past the
    /// ranged timer.
    #[tokio::test]
    async fn double_ranged_attack_looses_a_second_arrow() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.spells.insert_for_test(crate::spell_effects::tests::spell(
            347, 347, 100, 100, false,
        ));
        let row = CharacterBuffs {
            spell_id: 347,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        let arrows = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == c && h.r#type == 7)
            .count();
        assert_eq!(arrows, 2);
        assert_eq!(
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotAmmo)
                .unwrap()
                .charges,
            18
        );
    }

    #[tokio::test]
    async fn archery_checks_range_too_close_and_ammo() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let far = add_npc(&mut s, 50, 100_000, "", npc_at(900.0, 0.0));
        target(&mut s, c, far);
        crate::timer::set_for_test(10_000);
        s.op_combat_ability(c, u32::from(far), RANGED, sk::ARCHERY)
            .await;
        assert!(damage_packets(&mut s, c).is_empty());
        assert!(has_op(&s, c, OP_SimpleMessage));
        // too close (under Combat:MinRangedAttackDist 25); every command starts the ranged timer with its own check, so a shot
        // delay passes between them
        crate::timer::set_for_test(20_000);
        let near = add_npc(&mut s, 50, 100_000, "", npc_at(10.0, 0.0));
        target(&mut s, c, near);
        clear(&mut s, c);
        s.op_combat_ability(c, u32::from(near), RANGED, sk::ARCHERY)
            .await;
        assert!(damage_packets(&mut s, c).is_empty());
        // no ammo
        crate::timer::set_for_test(30_000);
        let ok = add_npc(&mut s, 50, 100_000, "", npc_at(60.0, 0.0));
        target(&mut s, c, ok);
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .delete_item(invslot::slotAmmo, 0);
        clear(&mut s, c);
        s.op_combat_ability(c, u32::from(ok), RANGED, sk::ARCHERY)
            .await;
        assert!(damage_packets(&mut s, c).is_empty());
        assert!(has_op(&s, c, OP_SpecialMesg));
    }

    #[tokio::test]
    async fn the_last_arrow_comes_from_a_quiver_stack() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        // one arrow in the ammo slot, a quiver in the first general slot with a stack of the same
        s.entity
            .clients
            .get_mut(&c)
            .unwrap()
            .items
            .inv
            .delete_item(invslot::slotAmmo, 0);
        let arrow = test_item(5555, |d| {
            d.ItemType = ITEM_ARROW;
            d.Range = 100;
            d.Damage = 8;
            d.Classes = 0xffff;
            d.Races = 0xffff;
        });
        let mut ids = Serials::default();
        let inv = &mut s.entity.clients.get_mut(&c).unwrap().items.inv;
        inv.put_item(
            invslot::slotAmmo,
            ItemInstance::new(arrow.clone(), 1, &mut ids),
        );
        let mut quiver = ItemInstance::new(
            test_item(6000, |d| {
                d.ItemClass = 1;
                d.BagType = BAG_QUIVER;
                d.BagSlots = 8;
            }),
            0,
            &mut ids,
        );
        quiver.put(0, ItemInstance::new(arrow, 10, &mut ids));
        inv.put_item(invslot::GENERAL_BEGIN, quiver);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
            .await;
        assert!(!damage_packets(&mut s, c).is_empty());
        // the single arrow stayed in the ammo slot, the quiver stack paid
        let inv = &s.entity.clients[&c].items.inv;
        assert_eq!(inv.get(invslot::slotAmmo).unwrap().charges, 1);
        let slot = InventoryProfile::calc_slot_id2(invslot::GENERAL_BEGIN, 0);
        assert_eq!(inv.get(slot).unwrap().charges, 9);
    }

    #[tokio::test]
    async fn throwing_spends_the_thrown_stack() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::ROGUE, 50, NEAR);
        give_skill(&mut s, c, sk::THROWING, 100, 200);
        give_item(&mut s, c, invslot::slotRange, 5, |d| {
            d.ItemType = ITEM_SMALL_THROWING;
            d.Range = 60;
            d.Damage = 9;
            d.Delay = 20;
        });
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(40.0, 0.0));
        target(&mut s, c, n);
        s.op_combat_ability(c, u32::from(n), RANGED, sk::THROWING)
            .await;
        let hits = damage_packets(&mut s, c);
        assert_eq!(
            hits.iter()
                .find(|h| h.source == c)
                .expect("the throw")
                .r#type,
            51
        );
        assert_eq!(
            s.entity.clients[&c]
                .items
                .inv
                .get(invslot::slotRange)
                .unwrap()
                .charges,
            4
        );
    }

    #[tokio::test]
    async fn a_ranged_kill_ends_in_a_corpse() {
        let mut s = server_with_zone(&[]);
        let c = archer(&mut s);
        let n = add_npc(&mut s, 50, 1, "", npc_at(80.0, 0.0));
        target(&mut s, c, n);
        for i in 0..20 {
            crate::timer::set_for_test(10_000 + i * 4_000);
            s.op_combat_ability(c, u32::from(n), RANGED, sk::ARCHERY)
                .await;
            if !s.entity.npcs.get(&n).is_some_and(|n| n.current_hp > 0) {
                break;
            }
        }
        assert!(
            !s.entity
                .npcs
                .get(&n)
                .is_some_and(|n| n.current_hp > 0 && !n.p_depop)
        );
        assert!(has_op(&s, c, OP_Death));
    }

    #[tokio::test]
    async fn an_npc_with_the_ranged_attack_ability_shoots_from_out_of_reach() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
        // 2 attacks, max range 300
        let n = add_npc(&mut s, 50, 100_000, "11,1,2,300", NEAR);
        hate(&mut s, n, c, 100);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        s.npc_ranged_attack(n, c).await;
        let shots = damage_packets(&mut s, c)
            .into_iter()
            .filter(|h| h.source == n && h.r#type == 7)
            .count();
        assert_eq!(shots, 2);
        // the shot delay holds the next volley
        clear(&mut s, c);
        s.npc_ranged_attack(n, c).await;
        assert!(damage_packets(&mut s, c).is_empty());
    }

    /// With a bow and an arrow and no RangedAttack ability, the ability's attacks, range and minimum range are not read, whatever the
    /// parameters hold (a quest can set them at level 0): one shot (special_attacks.cpp:1409-1423). The AI shoots such an NPC when
    /// its target is out of melee reach, and a zone suspend's resumed NPC takes no loot (loot.cpp:296-299).
    #[tokio::test]
    async fn a_bow_and_arrow_npc_without_the_ability_shoots_once_from_the_ai() {
        for (ability, bow_and_arrow, shots) in
            [(false, true, 1), (true, true, 3), (false, false, 0)]
        {
            let mut s = server_with_zone(&[]);
            s.rules.set("Combat:ProjectileDmgOnImpact", "false");
            let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
            let n = add_npc(
                &mut s,
                50,
                100_000,
                // the parameters are there with the ability off (a quest set them at level 0)
                if ability { "11,1,3,300" } else { "11,0,3,300" },
                NEAR,
            );
            let npc = s.entity.npcs.get_mut(&n).unwrap();
            npc.has_bow = bow_and_arrow;
            npc.has_arrow = bow_and_arrow;
            hate(&mut s, n, c, 100);
            s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
            // the AI step of an engaged NPC whose target is out of reach
            s.npc_melee_tick(n).await;
            let fired = damage_packets(&mut s, c)
                .into_iter()
                .filter(|h| h.source == n && h.r#type == 7)
                .count();
            assert_eq!(
                fired, shots,
                "ability {ability} bow and arrow {bow_and_arrow}"
            );
        }
        // a resumed NPC takes no loot
        let mut s = server_with_zone(&[]);
        let n = add_npc(&mut s, 50, 100_000, "", NEAR);
        s.entity.npcs.get_mut(&n).unwrap().resumed_from_suspend = true;
        let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        item.ID = 9005;
        item.ItemType = 5;
        crate::loot::add_loot_drop(
            s.entity.npcs.get_mut(&n).unwrap(),
            &std::sync::Arc::new(item),
            &Default::default(),
        );
        assert!(!s.entity.npcs[&n].has_bow);
    }

    /// The RangedAttack accuracy parameter (param 2) is the chance modifier of the shot's to-hit; 10000 or more never misses
    /// (`GetTotalToHit` answers -1, attack.cpp:172-173).
    #[tokio::test]
    async fn the_ranged_attack_accuracy_parameter_is_the_chance_modifier_of_the_shot() {
        for (ability, always_hits) in [("11,1,1,0,10000", true), ("11,1,1,0,0", false)] {
            let mut hits = 0;
            // the to-hit roll comes first and the avoidance roll after it: the shooter rolls low, the client high
            for first in [0.0, 1e9] {
                let script: Vec<f64> = (0..40)
                    .map(|i| if i % 2 == 0 { first } else { 1e9 - first })
                    .collect();
                let mut s = server_with_zone(&script);
                let c = add_client(&mut s, class::WARRIOR, 60, [0.0, 100.0, 3.0, 0.0]);
                let n = add_npc(&mut s, 1, 100_000, ability, NEAR);
                s.entity.clients.get_mut(&c).unwrap().current_hp = 100_000;
                s.npc_ranged_attack(n, c).await;
                hits += damage_packets(&mut s, c)
                    .iter()
                    .filter(|h| h.source == n && h.damage as i32 > 0)
                    .count();
            }
            if always_hits {
                assert_eq!(hits, 2, "never misses");
            } else {
                assert!(hits < 2, "a level 1 shooter misses a level 60 client");
            }
        }
    }

    /// The saved loot of a restored NPC loads with the resumed-from-suspend flag off, or the loot guards drop every saved item
    /// (zone_save_state.cpp:335-337).
    #[tokio::test]
    async fn a_restored_npc_keeps_its_saved_loot() {
        let mut s = server_with_zone(&[]);
        let n = add_npc(&mut s, 50, 100, "", NEAR);
        let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        item.ID = 9100;
        let mut src = crate::item_data::DbItems::default();
        src.insert(item);
        s.items.source = Box::new(src);
        s.zone.as_mut().unwrap().spawns.loot.drop_entries.push(
            eq_db_repos::tables::lootdrop_entries::LootdropEntries {
                lootdrop_id: 7,
                item_id: 9100,
                ..Default::default()
            },
        );
        let mut npc = s.entity.npcs.remove(&n).unwrap();
        npc.resumed_from_suspend = true;
        let data = r#"{"copper":0,"silver":0,"gold":0,"platinum":0,"entries":[{"item_id":9100,"lootdrop_id":7,"charges":1}]}"#;
        s.load_loot_state(&mut npc, data).await;
        assert_eq!(npc.loot_items.len(), 1, "the saved item is kept");
        assert!(npc.resumed_from_suspend, "and the flag is as it was");
    }

    /// An NPC with a bow and an arrow among its loot shoots without the RangedAttack ability, one shot at a time (mob_ai.cpp:1331,
    /// special_attacks.cpp:1403, loot.cpp:348-355); a bow alone does not.
    #[tokio::test]
    async fn an_npc_with_a_bow_and_an_arrow_in_its_loot_shoots() {
        for (bow, arrow, shoots) in [(true, true, 1), (true, false, 0), (false, true, 0)] {
            let mut s = server_with_zone(&[]);
            s.rules.set("Combat:ProjectileDmgOnImpact", "false");
            let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
            let n = add_npc(&mut s, 50, 100_000, "", NEAR);
            hate(&mut s, n, c, 100);
            s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
            for (wanted, item_type) in [(bow, 5u8), (arrow, 27)] {
                if wanted {
                    let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                    item.ID = 9000 + u32::from(item_type);
                    item.ItemType = item_type;
                    crate::loot::add_loot_drop(
                        s.entity.npcs.get_mut(&n).unwrap(),
                        &std::sync::Arc::new(item),
                        &Default::default(),
                    );
                }
            }
            s.npc_ranged_attack(n, c).await;
            let shots = damage_packets(&mut s, c)
                .into_iter()
                .filter(|h| h.source == n && h.r#type == 7)
                .count();
            assert_eq!(shots, shoots, "bow {bow} arrow {arrow}");
        }
    }

    /// NPC::DoRangedAttackDmg launches each shot (`ProjectileAnimation` with the ammo "IT10") showing the item type
    /// of its skill (`GetItemTypeBySkill`): Archery, whatever npc_types.ranged_type says (the argument takes the skill over).
    #[tokio::test]
    async fn an_npc_ranged_shot_flies_with_its_ranged_skill() {
        assert_eq!(crate::combat::item_type_by_skill(sk::ARCHERY), 27);
        assert_eq!(crate::combat::item_type_by_skill(sk::THROWING), 19);
        assert_eq!(crate::combat::item_type_by_skill(28), 45);
        let mut s = server_with_zone(&[]);
        let mut src = crate::item_data::DbItems::default();
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 8005;
        src.insert(d);
        s.items.source = Box::new(src);
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 100.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "11,1,1,300", NEAR);
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        std::sync::Arc::make_mut(&mut npc.npc_type).ranged_type = Some(sk::THROWING as u8);
        npc.combat.target = Some(c);
        hate(&mut s, n, c, 100);
        s.npc_ranged_attack(n, c).await;
        let arrows: Vec<eq_rof2::structs::emu::Arrow_Struct> = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_SomeItemPacketMaybe)
            .map(|(_, b)| eq_rof2::pod::read(b).unwrap())
            .collect();
        assert_eq!(arrows.len(), 1);
        assert_eq!({ arrows[0].item_type }, 27);
        assert_eq!(crate::pod::cstr(&arrows[0].model_name), b"IT10");
        let shots = damage_packets(&mut s, c)
            .into_iter()
            .filter(|h| h.source == n && h.r#type == sk::ARCHERY as u8)
            .count();
        assert_eq!(shots, 1);
    }

    // ---- NPC special abilities ------------------------------------------------------------

    #[tokio::test]
    async fn flurry_makes_its_extra_attacks_on_the_target() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        // chance 100, 3 attacks
        let n = add_npc(&mut s, 50, 100_000, "5,1,100,3", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        hate(&mut s, n, c, 10);
        s.npc_special_round(n, c).await;
        let swings = damage_packets(&mut s, c)
            .into_iter()
            .filter(|h| h.source == n && h.target == c)
            .count();
        assert!(swings >= 3, "{swings} swings");
        // "executes a FLURRY of attacks" went to the client
        assert!(has_op(&s, c, OP_FormattedMessage));
    }

    #[tokio::test]
    async fn rampage_hits_the_rampage_list_and_marks_its_damage_packets() {
        let mut s = server_with_zone(&[]);
        let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let other = add_client(&mut s, class::WARRIOR, 50, [3.0, 0.0, 3.0, 0.0]);
        // chance 100, 2 targets
        let n = add_npc(&mut s, 50, 100_000, "3,1,100,2", npc_at(2.0, 128.0));
        assert!(s.entity.npcs[&n].rampage_ability());
        hate(&mut s, n, tank, 10);
        hate(&mut s, n, other, 10);
        // adding again keeps one entry
        hate(&mut s, n, tank, 1);
        assert_eq!(s.entity.npcs[&n].combat.rampage, vec![tank, other]);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(tank);
        s.npc_special_round(n, tank).await;
        let hits = damage_packets(&mut s, other);
        let hit = hits
            .iter()
            .find(|h| h.source == n && h.target == other)
            .expect("a rampage hit");
        assert_eq!({ hit.special }, 2);
        // the attack options are gone again
        assert_eq!(s.attack_ctx, AttackCtx::default());
    }

    #[tokio::test]
    async fn area_rampage_hits_every_hated_mob_in_reach_but_not_the_tank() {
        let mut s = server_with_zone(&[]);
        let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let near = add_client(&mut s, class::WARRIOR, 50, [3.0, 0.0, 3.0, 0.0]);
        let far = add_client(&mut s, class::WARRIOR, 50, [900.0, 0.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "4,1,100", npc_at(2.0, 128.0));
        for id in [tank, near, far] {
            hate(&mut s, n, id, 10);
        }
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(tank);
        s.npc_special_round(n, tank).await;
        let on = |s: &mut Server, id: u16| {
            damage_packets(s, id)
                .iter()
                .any(|h| h.source == n && h.target == id && h.special == 1)
        };
        assert!(on(&mut s, near));
        assert!(!on(&mut s, tank));
        assert!(!on(&mut s, far));
    }

    /// Rampage drops only a corpse from its list (`IsCorpse()`, mob_ai.cpp:2097-2099): a player a delayed death keeps at -5 is hit by
    /// the rampage in reach, by the one out of reach on the second pass, and by the area rampage (a Delay Death keeps it through the hit), and it stays on the list.
    #[tokio::test]
    async fn rampage_hits_a_player_a_delayed_death_keeps_alive() {
        // (the abilities, where the second player stands, the pass)
        for (abilities, spot, area) in [
            ("3,1,100,2", [3.0, 0.0, 3.0, 0.0], false),
            ("3,1,100,2", [900.0, 0.0, 3.0, 0.0], false),
            ("4,1,100", [3.0, 0.0, 3.0, 0.0], true),
        ] {
            let mut s = server_with_zone(&[]);
            let tank = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let other = add_client(&mut s, class::WARRIOR, 50, spot);
            // (a Delay Death AA keeps it alive through the hit: -5 is above the -1011 it dies at)
            let o = s.entity.clients.get_mut(&other).unwrap();
            o.set_combat_hp(-5);
            o.aa.bonuses.delay_death = 1000;
            let n = add_npc(&mut s, 50, 100_000, abilities, npc_at(2.0, 128.0));
            hate(&mut s, n, tank, 10);
            hate(&mut s, n, other, 10);
            s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(tank);
            s.npc_special_round(n, tank).await;
            let hit = s.entity.clients[&other].combat_hp() < -5;
            assert!(hit, "{abilities} at {spot:?} (area {area})");
            if !area {
                assert!(
                    s.entity.npcs[&n].combat.rampage.contains(&other),
                    "{abilities} at {spot:?}: still on the list"
                );
            }
        }
    }

    #[tokio::test]
    async fn the_rampage_list_is_scrubbed_when_an_entity_is_removed() {
        let mut s = server_with_zone(&[]);
        let a = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let b = add_client(&mut s, class::WARRIOR, 50, [3.0, 0.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "3,1", npc_at(2.0, 128.0));
        hate(&mut s, n, a, 10);
        hate(&mut s, n, b, 10);
        assert_eq!(s.entity.npcs[&n].combat.rampage.len(), 2);
        s.remove_entity(b, None);
        assert_eq!(s.entity.npcs[&n].combat.rampage, vec![a]);
        // an NPC that rampages and is removed itself leaves nothing behind either
        let o = add_npc(&mut s, 50, 100, "3,1", npc_at(9.0, 0.0));
        s.entity
            .npcs
            .get_mut(&o)
            .unwrap()
            .combat
            .add_hate(n, 1, 0, true);
        s.remove_entity(n, None);
        assert!(s.entity.npcs[&o].combat.rampage.is_empty());
    }

    #[tokio::test]
    async fn enrage_starts_under_the_hp_threshold_and_ends_with_a_cooldown() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        // enrage below 50 % for 5 s, then a 20 s cooldown
        let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(2.0, 128.0));
        hate(&mut s, n, c, 10);
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 80;
        s.npc_engaged_start(n);
        assert!(!s.entity.npcs[&n].combat.enraged);
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 40;
        s.npc_engaged_start(n);
        assert!(s.entity.npcs[&n].combat.enraged);
        assert!(s.fighter(n).unwrap().enraged);
        s.npc_engaged_upkeep(n);
        assert!(s.entity.npcs[&n].combat.enraged);
        crate::timer::set_for_test(10_000 + 5_100);
        // NPC::Process returns for a mezzed or stunned NPC before ProcessEnrage (npc.cpp)
        s.entity.npcs.get_mut(&n).unwrap().buffs.mezzed = true;
        s.npc_engaged_upkeep(n);
        assert!(s.entity.npcs[&n].combat.enraged, "mezzed");
        s.entity.npcs.get_mut(&n).unwrap().buffs.mezzed = false;
        s.entity.npcs.get_mut(&n).unwrap().combat.stun.start(1_000);
        s.npc_engaged_upkeep(n);
        assert!(s.entity.npcs[&n].combat.enraged, "stunned");
        crate::timer::set_for_test(10_000 + 5_100 + 1_100);
        s.npc_engaged_upkeep(n);
        assert!(!s.entity.npcs[&n].combat.enraged);
        // the cooldown blocks a new enrage until it has run out
        s.npc_engaged_start(n);
        assert!(!s.entity.npcs[&n].combat.enraged);
        crate::timer::set_for_test(10_000 + 5_100 + 1_100 + 20_100);
        s.npc_engaged_start(n);
        assert!(s.entity.npcs[&n].combat.enraged);
    }

    /// mob_ai.cpp:1146: `StartEnrage` runs before the combat range and melee checks. Before, an NPC
    /// enraged only on a pass that reached its swings, so never while kited or with its melee disabled.
    #[tokio::test]
    async fn enrage_starts_without_a_target_in_reach_or_melee() {
        for (who, x, disabled, mezzed, hated) in [
            ("out of reach", 200.0, false, false, true),
            ("melee disabled", 2.0, true, false, true),
            // NPC::Process returns before AI_Process
            ("mezzed", 2.0, false, true, true),
            // AI_Process: `engaged` is a non-empty hate list, whatever the target
            ("a target without hate", 200.0, false, false, false),
        ] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(x, 128.0));
            if hated {
                hate(&mut s, n, c, 10);
            }
            let m = s.entity.npcs.get_mut(&n).unwrap();
            m.current_hp = 40;
            m.combat.target = Some(c);
            m.combat.melee_disabled = disabled;
            m.buffs.mezzed = mezzed;
            s.npc_melee_tick(n).await;
            assert_eq!(s.entity.npcs[&n].combat.enraged, !mezzed && hated, "{who}");
        }
    }

    /// `StartEnrage` is `Mob::AI_Process`'s, which `Bot::AI_Process` replaces: a bot under the threshold,
    /// with hate and its target in reach, never enrages.
    #[tokio::test]
    async fn a_bot_never_enrages() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(2.0, 128.0));
        hate(&mut s, n, c, 10);
        let bot = crate::bot::spells::state::tests::bot(1, &s.rules);
        let m = s.entity.npcs.get_mut(&n).unwrap();
        m.bot = Some(Box::new(bot));
        m.current_hp = 40;
        m.combat.target = Some(c);
        s.npc_melee_tick(n).await;
        assert!(!s.entity.npcs[&n].combat.enraged);
    }

    /// mob_ai.cpp:1945: with NPC:LiveLikeEnrage only a client's or bot's pet (not a charmed one) or
    /// swarm pet enrages. Before, a charmed pet and an NPC's pet enraged too and a swarm pet did not.
    #[tokio::test]
    async fn live_like_enrage_is_for_the_pets_of_players() {
        use crate::pets::pet_type;
        let cases = [
            ("no owner", false),
            ("client pet", true),
            ("charmed", false),
            ("npc pet", false),
            ("swarm", true),
            ("bot pet", true),
        ];
        for (who, enrages) in cases {
            let mut s = server_with_zone(&[]);
            s.rules.set("NPC:LiveLikeEnrage", "true");
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let other = add_npc(&mut s, 50, 100, "", npc_at(9.0, 0.0));
            let n = add_npc(&mut s, 50, 100, "2,1,50,5000,20000", npc_at(2.0, 128.0));
            hate(&mut s, n, c, 10);
            let m = s.entity.npcs.get_mut(&n).unwrap();
            m.current_hp = 40;
            let pet = |owner, kind| Some(crate::pets::PetState::new(owner, vec![], kind, 0, 0));
            match who {
                "client pet" => m.pet = pet(c, pet_type::NORMAL),
                "charmed" => m.pet = pet(c, pet_type::CHARMED),
                "npc pet" => m.pet = pet(other, pet_type::NORMAL),
                "bot pet" => {
                    m.pet = pet(other, pet_type::NORMAL);
                    let row = eq_db_repos::tables::bot_data::BotData::default();
                    let bot = crate::bot::spawn::bot_from_data(&row, None).bot;
                    s.entity.npcs.get_mut(&other).unwrap().bot = bot;
                }
                "swarm" => {
                    m.swarm = Some(crate::pet_kinds::SwarmInfo {
                        owner: c,
                        owner_bonus: Default::default(),
                        duration: crate::timer::Timer::disabled(),
                        target: 0,
                    })
                }
                _ => {}
            }
            s.npc_engaged_start(n);
            assert_eq!(s.entity.npcs[&n].combat.enraged, enrages, "{who}");
        }
    }

    #[tokio::test]
    async fn an_enraged_npc_ripostes_every_frontal_attack() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        s.melee_swing(c, n, eq_formulas::combat::SLOT_PRIMARY).await;
        let hits = damage_packets(&mut s, c);
        assert!(
            hits.iter()
                .any(|h| h.source == c && i64::from(h.damage as i32) == DMG_RIPOSTED)
        );
    }

    /// SE_SkillAttack is `DoMeleeSkillAttackDmg` with `can_riposte` false (spell_effects.cpp:2444): its hit is a ranged-hand one, which an enraged
    /// NPC does not riposte; the same kick as a special attack (the primary hand) is riposted.
    #[tokio::test]
    async fn a_skill_attack_spell_is_not_riposted() {
        let kick_spell = {
            let mut k = crate::spell_effects::tests::spell(5200, 193, 30, 0, true);
            k.formula.skill = sk::KICK as i32;
            k
        };
        for as_spell in [false, true] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            s.entity.npcs.get_mut(&n).unwrap().combat.enraged = true;
            s.rules.set("Combat:UseLiveRiposteMechanics", "true");
            s.entity.clients.get_mut(&c).unwrap().combat.target = Some(n);
            if as_spell {
                s.spells.insert_for_test(kick_spell.clone());
                let mob = s.spell_mob(c).unwrap();
                s.land_spell(c, n, &mob, &kick_spell).await;
            } else {
                s.do_special_attack_damage(c, n, sk::KICK, 30, 1, -1, 0)
                    .await;
            }
            let riposted = damage_packets(&mut s, c)
                .iter()
                .any(|h| h.source == c && i64::from(h.damage as i32) == DMG_RIPOSTED);
            assert_eq!(riposted, !as_spell, "as a spell {as_spell}");
        }
    }

    #[tokio::test]
    async fn hate_ages_out_and_far_away_entries_go_after_two_checks() {
        let mut s = server_with_zone(&[]);
        s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 200;
        let near = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let far = add_client(&mut s, class::WARRIOR, 50, [900.0, 0.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        hate(&mut s, n, near, 10);
        hate(&mut s, n, far, 10);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(near);
        // the cleanup runs every 6 s: the first sighting out of range counts, the second removes
        crate::timer::set_for_test(10_000 + 6_100);
        s.npc_engaged_upkeep(n);
        assert!(s.entity.npcs[&n].combat.hate.contains(far));
        crate::timer::set_for_test(10_000 + 12_200);
        s.npc_engaged_upkeep(n);
        assert!(!s.entity.npcs[&n].combat.hate.contains(far));
        assert!(s.entity.npcs[&n].combat.hate.contains(near));
        // ten minutes of silence takes the rest and ends the fight
        crate::timer::set_for_test(10_000 + 700_000);
        s.npc_engaged_upkeep(n);
        assert!(s.entity.npcs[&n].combat.hate.is_empty());
        assert_eq!(s.entity.npcs[&n].combat.target, None);
    }

    #[tokio::test]
    async fn leash_returns_to_the_spawn_point_and_wipes_the_fight_tether_only_moves() {
        let mut s = server_with_zone(&[]);
        s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 10_000;
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let leashed = add_npc(&mut s, 50, 100, "32,1,50", npc_at(2.0, 0.0));
        let tethered = add_npc(&mut s, 50, 100, "33,1,50", npc_at(2.0, 0.0));
        for n in [leashed, tethered] {
            let npc = s.entity.npcs.get_mut(&n).unwrap();
            npc.spawn_point = [0.0, 0.0, 3.0, 0.0];
            npc.position = [200.0, 0.0, 3.0, 0.0];
            npc.guard_point = [5.0, 5.0, 3.0, 0.0];
            npc.current_hp = 10;
            npc.combat.target = Some(c);
            hate(&mut s, n, c, 10);
        }
        // whoever targets it is told its health comes back (`RestoreHealth` sends the update)
        s.entity.clients.get_mut(&c).unwrap().combat.target = Some(leashed);
        clear(&mut s, c);
        s.npc_engaged_upkeep(leashed);
        assert!(has_op(&s, c, OP_MobHealth));
        let l = &s.entity.npcs[&leashed];
        assert_eq!(&l.position[..2], &[0.0, 0.0]);
        assert_eq!(l.guard_point[..2], [0.0, 0.0], "the guard spot too");
        assert_eq!(l.current_hp, 100);
        assert!(l.combat.hate.is_empty());
        assert_eq!(l.combat.target, None);
        s.npc_engaged_upkeep(tethered);
        let t = &s.entity.npcs[&tethered];
        assert_eq!(&t.position[..2], &[0.0, 0.0]);
        assert_eq!(t.guard_point[..2], [0.0, 0.0], "the guard spot too");
        assert_eq!(t.current_hp, 10);
        assert!(t.combat.hate.contains(c));
    }

    /// The leash and the tether come after `if (IsCasting()) return;` (mob_ai.cpp:973): a casting NPC past its leash does not reset
    /// in the middle of the cast; and the think timer is asked (and restarted) before that return, so the NPC does not act on the
    /// very next pass after its cast.
    #[tokio::test]
    async fn a_casting_npc_past_its_leash_waits_and_its_think_timer_runs() {
        let mut s = server_with_zone(&[]);
        s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 10_000;
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100, "32,1,50", npc_at(2.0, 0.0));
        let npc = s.entity.npcs.get_mut(&n).unwrap();
        npc.spawn_point = [0.0, 0.0, 3.0, 0.0];
        npc.position = [200.0, 0.0, 3.0, 0.0];
        npc.current_hp = 10;
        npc.combat.target = Some(c);
        npc.mob.casting.active = Some(crate::spells::Cast::npc(
            Arc::new(crate::spell_effects::tests::spell(5303, 193, 1, 0, true)),
            c,
            30_000,
            0,
            0,
        ));
        hate(&mut s, n, c, 10);
        s.npc_engaged_upkeep(n);
        let l = &s.entity.npcs[&n];
        assert_eq!(l.position[0], 200.0, "not leashed mid-cast");
        assert!(l.combat.hate.contains(c));
        // the think timer: due, asked by the pass, and running again after it
        crate::timer::set_for_test(crate::timer::current_time() + 10_000);
        assert!(s.entity.npcs[&n].ai_think_timer.enabled());
        s.npc_process_all().await;
        assert!(
            !s.entity.npcs.get_mut(&n).unwrap().ai_think_timer.check(),
            "the casting return came after the think timer was asked"
        );
    }

    #[tokio::test]
    async fn summon_pulls_the_target_to_the_npc_or_the_npc_to_its_target() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
        // level 2 summon: the NPC goes to its target
        let n = add_npc(&mut s, 50, 100, "1,2", NEAR);
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 50;
        hate(&mut s, n, c, 10);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        assert!(!s.hate_summon(n));
        assert_eq!(&s.entity.npcs[&n].position[..2], &[0.0, 300.0]);
        // it said its line
        assert!(has_op(&s, c, OP_SpecialMesg));
        // the 6 s timer is running
        s.entity.npcs.get_mut(&n).unwrap().position = NEAR;
        assert!(!s.hate_summon(n));
        assert_eq!(&s.entity.npcs[&n].position[..2], &[0.0, 0.0]);
        // level 1: the client is moved to the NPC (a same-zone move)
        let m = add_npc(&mut s, 50, 100, "1,1", NEAR);
        s.entity.npcs.get_mut(&m).unwrap().current_hp = 50;
        hate(&mut s, m, c, 10);
        s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(c);
        assert!(s.hate_summon(m));
        assert!(has_op(&s, c, OP_RequestClientZoneChange));
        // a healthy NPC does not summon
        let h = add_npc(&mut s, 50, 100, "1,2", NEAR);
        hate(&mut s, h, c, 10);
        s.entity.npcs.get_mut(&h).unwrap().combat.target = Some(c);
        assert!(!s.hate_summon(h));
        assert_eq!(&s.entity.npcs[&h].position[..2], &[0.0, 0.0]);
    }

    /// `EntityList::FleeAllyCount` leaves out a charmed pet only (`IsCharmedPet`, aggro.cpp:650-653): the pet of a player is an ally
    /// of the same race.
    #[tokio::test]
    async fn only_a_charmed_pet_is_no_flee_ally() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
        let skipped = add_npc(&mut s, 50, 100, "", NEAR);
        let _plain = add_npc(&mut s, 50, 100, "", NEAR);
        assert_eq!(s.flee_ally_count(skipped), 1);
        for (pet_type, counted) in [
            (crate::pets::pet_type::NORMAL, 2),
            (crate::pets::pet_type::CHARMED, 1),
        ] {
            let mut s2 = server_with_zone(&[]);
            let _ = add_client(&mut s2, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
            let skipped = add_npc(&mut s2, 50, 100, "", NEAR);
            let _plain = add_npc(&mut s2, 50, 100, "", NEAR);
            // a bot is no entry of the NPC list
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 7,
                owner_id: 1,
                name: "Botty".into(),
                race: 1,
                class_: 1,
                level: 50,
                ..Default::default()
            };
            let mut bot = crate::bot::spawn::bot_from_data(&row, None);
            bot.position = NEAR;
            // in reach and of the skipped NPC's race, so that only being a bot keeps it out of the count
            let skipped_race = s2.entity.npcs[&skipped].npc_type.race;
            let t = std::sync::Arc::make_mut(&mut bot.npc_type);
            (t.race, t.aggroradius) = (skipped_race, 70);
            s2.add_bot(bot);
            // and a merc that would count the same way
            let merc = add_npc(&mut s2, 50, 100, "", NEAR);
            s2.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::default());
            let pet = add_npc(&mut s2, 50, 100, "", NEAR);
            s2.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
                c,
                b"Owner".to_vec(),
                pet_type,
                0,
                0,
            ));
            assert_eq!(s2.flee_ally_count(skipped), counted, "pet type {pet_type}");
        }
    }

    /// `Mob::HateSummon`: a charmed NPC does not summon (mob.cpp:4824); the level 1 line ends in a space and the level 2 line does
    /// not; the NPC that walks to its target (level 2) saves the place as its guard spot, and so does the NPC target a level 1
    /// summon pulls, unless it is a client's pet (mob.cpp:4888-4899).
    #[tokio::test]
    async fn hate_summon_is_off_for_a_charmed_npc_and_keeps_its_lines_and_guard_spots() {
        let line = |s: &Server, c: u16| {
            let out = &s.entity.clients[&c].outbox;
            let (_, p) = out.iter().find(|(op, _)| *op == OP_SpecialMesg).unwrap();
            let at = p
                .windows(10)
                .position(|w| w == b"You will n")
                .expect("the line");
            let end = p[at..].iter().position(|&b| b == 0).unwrap();
            String::from_utf8_lossy(&p[at..at + end]).into_owned()
        };
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
        let hurt = |s: &mut Server, abilities: &str| {
            let n = add_npc(s, 50, 100, abilities, NEAR);
            s.entity.npcs.get_mut(&n).unwrap().current_hp = 50;
            hate(s, n, c, 10);
            s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
            n
        };
        // charmed
        let n = hurt(&mut s, "1,2");
        s.entity.npcs.get_mut(&n).unwrap().pet = Some(crate::pets::PetState::new(
            c,
            b"Owner".to_vec(),
            crate::pets::pet_type::CHARMED,
            0,
            0,
        ));
        assert!(!s.hate_summon(n));
        assert_eq!(&s.entity.npcs[&n].position[..2], &[0.0, 0.0], "it stays");
        assert!(!has_op(&s, c, OP_SpecialMesg));
        // level 2: the line, and the guard spot where it went
        let n = hurt(&mut s, "1,2");
        assert!(!s.hate_summon(n));
        assert!(line(&s, c).ends_with("!'"), "{:?}", line(&s, c));
        assert_eq!(s.entity.npcs[&n].guard_point[..3], [0.0, 300.0, 3.0]);
        clear(&mut s, c);
        // level 1: the line
        let m = hurt(&mut s, "1,1");
        assert!(s.hate_summon(m));
        assert!(line(&s, c).ends_with("!' "), "{:?}", line(&s, c));
        // level 1 on an NPC: its guard spot moves with it, but not a client's pet's
        for (pet, swarm, moved) in [
            (false, false, true),
            (true, false, false),
            (false, true, true),
        ] {
            let target = add_npc(&mut s, 50, 100, "", [100.0, 100.0, 3.0, 0.0]);
            if swarm {
                // a swarm pet is no `IsPet()`: its guard spot moves with it
                s.entity.npcs.get_mut(&target).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                    owner: c,
                    owner_bonus: Default::default(),
                    duration: crate::timer::Timer::new(60_000),
                    target: 0,
                });
                s.entity.npcs.get_mut(&target).unwrap().pet = Some(crate::pets::PetState::new(
                    c,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::SWARM,
                    0,
                    0,
                ));
            }
            if pet {
                s.entity.npcs.get_mut(&target).unwrap().pet = Some(crate::pets::PetState::new(
                    c,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::NORMAL,
                    0,
                    0,
                ));
            }
            let m = add_npc(&mut s, 50, 100, "1,1", NEAR);
            s.entity.npcs.get_mut(&m).unwrap().current_hp = 50;
            hate(&mut s, m, target, 10);
            s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(target);
            assert!(s.hate_summon(m));
            let t = &s.entity.npcs[&target];
            assert!(t.position[..2] != [100.0, 100.0], "it was pulled");
            assert_eq!(
                t.guard_point[..2] == t.position[..2],
                moved,
                "pet {pet} swarm {swarm}"
            );
        }
    }

    /// `Combat:SummonImmunitySeconds` (hook): a pulled client cannot be pulled again until the window ends;
    /// stock (hook 0) has no window.
    #[tokio::test]
    async fn a_summoned_client_is_immune_for_the_hook_seconds() {
        struct Ten;
        impl crate::hooks::ZoneHooks for Ten {
            fn summon_immunity_seconds(&self, _z: &Server) -> u32 {
                10
            }
        }
        let pull = |s: &mut Server, c: u16| {
            let m = add_npc(s, 50, 100, "1,1", NEAR);
            s.entity.npcs.get_mut(&m).unwrap().current_hp = 50;
            hate(s, m, c, 10);
            s.entity.npcs.get_mut(&m).unwrap().combat.target = Some(c);
            s.hate_summon(m)
        };
        for (hook, second, third) in [(false, true, true), (true, false, true)] {
            let mut s = server_with_zone(&[]);
            let t0 = crate::timer::current_time();
            if hook {
                s.hooks = Arc::new(Ten);
            }
            let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
            assert!(pull(&mut s, c), "the first summon works");
            crate::timer::set_for_test(t0 + 5000);
            assert_eq!(pull(&mut s, c), second, "5 s later (hook {hook})");
            crate::timer::set_for_test(t0 + 11_000);
            assert_eq!(pull(&mut s, c), third, "11 s later (hook {hook})");
        }
    }

    /// AI_Process: an NPC with DisableMelee still summons a target out of its reach (`HateSummon` is tried before
    /// the ranged attack, melee or not).
    #[tokio::test]
    async fn a_summoner_that_does_not_melee_still_summons() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, [0.0, 300.0, 3.0, 0.0]);
        let n = add_npc(&mut s, 50, 100, "1,1^39,1", NEAR);
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 50;
        hate(&mut s, n, c, 10);
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        s.npc_melee_tick(n).await;
        assert!(has_op(&s, c, OP_RequestClientZoneChange));
    }

    /// Lua `Mob:DoArcheryAttackDmg(other, nil, nil, 50)` / `DoThrowingAttackDmg(other, nil, nil, 50)`: a
    /// ranged hit of that weapon damage lands (archery or throwing skill). Before, both calls were nil.
    #[tokio::test]
    async fn a_script_shoots_and_throws_with_a_weapon_damage() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        for throwing in [false, true] {
            let shot = ScriptShot {
                throwing,
                range_id: 0,
                ammo_id: 0,
                weapon_damage: 50,
                chance_mod: 10_000,
                focus: 0,
                disable_procs: false,
            };
            s.quest_ranged_attack_dmg(n, c, shot).await;
            let want = if throwing { sk::THROWING } else { sk::ARCHERY } as u8;
            assert!(
                damage_packets(&mut s, c)
                    .iter()
                    .any(|h| h.source == n && h.r#type == want),
                "throwing {throwing}"
            );
        }
    }

    /// `Mob::GetWeaponDamage` against a magic-only target (attack.cpp:1167): the bare hands of a monk of level 30
    /// hit it, asked through `has_class` for a client. Before, a client whose class mask holds monk besides its
    /// class did nothing.
    #[test]
    fn a_monk_in_the_class_mask_hits_a_magic_only_target() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 30, NEAR);
        let against = Mob {
            special: {
                let mut x = Mob::default().special;
                x[spec::MELEE_IMMUNITY_EXCEPT_MAGICAL] = 1;
                x
            },
            ..Mob::default()
        };
        assert_eq!(s.weapon_damage_against(c, &against, None, false), 0);
        s.entity.clients.get_mut(&c).unwrap().class_mask =
            (1 << class::WARRIOR) | (1 << class::MONK);
        assert!(s.weapon_damage_against(c, &against, None, false) > 0);
    }

    /// The shot of a script asks the target's `dead` flag, not its `HasDied()` (special_attacks.cpp:1020-1022, 1624-1626), for any shooter:
    /// an NPC at 0 hit points is hit, and goes (it was attackable, and its death was kept by a script).
    #[tokio::test]
    async fn a_scripts_shot_at_an_npc_at_0_hit_points_kills_it() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().current_hp = 0;
        let shot = ScriptShot {
            throwing: false,
            range_id: 0,
            ammo_id: 0,
            weapon_damage: 50,
            chance_mod: 10_000,
            focus: 0,
            disable_procs: false,
        };
        s.quest_ranged_attack_dmg(c, n, shot).await;
        assert!(!s.entity.npcs.contains_key(&n));
    }

    /// Lua `NPC:DoClassAttacks(target)`: the NPC kicks or bashes once the class attack timer is up. Before, the
    /// call was nil.
    #[tokio::test]
    async fn a_script_makes_an_npc_do_its_class_attacks() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        crate::timer::set_for_test(10_000 + 1_100);
        s.quest_act_npc(n, eq_quest_lua::NpcOp::DoClassAttacks(u32::from(c)))
            .await;
        assert!(damage_packets(&mut s, c).iter().any(|h| h.source == n));
    }

    /// `NPC::SetAttackTimer` (attack.cpp:6727) disables the off hand timer of an NPC with a two hander (`HasTwoHanderEquipped`),
    /// unless it has the quadruple attack. Before, the off hand ran with a two hander in the primary slot.
    #[tokio::test]
    async fn an_npc_with_a_two_hander_has_no_off_hand_timer() {
        for (item_type, special, off_hand) in [
            (0, "", true),
            (1, "", false),
            (4, "", false),
            (35, "", false),
            (1, "7,1", true),
        ] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, special, npc_at(2.0, 128.0));
            let npc = s.entity.npcs.get_mut(&n).unwrap();
            npc.combat.target = Some(c);
            npc.equipment[13] = Some(test_item(1, |d| d.ItemType = item_type));
            s.npc_melee_tick(n).await;
            assert_eq!(
                s.entity.npcs[&n].combat.timers.secondary.enabled(),
                off_hand,
                "type {item_type} '{special}'"
            );
        }
    }

    /// `ProcessAttackRounds` in a rampage reaches `Mob::DoOffHandAttackRounds` (attack.cpp:6946), where a weapon in the secondary
    /// slot opens the off hand like the DualWield ability. Before, a rampage used the off hand only with the ability.
    #[tokio::test]
    async fn an_npcs_rampage_swings_its_off_hand_weapon() {
        let mut swings = [0; 2];
        for (i, armed) in [false, true].into_iter().enumerate() {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            if armed {
                s.entity.npcs.get_mut(&n).unwrap().equipment[14] =
                    Some(test_item(1, |d| d.Damage = 1));
            }
            s.npc_attack_rounds(n, c, extra_options(&[0; 9], false, Special::Rampage), true)
                .await;
            swings[i] = damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == n)
                .count();
        }
        assert_eq!(swings[1], swings[0] + 1, "{swings:?}");
    }

    /// `Class::WarriorGM` (20) shares the warrior's case in `NPC::DoClassAttacks` (special_attacks.cpp:1948). Before, a
    /// guildmaster made no class attack.
    #[tokio::test]
    async fn a_guildmaster_warrior_kicks_or_bashes() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().class_ = 20;
        crate::timer::set_for_test(10_000 + 1_100);
        s.npc_class_attacks(n, c).await;
        assert!(damage_packets(&mut s, c).iter().any(|h| h.source == n));
    }

    /// `Class::BerserkerGM` (35) shares the berserker's case, but only `Class::Berserker` rolls for more rounds of
    /// frenzy (special_attacks.cpp:1981-1988). Every scripted roll here passes.
    #[tokio::test]
    async fn a_guildmaster_berserker_makes_one_frenzy_round() {
        for (npc_class, rounds) in [(class::BERSERKER, 3), (35, 1)] {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            let npc = s.entity.npcs.get_mut(&n).unwrap();
            npc.class_ = npc_class;
            npc.combat.target = Some(c);
            crate::timer::set_for_test(10_000 + 1_100);
            s.npc_class_attacks(n, c).await;
            let made = damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == n)
                .count();
            assert_eq!(made, rounds, "class {npc_class}");
        }
    }

    /// `AreaRampage` reaches the off hand too (`ProcessAttackRounds`), where a secondary weapon opens it. Before, only the
    /// DualWield ability did.
    #[tokio::test]
    async fn an_npcs_area_rampage_swings_its_off_hand_weapon() {
        let mut swings = [0; 2];
        for (i, armed) in [false, true].into_iter().enumerate() {
            let mut s = server_with_zone(&[]);
            let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
            let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
            let npc = s.entity.npcs.get_mut(&n).unwrap();
            npc.combat.hate.add(c, 10, 0);
            npc.combat.target = Some(c);
            if armed {
                npc.equipment[14] = Some(test_item(1, |d| d.Damage = 1));
            }
            s.npc_area_rampage(n, [0; 9]).await;
            swings[i] = damage_packets(&mut s, c)
                .iter()
                .filter(|h| h.source == n)
                .count();
        }
        assert!(swings[1] > swings[0], "{swings:?}");
    }

    #[tokio::test]
    async fn npc_class_attacks_kick_or_bash_on_their_own_timer() {
        let mut s = server_with_zone(&[]);
        let c = add_client(&mut s, class::WARRIOR, 50, NEAR);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 128.0));
        s.entity.npcs.get_mut(&n).unwrap().combat.target = Some(c);
        // the class attack timer starts at one second
        s.npc_class_attacks(n, c).await;
        assert!(damage_packets(&mut s, c).is_empty());
        crate::timer::set_for_test(10_000 + 1_100);
        s.npc_class_attacks(n, c).await;
        let types: Vec<u8> = damage_packets(&mut s, c)
            .iter()
            .filter(|h| h.source == n)
            .map(|h| h.r#type)
            .collect();
        assert!(!types.is_empty());
        assert!(types.iter().all(|&t| t == 30 || t == 10), "{types:?}");
        // the next one waits for the reuse time
        clear(&mut s, c);
        s.npc_class_attacks(n, c).await;
        assert!(damage_packets(&mut s, c).is_empty());
    }

    /// A rogue who hides without attacking while an NPC hates them evades: the NPC keeps 40-70 percent of its
    /// hate (at least 100). The scripted rolls draw the lowest values: 40 percent, and a roll under the skill.
    #[tokio::test]
    async fn a_rogue_evades_with_the_hide_key() {
        let mut s = server_with_zone(&[]);
        let rogue = add_client(&mut s, class::ROGUE, 50, NEAR);
        give_skill(&mut s, rogue, sk::HIDE, 100, 200);
        let n = add_npc(&mut s, 50, 100_000, "", npc_at(2.0, 0.0));
        hate(&mut s, n, rogue, 1000);
        target(&mut s, rogue, n);
        s.handle_hide_sneak(rogue, false, &[]).await;
        assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(rogue), 400);
        assert!(
            s.entity.clients[&rogue]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(4).any(|w| w == EVADE_SUCCESS.to_le_bytes()))
        );
        // little hate: the floor of 100
        crate::timer::set_for_test(100_000);
        s.entity
            .npcs
            .get_mut(&n)
            .unwrap()
            .combat
            .hate
            .set_hate(rogue, 120);
        s.handle_hide_sneak(rogue, false, &[]).await;
        assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(rogue), 100);
        // attacking: no evade
        crate::timer::set_for_test(200_000);
        s.entity
            .npcs
            .get_mut(&n)
            .unwrap()
            .combat
            .hate
            .set_hate(rogue, 1000);
        s.entity.clients.get_mut(&rogue).unwrap().combat.auto_attack = true;
        s.handle_hide_sneak(rogue, false, &[]).await;
        assert_eq!(s.entity.npcs[&n].combat.hate.hate_of(rogue), 1000);
    }

    /// `Handle_OP_Hide` and `Handle_OP_Sneak`: a skill of 0 does nothing, whatever the class cap. Before, a
    /// class that could have the skill hid and sneaked untrained, and skilled up from 0.
    #[tokio::test]
    async fn an_untrained_rogue_cannot_hide_or_sneak() {
        let mut s = server_with_zone(&[]);
        let rogue = add_client(&mut s, class::ROGUE, 50, NEAR);
        give_skill(&mut s, rogue, sk::HIDE, 0, 200);
        give_skill(&mut s, rogue, sk::SNEAK, 0, 200);
        s.handle_hide_sneak(rogue, false, &[]).await;
        s.handle_hide_sneak(rogue, true, &[]).await;
        let c = &s.entity.clients[&rogue];
        assert!(!c.combat.hidden && !c.combat.sneaking);
        assert!(c.outbox.is_empty(), "{:?}", c.outbox);
    }

    #[test]
    fn backstab_flow_fits_a_1mb_stack() {
        crate::itest::small_stack(
            1 << 20,
            a_rogue_backstabs_from_behind_with_a_piercer_and_swings_normally_from_the_front,
        );
    }

    #[test]
    fn archery_flow_fits_a_1mb_stack() {
        crate::itest::small_stack(
            1 << 20,
            archery_shoots_in_range_consumes_an_arrow_and_obeys_the_ranged_timer,
        );
    }
}

#[cfg(test)]
mod attack_allowed_tests {
    use std::sync::Arc;

    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::pets::PetState;
    use crate::{Server, itest};

    fn add_client(s: &mut Server, name: &[u8]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.to_vec();
        c.level = 10;
        c.current_hp = 100;
        c.max_hp = 100;
        s.entity.add_client(c)
    }

    fn add_npc(s: &mut Server, id: u16, owner: Option<u16>) {
        let t = NpcType {
            max_hp: 100,
            current_hp: 100,
            level: 10,
            ..Default::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        n.id = id;
        n.current_hp = 100;
        n.pet = owner.map(|o| PetState::new(o, b"Owner".to_vec(), 0, 0, 0));
        s.entity.npcs.insert(id, n);
    }

    /// F-CMB-1: players may fight monsters, not another player's pet (nor their own).
    #[test]
    fn a_players_pet_is_not_a_legal_target_for_players() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let a = add_client(&mut s, b"Attacker");
        let b = add_client(&mut s, b"Owner");
        add_npc(&mut s, 900, None);
        add_npc(&mut s, 901, Some(b));
        assert!(s.attack_allowed(a, 900), "a monster");
        assert!(!s.attack_allowed(a, 901), "somebody else's pet");
        assert!(!s.attack_allowed(b, 901), "your own pet");
        // the monster may attack the pet
        assert!(s.attack_allowed(900, 901));
    }

    fn helps(s: &Server, a: u16, b: u16) -> bool {
        s.pvp_spell_allowed(a, b, false) != Some(false)
    }

    /// The IsAttackAllowed / IsBeneficialAllowed matrix for players: the PVP flag, a duel, pets.
    #[test]
    fn pvp_flags_and_duels_decide_player_fights() {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        let a = add_client(&mut s, b"Alpha");
        let b = add_client(&mut s, b"Bravo");
        add_npc(&mut s, 901, Some(b));
        add_npc(&mut s, 902, Some(a));
        let flag =
            |s: &mut Server, id: u16, on: u8| s.entity.clients.get_mut(&id).unwrap().pp.pvp = on;
        // neither flagged: no fight, no pet fight, helping is fine (flags match)
        assert!(!s.attack_allowed(a, b) && !s.attack_allowed(b, a));
        assert!(!s.attack_allowed(a, 901));
        assert!(helps(&s, a, b));
        // one flagged: still no fight, no help
        flag(&mut s, a, 1);
        assert!(!s.attack_allowed(a, b) && !s.attack_allowed(b, a));
        assert!(!helps(&s, a, b) && !helps(&s, b, a));
        // both flagged: they fight, and so do their pets, but never a player and their own pet
        flag(&mut s, b, 1);
        assert!(s.attack_allowed(a, b) && s.attack_allowed(b, a));
        assert!(s.attack_allowed(a, 901) && s.attack_allowed(902, b) && s.attack_allowed(902, 901));
        assert!(!s.attack_allowed(a, 902) && !s.attack_allowed(901, b));
        assert!(helps(&s, a, b) && helps(&s, b, a));
        // a corpse-bound / dead target is never allowed
        s.entity.clients.get_mut(&b).unwrap().combat.dead = true;
        assert!(!s.attack_allowed(a, b));
        s.entity.clients.get_mut(&b).unwrap().combat.dead = false;
        // a duel needs both ends to agree, each naming the other
        flag(&mut s, a, 0);
        flag(&mut s, b, 0);
        let duel = |s: &mut Server, id: u16, with: u16, on: bool| {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.dueling = on;
            c.duel_target = with;
        };
        duel(&mut s, a, b, true);
        assert!(!s.attack_allowed(a, b), "only one side agreed");
        duel(&mut s, b, 99, true);
        assert!(!s.attack_allowed(a, b), "b duels somebody else");
        duel(&mut s, b, a, true);
        assert!(s.attack_allowed(a, b) && s.attack_allowed(b, a));
        flag(&mut s, a, 1);
        assert!(helps(&s, a, b), "dueling players may help each other");
        duel(&mut s, a, 0, false);
        assert!(!s.attack_allowed(a, b));
    }
}

#[cfg(test)]
mod slow_skill_save {
    use mysql_async::prelude::Queryable;

    /// A skill-up does not wait for its row.
    #[tokio::test]
    async fn a_slow_skill_save_does_not_hold_the_zone() {
        crate::itest::with_scratch(&[("character_skills", "id = 0")], |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            let table = db.t("character_skills");
            let mut lock = db.conn().await.unwrap();
            lock.query_drop(format!("LOCK TABLES {table} WRITE"))
                .await
                .unwrap();
            s.skill_saves.push((4244, 1, 7));
            tokio::time::timeout(std::time::Duration::from_secs(2), s.flush_skill_saves())
                .await
                .expect("the loop does not wait for the write");
            lock.query_drop("UNLOCK TABLES").await.unwrap();
            s.writer.flush(4244).await.unwrap();
            let rows = db
                .raw(&format!("SELECT value FROM {table} WHERE id = 4244"))
                .await;
            assert_eq!(rows[0][0].as_deref(), Some(b"7".as_slice()));
        })
        .await;
    }
}
