//! `Mob::PassCastRestriction` (spell_effects.cpp, upstream 1d9cb5c): the SpellRestriction ids of a spell's
//! `CastRestriction` (the target must pass) and of the limit value of SE_CurrentHP / SE_CurrentHPOnce and the
//! trigger effects SE_TriggerOnReqTarget 442 / SE_TriggerOnReqCaster 443 (`Mob::TryTriggerOnCastRequirement`).
//! The single condition cases are generated from the C++ switch; the cases with blocks, the ranges and the ids
//! upstream lets through unhandled ("not handled, just allow them to pass") are written out below.
//! Kept C++ quirks: `IS_NOT_ANIMAL_OR_HUMANOID` is true for everything (an `||` of two `!=`), `IS_LEVEL_ABOVE_34`
//! tests `< 34`, `IS_GIANT` is true for giants, `IS_END_OR_MANA_*` read the endurance of a non client as 0.
//! Not ported: stances, expansion locks and achievements (they pass, as upstream), `IsBot` / `IsMerc` (never).

use crate::Server;

const SPELL_PACT_OF_HATE_RECOURSE: u16 = 40375;
const SPELL_INCENDIARY_OOZE_BUFF: u16 = 32513;
const SPELLGROUP_FRENZIED_BURNOUT: i32 = 2754;
const SPELLGROUP_ILLUSION_OF_GRANDEUR: i32 = 38603;
const SPELLGROUP_ROGUES_FURY: i32 = 16861;
const SPELLGROUP_HARMONIOUS_PRECISION: i32 = 15634;
const SPELLGROUP_HARMONIOUS_EXPANSE: i32 = 15633;
const SPELLGROUP_FURIOUS_RAMPAGE: i32 = 38106;
const SPELLGROUP_SHROUD_OF_PRAYER: i32 = 41050;
const HAS_AT_LEAST_1_PET: i32 = 221;
const HAS_AT_LEAST_20_PETS: i32 = 240;
const HP_BELOW_5: i32 = 501;
const HP_BELOW_95: i32 = 519;
const BODY_UNDEFINED: i32 = 600;
const BODY_MURAMITE: i32 = 634;
const RACE_FIRST_CUSTOM: i32 = 10000;
const RACE_LAST_CUSTOM: i32 = 11000;

/// What the restrictions read of a mob.
#[derive(Clone, Debug, Default)]
pub(crate) struct RMob {
    pub body: u8,
    pub race: u16,
    pub class: u8,
    pub level: u8,
    pub gender: u8,
    pub hp_ratio: f32,
    pub mana_ratio: f32,
    pub end_percent: i32,
    pub client: bool,
    pub on_horse: bool,
    pub raid_target: bool,
    pub engaged: bool,
    /// `HasShieldEquipped() || CanThisClassDualWield()`
    pub off_hand: bool,
    /// `hate_list.GetSummonedPetCountOnHateList()`
    pub pets_on_hate: i32,
    pub spells: Vec<u16>,
    pub groups: Vec<i32>,
    /// a buff holds SE_ManaBurn
    pub mana_burn: bool,
}

impl RMob {
    fn has_spell(&self, s: u16) -> bool {
        self.spells.contains(&s)
    }
    /// Mob::HasBuffWithSpellGroup
    fn has_group(&self, g: i32) -> bool {
        self.groups.contains(&g)
    }
}

fn is_fighter_class(c: u8) -> bool {
    matches!(c, 1 | 3 | 4 | 5 | 7 | 8 | 9 | 15 | 16)
}
fn is_non_spell_fighter_class(c: u8) -> bool {
    matches!(c, 1 | 7 | 8 | 9 | 16)
}
fn is_hybrid_class(c: u8) -> bool {
    matches!(c, 3 | 4 | 5 | 8 | 15)
}
fn is_caster_class(c: u8) -> bool {
    matches!(c, 2 | 6 | 10 | 11 | 12 | 13 | 14)
}
fn is_int_caster_class(c: u8) -> bool {
    matches!(c, 11..=14)
}
fn is_wis_caster_class(c: u8) -> bool {
    matches!(c, 2 | 6 | 10)
}
fn is_plate_class(c: u8) -> bool {
    matches!(c, 1 | 2 | 3 | 5 | 8)
}

/// The cases with a block of code.
fn pass_special(value: i32, x: &RMob) -> Option<bool> {
    let pets = x.pets_on_hate;
    Some(match value {
        // the restriction ids of HAS_BETWEEN_1_TO_2 .. HAS_MORE_THAN_14_PETS_ON_HATELIST
        260 => (1..=2).contains(&pets),
        261 => (3..=5).contains(&pets),
        262 => (6..=9).contains(&pets),
        263 => (10..=14).contains(&pets),
        264 => pets > 14,
        8450 => !x.mana_burn,
        // a non client has no endurance here (upstream reads a client's out of a non client: fixed)
        49543 => {
            if is_non_spell_fighter_class(x.class) {
                x.client && x.end_percent >= 20
            } else {
                x.mana_ratio >= 20.0
            }
        }
        49545 => {
            if is_non_spell_fighter_class(x.class) {
                x.client && x.end_percent <= 10
            } else if x.mana_ratio <= 10.0 {
                true
            } else {
                is_hybrid_class(x.class) && x.client && x.end_percent <= 10
            }
        }
        49573 | 49809 => {
            if is_non_spell_fighter_class(x.class) {
                x.client && x.end_percent <= 30
            } else {
                x.mana_ratio <= 30.0
            }
        }
        _ => return None,
    })
}

pub(crate) fn pass(value: i32, x: &RMob) -> bool {
    if value <= 0 {
        return true;
    }
    if let Some(v) = pass_table(value, x) {
        return v;
    }
    if let Some(v) = pass_special(value, x) {
        return v;
    }
    if (HAS_AT_LEAST_1_PET..=HAS_AT_LEAST_20_PETS).contains(&value) {
        let needed = 1 + value - HAS_AT_LEAST_1_PET;
        if x.pets_on_hate >= needed {
            return true;
        }
    }
    if (HP_BELOW_5..=HP_BELOW_95).contains(&value) {
        let below = 5 * (1 + value - HP_BELOW_5);
        if x.hp_ratio <= below as f32 {
            return true;
        }
    }
    if (BODY_UNDEFINED..=BODY_MURAMITE).contains(&value)
        && i32::from(x.body) == value - BODY_UNDEFINED
    {
        return true;
    }
    // limit to a race: not on live, a custom range
    if (RACE_FIRST_CUSTOM..=RACE_LAST_CUSTOM).contains(&value)
        && i32::from(x.race) == value - RACE_FIRST_CUSTOM
    {
        return true;
    }
    false
}

pub(crate) fn pass_table(value: i32, x: &RMob) -> Option<bool> {
    Some(match value {
        1 => true,
        5 => x.client && !x.on_horse,
        100 => (x.body == 21) || (x.body == 1),
        101 => x.body == 26 || x.body == 30 || x.body == 32,
        102 => (x.body == 21) || (x.body == 22),
        103 => {
            (x.body == 1)
                || (x.body == 2)
                || (x.body == 4)
                || (x.body == 9)
                || (x.body == 10)
                || (x.body == 21)
                || (x.body == 5)
                || (x.body == 26)
                || (x.body == 22)
                || (x.body == 30)
                || (x.body == 34)
                || (x.body == 7)
        }
        104 => {
            (x.body == 1)
                || (x.body == 2)
                || (x.body == 4)
                || (x.body == 9)
                || (x.body == 10)
                || (x.body == 21)
                || (x.body == 22)
        }
        105 => x.body == 25,
        106 => x.body == 4,
        108 => (x.body != 21) || (x.body != 1),
        109 | 816 => (x.race == 79) || (x.race == 520),
        110 => (x.race == 111) || (x.race == 527),
        111 => (x.race == 39) || (x.race == 524) || (x.race == 617),
        112 => (x.race == 456) || (x.race == 28),
        113 => (x.race == 48) || (x.race == 455),
        114 => x.race == 526,
        115 => x.race == 522,
        116 => x.body == 3 || x.race == 453 || x.race == 523,
        117 => (x.body == 21) || (x.body == 25),
        118 => x.body == 24,
        119 | 142 => x.class == 12,
        120 => x.body == 3,
        121 => (x.body != 3) && (x.body != 24) && (x.body != 12),
        122 => (x.race == 56) || (x.race == 154),
        123 => x.body == 1,
        124 => (x.body == 3) && (x.hp_ratio < 10.0),
        125 => (x.race == 457 || x.race == 88) && (x.hp_ratio < 45.0),
        126 => (x.race == 69) && (x.hp_ratio < 10.0),
        127 => (x.class != 8) && (x.class != 9) && is_fighter_class(x.class),
        128 => x.class == 9 || x.class == 1 || x.class == 16 || x.class == 7,
        129 => is_int_caster_class(x.class),
        130 => is_hybrid_class(x.class),
        131 => x.class == 1,
        132 => x.class == 2,
        133 => x.class == 3,
        134 => x.class == 4,
        135 => x.class == 5,
        136 => x.class == 6,
        137 => x.class == 7,
        138 | 49574 => x.class == 8,
        139 => x.class == 9,
        140 => x.class == 10,
        141 => x.class == 11,
        143 => x.class == 13,
        144 => x.class == 14,
        145 => x.class == 15,
        146 => x.class == 16,
        147 => is_wis_caster_class(x.class),
        148 => (x.class != 1) && (x.class != 3) && (x.class != 5),
        150 => x.level < 100,
        190 => !x.raid_target,
        191 => x.raid_target,
        192 => x.has_group(SPELLGROUP_FRENZIED_BURNOUT),
        193 => !x.has_group(SPELLGROUP_FRENZIED_BURNOUT),
        201 => x.hp_ratio > 75.0,
        203 => x.hp_ratio <= 20.0,
        204 => x.hp_ratio <= 50.0,
        205 => x.hp_ratio <= 75.0,
        216 => !x.engaged,
        250 => x.hp_ratio <= 35.0,
        304 => {
            (x.class == 1)
                || (x.class == 8)
                || (x.class == 5)
                || (x.class == 3)
                || (x.class == 2)
                || (x.class == 4)
                || (x.class == 10)
                || (x.class == 9)
                || (x.class == 16)
        }
        350 => x.hp_ratio >= 5.0 && x.hp_ratio <= 9.0,
        351 => x.hp_ratio >= 10.0 && x.hp_ratio <= 14.0,
        352 => x.hp_ratio >= 15.0 && x.hp_ratio <= 19.0,
        353 => x.hp_ratio >= 20.0 && x.hp_ratio <= 24.0,
        354 => x.hp_ratio >= 25.0 && x.hp_ratio <= 29.0,
        355 => x.hp_ratio >= 30.0 && x.hp_ratio <= 34.0,
        356 => x.hp_ratio >= 35.0 && x.hp_ratio <= 39.0,
        357 => x.hp_ratio >= 40.0 && x.hp_ratio <= 44.0,
        358 => x.hp_ratio >= 45.0 && x.hp_ratio <= 49.0,
        359 => x.hp_ratio >= 50.0 && x.hp_ratio <= 54.0,
        360 => x.hp_ratio >= 55.0 && x.hp_ratio <= 59.0,
        398 => x.hp_ratio >= 5.0 && x.hp_ratio <= 15.0,
        399 => x.hp_ratio >= 15.0 && x.hp_ratio <= 25.0,
        400 => x.hp_ratio <= 25.0,
        401 => x.hp_ratio > 25.0 && x.hp_ratio <= 35.0,
        402 => x.hp_ratio > 35.0 && x.hp_ratio <= 45.0,
        403 => x.hp_ratio > 45.0 && x.hp_ratio <= 55.0,
        404 => x.hp_ratio > 55.0 && x.hp_ratio <= 65.0,
        405 => x.hp_ratio > 65.0 && x.hp_ratio <= 75.0,
        406 => x.hp_ratio > 75.0 && x.hp_ratio <= 85.0,
        407 => x.hp_ratio > 85.0 && x.hp_ratio <= 95.0,
        408 => x.hp_ratio > 45.0,
        409 => x.hp_ratio > 55.0,
        429 => x.mana_ratio > 10.0,
        522 => x.client && x.end_percent <= 40,
        523 => x.mana_ratio <= 40.0,
        524 => x.hp_ratio > 20.0,
        635 => (x.body != 3) && (x.body != 24),
        636 => x.body != 25,
        700 => !x.client,
        701 => x.client,
        800 => x.client && x.level > 42,
        815 => x.race == 64 || x.race == 244 || x.race == 496,
        817 => x.race == 82 || x.race == 575,
        818 => x.body == 12 || x.body == 3 || x.body == 8,
        819 => x.body != 12 && x.body != 3 && x.body != 8,
        820 => is_hybrid_class(x.class) || is_non_spell_fighter_class(x.class),
        821 => is_caster_class(x.class) || x.class == 1,
        825 => x.client && x.end_percent <= 21,
        826 => x.client && x.end_percent <= 25,
        827 => x.client && x.end_percent <= 29,
        836 => true,
        837 => false,
        839 => true,
        842 => x.body == 1 && x.level <= 84,
        843 => x.body == 1 && x.level <= 86,
        844 => x.body == 1 && x.level <= 88,
        860 => x.level <= 90,
        861 => x.level <= 92,
        862 => x.level <= 94,
        863 => x.level <= 95,
        864 => x.level <= 97,
        865 => x.level <= 99,
        869 => x.level <= 100,
        870 => x.level <= 102,
        871 => x.level <= 104,
        872 => x.level <= 105,
        873 => x.level <= 107,
        874 => x.level <= 109,
        875 => x.level <= 110,
        876 => x.level <= 112,
        877 => x.level <= 114,
        1000 => x.level >= 1 && x.level <= 75,
        1001 => x.level >= 76 && x.level <= 85,
        1002 => x.level >= 86 && x.level <= 95,
        1003 => x.level >= 96 && x.level <= 105,
        1004 => x.hp_ratio < 80.0,
        1474 => x.level < 34,
        11044 => x.client && x.gender == 0 && is_plate_class(x.class),
        11090 => x.client && x.gender == 0 && (is_caster_class(x.class) && x.class != 2),
        11209 => {
            x.client
                && x.gender == 0
                && (x.class == 15 || x.class == 16 || x.class == 7 || x.class == 4 || x.class == 9)
        }
        11210 => x.client && x.gender == 1 && is_plate_class(x.class),
        11211 => x.client && x.gender == 1 && (is_caster_class(x.class) && x.class != 2),
        11248 => {
            x.client
                && x.gender == 1
                && (x.class == 15 || x.class == 16 || x.class == 7 || x.class == 4 || x.class == 9)
        }
        16010 => x.hp_ratio > 50.0,
        510 => x.hp_ratio <= 50.0,
        27672 => x.off_hand,
        38311 => x.mana_ratio <= 20.0,
        38312 => x.mana_ratio >= 50.0,
        49326 => x.body == 24 || x.body == 3,
        49529 => is_caster_class(x.class),
        49575 => x.class != 8,
        29556 => !x.has_spell(SPELL_PACT_OF_HATE_RECOURSE),
        40297 => !x.has_group(SPELLGROUP_ROGUES_FURY),
        12519 => !x.has_group(SPELLGROUP_ILLUSION_OF_GRANDEUR),
        50003 => !x.has_group(SPELLGROUP_HARMONIOUS_PRECISION),
        50009 => !x.has_group(SPELLGROUP_HARMONIOUS_EXPANSE),
        49612 => !x.has_group(SPELLGROUP_FURIOUS_RAMPAGE),
        32339 => !x.has_group(SPELLGROUP_SHROUD_OF_PRAYER),
        847 => x.has_spell(SPELL_INCENDIARY_OOZE_BUFF),
        3 | 199 | 410 | 411 | 812 | 814 | 822 | 840 | 841 | 845 | 866 | 867 | 868 | 997 | 999
        | 2000 | 2001 | 2002 | 2010 | 2011 | 2012 | 7000 | 7001 | 7002 | 7003 | 7004 | 7005
        | 7006 | 7007 | 7008 | 7009 | 7010 | 7011 | 7012 | 7013 | 7014 | 7015 | 7016 | 7017
        | 7018 | 7019 | 7020 | 7021 | 7022 | 7023 | 7024 | 7025 | 7026 | 11260 | 11261 | 11268
        | 39281 | 42280 | 99999 => true,
        _ => return None,
    })
}

impl Server {
    /// What `PassCastRestriction` reads of the mob.
    pub(crate) fn restriction_mob(&self, id: u16) -> Option<RMob> {
        let m = self.entity.mob_ref(id)?;
        let client = self.entity.clients.get(&id);
        let npc = self.entity.npcs.get(&id);
        let (hp, max_hp) = self.mob_hp(id)?;
        // Mob::GetHPRatio: 0 with no maximum; Mob::GetManaRatio: 100 with no maximum
        let hp_ratio = if max_hp == 0 {
            0.0
        } else {
            hp as f32 / max_hp as f32 * 100.0
        };
        let (mana, max_mana) = match client {
            Some(c) => (c.mana, self.max_mana_of(id)),
            None => (m.mana, m.max_mana),
        };
        let mana_ratio = if max_mana == 0 {
            100.0
        } else {
            mana as f32 / max_mana as f32 * 100.0
        };
        let end_percent = client.map_or(0, |c| {
            if c.max_end > 0 {
                (c.endurance * 100 / c.max_end) as i32
            } else {
                0
            }
        });
        let spells: Vec<u16> = m
            .buffs
            .slots
            .iter()
            .flatten()
            .map(|b| b.row.spell_id)
            .collect();
        let groups = spells
            .iter()
            .filter_map(|&s| self.spells.get(s))
            .map(|s| s.spell_group)
            .collect();
        let mana_burn = spells
            .iter()
            .filter_map(|&s| self.spells.get(s))
            .any(|s| s.formula.effect_id.contains(&350));
        let pets_on_hate = npc.map_or(0, |n| {
            n.combat
                .hate
                .ids()
                .filter(|h| {
                    self.entity.npcs.get(h).is_some_and(|p| {
                        p.pet.is_some() || p.swarm.as_ref().is_some_and(|s| s.owner > 0)
                    })
                })
                .count() as i32
        });
        Some(RMob {
            body: m.bodytype,
            race: m.race,
            class: m.class_,
            level: m.level,
            gender: m.gender,
            hp_ratio,
            mana_ratio,
            end_percent,
            client: client.is_some(),
            on_horse: client.is_some_and(|c| c.horse_id != 0),
            raid_target: npc.is_some_and(|n| n.npc_type.raid_target),
            // a client has no hate list: IsEngaged is false for it
            engaged: npc.is_some_and(|n| !n.combat.hate.is_empty()),
            off_hand: client.is_some_and(|c| {
                crate::combat::can_dual_wield(c, &self.combat_data, &self.rules)
                    || c.items
                        .inv
                        .get(crate::procs::SLOT_SECONDARY as i16)
                        .is_some_and(|i| i.item.ItemType == 8)
            }),
            pets_on_hate,
            spells,
            groups,
            mana_burn,
        })
    }

    /// The two restriction checks of `CastSpell` (`DoCastingChecksOnCaster` for `caster_requirement_id`,
    /// `DoCastingChecksOnTarget` for `cast_restriction`): `true` when the cast is stopped. Only a client is
    /// told why (`SendCastRestrictionMessage`).
    /// Spells:InvisRequiresGroup: an invisibility spell aimed at another player works only on a member of the
    /// caster's group (or one of the same raid group); else TARGET_GROUP_MEMBER (196). True when the cast stops.
    pub(crate) fn invis_requires_group_fails(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        // IsInvisibleSpell: SE_Invisibility, InvisVsUndead, InvisVsAnimals and their 314 .. 316 forms
        let invisible = entry
            .formula
            .effect_id
            .iter()
            .any(|e| matches!(e, 12 | 28 | 29 | 314 | 315 | 316));
        if !self.rules.b("Spells:InvisRequiresGroup")
            || entry.formula.target_type == 6
            || target == caster
            || !invisible
            || !self.entity.clients.contains_key(&caster)
            || !self.entity.clients.contains_key(&target)
        {
            return false;
        }
        let (me, them) = (self.name_of(caster), self.name_of(target));
        let allowed = if let Some(g) = self.groups.get_group_by_client_name(&them) {
            self.groups
                .get_group_by_client_name(&me)
                .is_some_and(|m| m.id == g.id)
        } else if let Some(theirs) = self.raids.by_member(&them) {
            self.raids
                .by_member(&me)
                .is_some_and(|mine| theirs.group_of(&them) == mine.group_of(&me))
        } else {
            false
        };
        if !allowed && let Some(c) = self.entity.clients.get_mut(&caster) {
            // Chat::Red, TARGET_GROUP_MEMBER
            c.message_string(13, 196);
        }
        !allowed
    }

    /// The first part of `DoCastingChecksOnCaster` (spells.cpp:536-570), for the casts that do not have it of their own (a script's
    /// `CastSpell`): a stunned or mezzed caster, a feared one, a silenced one (not for a discipline), an amnesiac one casting a
    /// discipline and one under Divine Aura cast nothing, except a `cast_not_standing` spell where that is allowed.
    pub(crate) fn caster_state_stops(
        &mut self,
        caster: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        const SILENCED_STRING: u32 = 207;
        const MELEE_SILENCE: u32 = 5806;
        let stunned = if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.combat.stun.active()
        } else if let Some(n) = self.entity.npcs.get_mut(&caster) {
            n.combat.stun.active()
        } else {
            false
        };
        // `IsFeared`: under a fear spell or fleeing at low health
        let fleeing = self
            .entity
            .npcs
            .get(&caster)
            .is_some_and(|n| n.ai.flee_mode);
        let Some(b) = self.entity.mob_ref(caster).map(|m| {
            (
                m.buffs.mezzed,
                m.buffs.feared,
                m.buffs.silenced,
                m.buffs.amnesiac,
                m.buffs.divine_aura,
            )
        }) else {
            return false;
        };
        let (mezzed, feared, silenced, amnesiac, aura) = b;
        let disc = self.rules.f().is_discipline(entry.id, &entry.formula);
        let stand = entry.cast_not_standing;
        if ((stunned || mezzed) && !stand) || feared || fleeing {
            return true;
        }
        if silenced && !disc {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(13, SILENCED_STRING);
            }
            return true;
        }
        if amnesiac && disc {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message_string(13, MELEE_SILENCE);
            }
            return true;
        }
        aura && !stand
    }

    /// Mob::DoCastingChecksOnCaster: caster requirement, combat state, zone restrictions
    pub(crate) fn caster_requirement_fails(
        &mut self,
        caster: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        // CastSpell runs DoCastingChecksOnCaster, then DoCastingChecksZoneRestrictions (a client only), here
        // so that the cast flows, which run on small stacks, do not grow
        self.caster_requirement_stops(caster, entry) || self.zone_restrictions_fail(caster, entry)
    }

    pub(crate) fn caster_requirement_stops(
        &mut self,
        caster: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        if entry.caster_requirement == 0
            || self.pass_cast_restriction(caster, entry.caster_requirement)
        {
            return self.combat_state_stops(caster, entry);
        }
        let disc = self.rules.f().is_discipline(entry.id, &entry.formula);
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message(
                13,
                &cast_restriction_message(entry.caster_requirement, false, disc),
            );
        }
        true
    }

    /// `DoCastingChecksOnTarget`, the same two fields for a detrimental spell: the state of the target
    /// counts. "Your target looks unaffected." (SPELL_NO_EFFECT 268)
    pub(crate) fn target_combat_state_stops(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        let in_combat = entry.extra.ints.in_combat != 0;
        let out_of_combat = entry.extra.ints.out_of_combat != 0;
        if in_combat == out_of_combat || entry.is_beneficial() {
            return false;
        }
        let fighting = match self.entity.clients.get(&target) {
            Some(c) => c.vitals.aggro_count > 0,
            None => match self.entity.npcs.get(&target) {
                Some(n) => n.is_engaged(),
                None => return false,
            },
        };
        if fighting == in_combat {
            return false;
        }
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(13, 268);
        }
        true
    }

    /// `DoCastingChecksOnCaster`, the fields `can_cast_in_combat` and `can_cast_out_of_combat`
    /// (`spells_new.InCombat`, `OutofCombat`): a beneficial spell that has only one of them is stopped
    /// in the other state. A player is in combat while an NPC hates it (`GetAggroCount`), an NPC while it
    /// is engaged. The caster is told (NO_CAST_IN_COMBAT 9190, NO_CAST_OUT_OF_COMBAT 9191, for a
    /// discipline NO_ABILITY_IN_COMBAT 9192, NO_ABILITY_OUT_OF_COMBAT 9194).
    fn combat_state_stops(&mut self, caster: u16, entry: &crate::spell_data::SpellData) -> bool {
        let in_combat = entry.extra.ints.in_combat != 0;
        let out_of_combat = entry.extra.ints.out_of_combat != 0;
        if in_combat == out_of_combat || !entry.is_beneficial() {
            return false;
        }
        let fighting = match self.entity.clients.get(&caster) {
            Some(c) => c.vitals.aggro_count > 0,
            None => match self.entity.npcs.get(&caster) {
                Some(n) => n.is_engaged(),
                None => return false,
            },
        };
        // only out of combat and fighting, or only in combat and not fighting
        if fighting == in_combat {
            return false;
        }
        let disc = self.rules.f().is_discipline(entry.id, &entry.formula);
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message_string(
                13,
                match (fighting, disc) {
                    (true, false) => 9190,
                    (false, false) => 9191,
                    (true, true) => 9192,
                    (false, true) => 9194,
                },
            );
        }
        true
    }

    /// Mob::DoCastingChecksOnTarget(true), as a cast begins
    pub(crate) fn target_restriction_fails(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        self.casting_checks_on_target(caster, target, entry, false)
    }

    /// Mob::DoCastingChecksOnTarget(false), at `SpellOnTarget` (spells.cpp:4038): the same checks with Harmony's for every target type
    pub(crate) fn landing_restriction_fails(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        self.casting_checks_on_target(caster, target, entry, true)
    }

    /// Mob::DoCastingChecksOnTarget (spells.cpp:786-890), in its order: the cast restriction, the combat state, the level restriction,
    /// the PC or NPC only flag, shield, life tap and sacrifice on oneself, Harmony, charm.
    fn casting_checks_on_target(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
        landing: bool,
    ) -> bool {
        // at the start of a cast the area types around the caster (and the ring and the beam) have no target to check (spells.cpp:759-765)
        if !landing && matches!(entry.formula.target_type, 2 | 4 | 44 | 45) {
            return false;
        }
        if self.cast_restriction_stops(caster, target, entry)
            || self.target_combat_state_stops(caster, target, entry)
        {
            return true;
        }
        // DoCastingChecksOnTarget: the target must be high enough level for a buff
        if !self.check_spell_level_restriction(target, caster, entry) {
            return true;
        }
        // pcnpc_only_flag (a spell cast at a target; the area types and another's group spell skip it)
        let ae = matches!(entry.formula.target_type, 2 | 4 | 44 | 45);
        let group_other = matches!(entry.formula.target_type, 40 | 41 | 3) && target != caster;
        if !ae
            && !group_other
            && let Some(text) = self.pcnpc_refusal(target, entry)
        {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                c.message(289, text);
            }
            return true;
        }
        // SE_Shield_Target cannot be cast on oneself
        if caster == target && entry.formula.effect_id.contains(&463) {
            if let Some(c) = self.entity.clients.get_mut(&caster) {
                // Chat::SpellFailure
                c.message(289, "You cannot shield yourself.");
            }
            return true;
        }
        // DoCastingChecksOnTarget: no life tap (CANT_DRAIN_SELF 224) and no sacrifice (CANNOT_SAC_SELF 205) on oneself
        if caster == target {
            let line = if self.rules.f().is_lifetap_spell(entry.id, &entry.formula) {
                Some(224)
            } else if entry.formula.effect_id.contains(&95) {
                Some(205)
            } else {
                None
            };
            if let Some(string_id) = line {
                if let Some(c) = self.entity.clients.get_mut(&caster) {
                    // Chat::SpellFailure
                    c.message_string(289, string_id);
                }
                return true;
            }
        }
        // a client's Harmony spell stops at the cast when the target is too high a level or immune to pacify
        if (landing || !ae) && self.harmony_blocks(caster, target, entry) {
            return true;
        }
        // Various charm related target restrictions
        if Self::is_charm_spell(entry) && !self.pass_charm_target_restriction(caster, target) {
            return true;
        }
        false
    }

    /// `PassCastRestriction` of the target for the spell's `cast_restriction`; the caster is told when it fails.
    pub(crate) fn cast_restriction_stops(
        &mut self,
        caster: u16,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        if entry.cast_restriction == 0 || self.pass_cast_restriction(target, entry.cast_restriction)
        {
            return false;
        }
        let disc = self.rules.f().is_discipline(entry.id, &entry.formula);
        if let Some(c) = self.entity.clients.get_mut(&caster) {
            c.message(
                13,
                &cast_restriction_message(entry.cast_restriction, true, disc),
            );
        }
        true
    }

    /// `spells[spell_id].target_type` as `SpellOnTarget` reads it: the data row's, also for an NPC's innate proc, which
    /// `DetermineSpellTargets` casts as a single target spell with its local variable only (spells.cpp:1899-1904).
    pub(crate) fn spell_data_target_type(&self, spell: &crate::spell_data::SpellData) -> i32 {
        match self.cast_proc_original_target {
            Some((id, t)) if id == spell.id => t,
            _ => spell.formula.target_type,
        }
    }

    /// `pcnpc_only_flag` (`DoCastingChecksOnTarget`, `SpellOnTarget`): 1 = the spell works on players only, 2 on
    /// NPCs only; the hate list target types skip it. The text is what a cast tells the caster.
    pub(crate) fn pcnpc_refusal(
        &self,
        target: u16,
        entry: &crate::spell_data::SpellData,
    ) -> Option<&'static str> {
        if matches!(self.spell_data_target_type(entry), 32 | 33) {
            return None;
        }
        // `IsOfClientBotMerc`: a bot or a merc counts as a player here
        let pc = self.entity.clients.contains_key(&target)
            || self.is_merc_entity(target)
            || self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.bot.is_some());
        match entry.pcnpc_only {
            1 if !pc => Some("This spell only works on other PCs"),
            2 if pc => Some("This spell only works on NPCs."),
            _ => None,
        }
    }

    /// `Mob::CheckSpellLevelRestriction(caster, spell_id)` of the mob `target`: a beneficial buff over level 50 needs a
    /// recipient of level 61 (62 for a group spell) when the spell's minimum level is over 65, else of half the
    /// spell level + 15. Only for a player recipient and a player caster (`Spells:BuffLevelRestrictions`), or an NPC
    /// caster (`Spells:NPCBuffLevelRestrictions`); GMs are free, and a pet takes its owner's level. The caster is
    /// told "Your spell is too powerful for your intended target" (a song is not).
    pub(crate) fn check_spell_level_restriction(
        &mut self,
        target: u16,
        caster: u16,
        spell: &crate::spell_data::SpellData,
    ) -> bool {
        const ST_SELF: i32 = 6;
        const SPELL_TOO_POWERFUL: u32 = 197;
        const SPELL_FAILURE: u32 = 289;
        if spell.formula.target_type == ST_SELF {
            return true;
        }
        // Pet::CheckSpellLevelRestriction: the owner decides (and no owner means no restriction)
        let target = match self.entity.npcs.get(&target) {
            Some(n)
                if n.pet
                    .as_ref()
                    .is_some_and(|p| p.pet_type != crate::pets::pet_type::CHARMED) =>
            {
                match n.pet.as_ref().map(|p| p.owner) {
                    Some(owner) if self.entity.mob_ref(owner).is_some() => owner,
                    _ => return true,
                }
            }
            _ => target,
        };
        let Some(level) = self.entity.mob_ref(target).map(|m| i32::from(m.level)) else {
            return true;
        };
        let caster_client = self.entity.clients.get(&caster);
        if self.entity.mob_ref(caster).is_none() {
            return false;
        }
        if caster_client.is_some_and(|c| c.pp.gm != 0) {
            return true;
        }
        let caster_bot = self
            .entity
            .npcs
            .get(&caster)
            .is_some_and(|n| n.bot.is_some());
        let restricted = if caster_client.is_some() || caster_bot {
            // a client or a bot caster: only a player recipient (`Spells:BuffLevelRestrictions`) or a bot recipient
            // (`Bots:BotBuffLevelRestrictions`) is restricted
            (self.entity.clients.contains_key(&target)
                && self.rules.b("Spells:BuffLevelRestrictions"))
                || (self
                    .entity
                    .npcs
                    .get(&target)
                    .is_some_and(|n| n.bot.is_some())
                    && self.rules.b("Bots:BotBuffLevelRestrictions"))
        } else {
            self.rules.b("Spells:NPCBuffLevelRestrictions")
        };
        let f = &spell.formula;
        // IsBuffSpell, IsBeneficialSpell, IsGroupSpell, GetSpellMinimumLevel
        let buff = f.buff_duration != 0 || f.buff_duration_formula != 0;
        let spell_level = f
            .classes
            .iter()
            .take(16)
            .copied()
            .min()
            .map_or(255, i32::from);
        let mut can_cast = true;
        if restricted && buff && spell.is_beneficial() {
            if spell_level > 65 {
                let group = matches!(f.target_type, 40 | 41 | 3);
                if (group && level < 62) || level < 61 {
                    can_cast = false;
                }
            } else if spell_level > 50 && level < spell_level / 2 + 15 {
                can_cast = false;
            }
        }
        if !can_cast
            && !crate::bard::is_bard_song(spell)
            && let Some(c) = self.entity.clients.get_mut(&caster)
        {
            c.message_string(SPELL_FAILURE, SPELL_TOO_POWERFUL);
        }
        can_cast
    }

    /// `Mob::PassCastRestriction(value)` for the mob `id` (a restriction of 0 or less always passes; a mob that
    /// is not there passes nothing).
    pub(crate) fn pass_cast_restriction(&self, id: u16, value: i32) -> bool {
        value <= 0 || self.restriction_mob(id).is_some_and(|x| pass(value, &x))
    }

    /// `Mob::TryTriggerOnCastRequirement`: a buff with SE_TriggerOnReqTarget 442 / SE_TriggerOnReqCaster 443
    /// (base: the spell, limit: the restriction) casts its spell on its owner and fades once the owner passes
    /// the restriction.
    pub(crate) async fn try_trigger_on_cast_requirement(&mut self, id: u16) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let slots: Vec<(usize, u16)> = m
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id)))
            .collect();
        for (slot, sid) in slots {
            let Some(sp) = self.spells.get(sid).cloned() else {
                continue;
            };
            for i in 0..sp.formula.effect_id.len() {
                if !matches!(sp.formula.effect_id[i], 442 | 443)
                    || !self.pass_cast_restriction(id, sp.limit_value[i])
                {
                    continue;
                }
                if let Some(trig) = u16::try_from(sp.formula.base_value[i])
                    .ok()
                    .and_then(|t| self.spells.get(t).cloned())
                {
                    Box::pin(self.spell_finished(id, id, &trig)).await;
                }
                if !self.try_fade_effect(id, slot) {
                    self.fade_spell_buff(id, slot);
                }
            }
        }
    }
}

/// `Mob::SendCastRestrictionMessage`: the text a client is told when its target (`target_requirement`) or it
/// itself does not meet a restriction. Generated from the C++ switch; the two spaces after the prefix are the
/// C++'s. Ids without a case get the plain default text.
pub(crate) fn cast_restriction_message(
    requirement: i32,
    target_requirement: bool,
    discipline: bool,
) -> String {
    let prefix = if target_requirement {
        "Your target does not meet the spell requirements. "
    } else if discipline {
        "Your combat ability is interrupted. "
    } else {
        "Your spell is interrupted. "
    };
    let (spell, caster) = match requirement {
        100 => (
            "This spell will only work on animals or humanoid creatures.",
            "This spell will only work on animals or humanoid creatures.",
        ),
        101 => (
            "This spell will only work on dragons.",
            "This spell will only work on dragons.",
        ),
        102 => (
            "This spell will only work on animals or insects.",
            "This spell will only work on animals or insects.",
        ),
        103 => (
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, insects, constructs, dragons, Skyshrine dragons, Muramites, or creatures constructed from magic.",
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, insects, constructs, dragons, Skyshrine dragons, Muramites, or creatures constructed from magic.",
        ),
        104 => (
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, or insects.",
            "This spell will only work on humanoids, lycanthropes, giants, Kael Drakkel giants, Coldain, animals, or insects.",
        ),
        105 => (
            "This spell will only work on plants.",
            "This spell will only work on plants.",
        ),
        106 => (
            "This spell will only work on animals.",
            "This spell will only work on animals.",
        ),
        108 => (
            "This spell will only work on targets that are neither animals or humanoid.",
            "This spell will only work on targets that are neither animals or humanoid.",
        ),
        109 => (
            "This spell will only work on bixies.",
            "This spell will only work on bixies.",
        ),
        110 => (
            "This spell will only work on harpies.",
            "This spell will only work on harpies.",
        ),
        111 => (
            "This spell will only work on gnolls.",
            "This spell will only work on gnolls.",
        ),
        112 => (
            "This spell will only work on fungusoids.",
            "This spell will only work on fungusoids.",
        ),
        113 => (
            "This spell will only work on kobolds.",
            "This spell will only work on kobolds.",
        ),
        114 => (
            "This spell will only work on undead creatures or the Shades of Frostcrypt.",
            "This spell will only work on undead creatures or the Shades of Frostcrypt.",
        ),
        115 => (
            "This spell will only work on Drakkin.",
            "This spell will only work on Drakkin.",
        ),
        116 => (
            "This spell will only work on undead creatures or the inhabitants of Valdeholm.",
            "This spell will only work on undead creatures or the inhabitants of Valdeholm.",
        ),
        117 => (
            "This spell will only work on plants or animals.",
            "This spell will only work on plants or animals.",
        ),
        118 => (
            "This spell will only work on constructs, elementals, or summoned elemental minions.",
            "This spell will only work on constructs, elementals, or summoned elemental minions.",
        ),
        119 => (
            "This spell will only work on wizards.",
            "This spell will only work on wizards.",
        ),
        120 => (
            "This spell will only work on undead.",
            "This spell will only work on undead.",
        ),
        121 => (
            "This spell will only work on creatures that are not undead, constructs, elementals, or vampires.",
            "This spell will only work on creatures that are not undead, constructs, elementals, or vampires.",
        ),
        122 => (
            "This spell will only work on Fae or pixies.",
            "This spell will only work on Fae or pixies.",
        ),
        123 => (
            "This spell will only work on humanoids.",
            "This spell will only work on humanoids.",
        ),
        124 => (
            "The Essence Extractor whirrs but does not light up.",
            "The Essence Extractor whirrs but does not light up.",
        ),
        125 => (
            "This spell will only work on clockwork gnomes.",
            "This spell will only work on clockwork gnomes.",
        ),
        126 => (
            "This spell will only work on wisps at or below 10 pct of their maximum HP.",
            "This spell will only work on wisps at or below 10 pct of their maximum HP.",
        ),
        127 => (
            "This spell will only work on non-bard targets that can bash or kick.",
            "This spell will only work on non-bard targets that can bash or kick.",
        ),
        128 => (
            "This spell will only affect melee classes (warriors, monks, rogues, and berserkers).",
            "This ability can only be used by melee classes (warriors, monks, rogues, and berserkers).",
        ),
        129 => (
            "This spell will only affect pure caster classes (necromancers, wizards, magicians, and enchanters).",
            "This ability can only be used by pure caster classes (necromancers, wizards, magicians, and enchanters).",
        ),
        130 => (
            "This spell will only affect hybrid classes (paladins, rangers, shadow knights, bards, and beastlords).",
            "This ability can only be used by hybrid classes (paladins, rangers, shadow knights, bards, and beastlords).",
        ),
        131 => (
            "This spell will only affect Warriors.",
            "This ability can only be used by Warriors.",
        ),
        132 => (
            "This spell will only affect Clerics.",
            "This ability can only be used by Clerics.",
        ),
        133 => (
            "This spell will only affect Paladins.",
            "This ability can only be used by Paladins.",
        ),
        134 => (
            "This spell will only affect Warriors.",
            "This ability can only be used by Warriors.",
        ),
        135 => (
            "This spell will only affect Shadow Knights.",
            "This ability can only be used by Shadow Knights.",
        ),
        136 => (
            "This spell will only affect Druids.",
            "This ability can only be used by Druids.",
        ),
        137 => (
            "This spell will only affect Monks.",
            "This ability can only be used by Monks.",
        ),
        138 => (
            "This spell will only affect Bards.",
            "This ability can only be used by Bards..",
        ),
        139 => (
            "This spell will only affect Rogues.",
            "This ability can only be used by Rogues.",
        ),
        140 => (
            "This spell will only affect Shamans.",
            "This ability can only be used by Shamans.",
        ),
        141 => (
            "This spell will only affect Necromancers.",
            "This ability can only be used by Necromancers.",
        ),
        142 => (
            "This spell will only affect Wizards.",
            "This ability can only be used by Wizards.",
        ),
        143 => (
            "This spell will only affect Magicians.",
            "This ability can only be used by Magicians.",
        ),
        144 => (
            "This spell will only affect Enchanters.",
            "This ability can only be used by Enchanters.",
        ),
        145 => (
            "This spell will only affect Beastlords.",
            "This ability can only be used by Beastlords.",
        ),
        146 => (
            "This spell will only affect Berserkers.",
            "This ability can only be used by Berserkers.",
        ),
        147 => (
            "This spell will only affect priest classes (clerics, druids, and shaman).",
            "This ability can only be used by priest classes (clerics, druids, and shaman).",
        ),
        148 => (
            "This spell will not affect Warriors, Paladins, or Shadow Knights.",
            "This ability can only be used by Warriors, Paladins, or Shadow Knights.",
        ),
        150 => (
            "This spell will not affect any target over level 100.",
            "This spell will not affect any target over level 100.",
        ),
        190 => (
            "This spell will not affect raid bosses.",
            "This spell will not affect raid bosses.",
        ),
        191 => (
            "This spell will only affect raid bosses.",
            "This spell will only affect raid bosses.",
        ),
        192 => (
            "This spell will only cast if you have Frenzied Burnout active.",
            "This spell will only cast if you have Frenzied Burnout active.",
        ),
        193 => (
            "This spell will only cast if you do not have Frenzied Burnout active.",
            "This spell will only cast if you do not have Frenzied Burnout active.",
        ),
        201 => (
            "Your taret's HP must be at or above 75 pct of its maximum.",
            "Your taret's HP must be at or above 75 pct of its maximum.",
        ),
        203 => (
            "Your target's HP must be at 20 pct of its maximum or below.",
            "Your target's HP must be at 20 pct of its maximum or below.",
        ),
        204 => (
            "Your target's HP must be at 50 pct of its maximum or below.",
            "Your target's HP must be at 50 pct of its maximum or below.",
        ),
        205 => (
            "Your target's HP must be at 75 pct of its maximum or below.",
            "Your target's HP must be at 75 pct of its maximum or below.",
        ),
        216 => (
            "This spell will only affect creatures that are not in combat.",
            "This spell will only affect creatures that are not in combat.",
        ),
        221 => (
            "Your target must have least 1 pet on their hate list.",
            "Your target must have least 1 pet on their hate list.",
        ),
        222 => (
            "Your target must have least 2 pets on their hate list.",
            "Your target must have least 2 pets on their hate list.",
        ),
        223 => (
            "Your target must have least 3 pets on their hate list.",
            "Your target must have least 3 pets on their hate list.",
        ),
        224 => (
            "Your target must have least 4 pets on their hate list.",
            "Your target must have least 4 pets on their hate list.",
        ),
        225 => (
            "Your target must have least 5 pets on their hate list.",
            "Your target must have least 5 pets on their hate list.",
        ),
        226 => (
            "Your target must have least 6 pets on their hate list.",
            "Your target must have least 6 pets on their hate list.",
        ),
        227 => (
            "Your target must have least 7 pets on their hate list.",
            "Your target must have least 7 pets on their hate list.",
        ),
        228 => (
            "Your target must have least 8 pets on their hate list.",
            "Your target must have least 8 pets on their hate list.",
        ),
        229 => (
            "Your target must have least 9 pets on their hate list.",
            "Your target must have least 9 pets on their hate list.",
        ),
        230 => (
            "Your target must have least 10 pets on their hate list.",
            "Your target must have least 10 pets on their hate list.",
        ),
        231 => (
            "Your target must have least 11 pets on their hate list.",
            "Your target must have least 11 pets on their hate list.",
        ),
        232 => (
            "Your target must have least 12 pets on their hate list.",
            "Your target must have least 12 pets on their hate list.",
        ),
        233 => (
            "Your target must have least 13 pets on their hate list.",
            "Your target must have least 13 pets on their hate list.",
        ),
        234 => (
            "Your target must have least 14 pets on their hate list.",
            "Your target must have least 14 pets on their hate list.",
        ),
        235 => (
            "Your target must have least 15 pets on their hate list.",
            "Your target must have least 15 pets on their hate list.",
        ),
        236 => (
            "Your target must have least 16 pets on their hate list.",
            "Your target must have least 16 pets on their hate list.",
        ),
        237 => (
            "Your target must have least 17 pets on their hate list.",
            "Your target must have least 17 pets on their hate list.",
        ),
        238 => (
            "Your target must have least 18 pets on their hate list.",
            "Your target must have least 18 pets on their hate list.",
        ),
        239 => (
            "Your target must have least 19 pets on their hate list.",
            "Your target must have least 19 pets on their hate list.",
        ),
        240 => (
            "Your target must have least 20 pets on their hate list.",
            "Your target must have least 20 pets on their hate list.",
        ),
        250 => (
            "Your target's HP must be at 35 pct of its maximum or below.",
            "Your target's HP must be at 35 pct of its maximum or below.",
        ),
        260 => (
            "Your target must have between 1 and 2 pets on their hate list.",
            "Your target must have between 1 and 2 pets on their hate list.",
        ),
        261 => (
            "Your target must have between 3 and 5 pets on their hate list.",
            "Your target must have between 3 and 5 pets on their hate list.",
        ),
        262 => (
            "Your target must have between 6 and 9 pets on their hate list.",
            "Your target must have between 6 and 9 pets on their hate list.",
        ),
        263 => (
            "Your target must have between 10 and 14 pets on their hate list.",
            "Your target must have between 10 and 14 pets on their hate list.",
        ),
        264 => (
            "Your target must have between 15 or more pets on their hate list.",
            "Your target must have between 15 or more pets on their hate list.",
        ),
        304 => (
            "This spell will only affect plate or chain wearing classes.",
            "This spell will only affect plate or chain wearing classes.",
        ),
        350 => (
            "Your target's HP must be between 5 pct and 9 pct of its maximum.",
            "This ability requires you to be between 5 pct and 9 pct of your maximum HP.",
        ),
        351 => (
            "Your target's HP must be between 10 pct and 14 pct of its maximum.",
            "This ability requires you to be between 10 pct and 14 pct of your maximum HP.",
        ),
        352 => (
            "Your target's HP must be between 15 pct and 19 pct of its maximum.",
            "This ability requires you to be between 15 pct and 19 pct of your maximum HP.",
        ),
        353 => (
            "Your target's HP must be between 20 pct and 54 pct of its maximum.",
            "This ability requires you to be between 20 pct and 24 pct of your maximum HP.",
        ),
        354 => (
            "Your target's HP must be between 25 pct and 29 pct of its maximum.",
            "This ability requires you to be between 25 pct and 29 pct of your maximum HP.",
        ),
        355 => (
            "Your target's HP must be between 30 pct and 34 pct of its maximum.",
            "This ability requires you to be between 30 pct and 34 pct of your maximum HP.",
        ),
        356 => (
            "Your target's HP must be between 35 pct and 39 pct of its maximum.",
            "This ability requires you to be between 35 pct and 39 pct of your maximum HP.",
        ),
        357 => (
            "Your target's HP must be between 40 pct and 44 pct of its maximum.",
            "This ability requires you to be between 40 pct and 44 pct of your maximum HP.",
        ),
        358 => (
            "Your target's HP must be between 45 pct and 49 pct of its maximum.",
            "This ability requires you to be between 45 pct and 49 pct of your maximum HP.",
        ),
        359 => (
            "Your target's HP must be between 50 pct and 54 pct of its maximum.",
            "This ability requires you to be between 50 pct and 54 pct of your maximum HP.",
        ),
        360 => (
            "Your target's HP must be between 55 pct and 59 pct of its maximum.",
            "This ability requires you to be between 55 pct and 59 pct of your maximum HP.",
        ),
        398 => (
            "Your target's HP must be between 5 pct and 15 pct of its maximum.",
            "This ability requires you to be between 5 pct and 15 pct of your maximum HP.",
        ),
        399 => (
            "Your target's HP must be between 15 pct and 25 pct of its maximum.",
            "This ability requires you to be between 15 pct and 25 pct of your maximum HP.",
        ),
        400 => (
            "Your target's HP must be at 25 pct of its maximum or below.",
            "Your target's HP must be at 25 pct of its maximum or below.",
        ),
        401 => (
            "Your target's HP must be between 25 pct and 35 pct of its maximum.",
            "This ability requires you to be between 25 pct and 35 pct of your maximum HP.",
        ),
        402 => (
            "Your target's HP must be between 35 pct and 45 pct of its maximum.",
            "This ability requires you to be between 35 pct and 45 pct of your maximum HP.",
        ),
        403 => (
            "Your target's HP must be between 45 pct and 55 pct of its maximum.",
            "This ability requires you to be between 45 pct and 55 pct of your maximum HP.",
        ),
        404 => (
            "Your target's HP must be between 55 pct and 65 pct of its maximum.",
            "This ability requires you to be between 55 pct and 65 pct of your maximum HP.",
        ),
        405 => (
            "Your target's HP must be between 65 pct and 75 pct of its maximum.",
            "This ability requires you to be between 65 pct and 75 pct of your maximum HP.",
        ),
        406 => (
            "Your target's HP must be between 75 pct and 85 pct of its maximum.",
            "This ability requires you to be between 75 pct and 85 pct of your maximum HP.",
        ),
        407 => (
            "Your target's HP must be between 85 pct and 95 pct of its maximum.",
            "This ability requires you to be between 85 pct and 95 pct of your maximum HP.",
        ),
        408 => (
            "Your target's HP must be at least 45 pct of its maximum.",
            "This ability requires you to be at least 45 pct of your maximum HP.",
        ),
        409 => (
            "Your target's HP must be at least 55 pct of its maximum.",
            "This ability requires you to be at least 55 pct of your maximum HP.",
        ),
        410 => (
            "Your target has too much HP to be affected by this spell.",
            "Your target has too much HP to be affected by this spell.",
        ),
        411 => (
            "Your target has too much HP to be affected by this spell.",
            "Your target has too much HP to be affected by this spell.",
        ),
        412 => (
            "Your target's HP must be at or above 99 pct of its maximum.",
            "This ability requires you to be at or above 99 pct of your maximum HP.",
        ),
        429 => (
            "You must have at least 10 pct of your maximum mana available to cast this spell.",
            "You must have at least 10 pct of your maximum mana available to cast this spell.",
        ),
        501 => (
            "Your target's HP must be at 5 pct of its maximum or below.",
            "This ability requires you to be at or below 5 pct of your maximum HP.",
        ),
        502 => (
            "Your target's HP must be at 10 pct of its maximum or below.",
            "This ability requires you to be at or below 10 pct of your maximum HP.",
        ),
        503 => (
            "Your target's HP must be at 15 pct of its maximum or below.",
            "This ability requires you to be at or below 15 pct of your maximum HP.",
        ),
        504 => (
            "Your target's HP must be at 20 pct of its maximum or below.",
            "This ability requires you to be at or below 20 pct of your maximum HP.",
        ),
        505 => (
            "Your target's HP must be at 25 pct of its maximum or below.",
            "This ability requires you to be at or below 25 pct of your maximum HP.",
        ),
        506 => (
            "Your target's HP must be at 30 pct of its maximum or below.",
            "This ability requires you to be at or below 30 pct of your maximum HP.",
        ),
        507 => (
            "Your target's HP must be at 35 pct of its maximum or below.",
            "This ability requires you to be at or below 35 pct of your maximum HP.",
        ),
        508 => (
            "Your target's HP must be at 40 pct of its maximum or below.",
            "This ability requires you to be at or below 40 pct of your maximum HP.",
        ),
        509 => (
            "Your target's HP must be at 45 pct of its maximum or below.",
            "This ability requires you to be at or below 45 pct of your maximum HP.",
        ),
        510 => (
            "Your target's HP must be at 50 pct of its maximum or below.",
            "This ability requires you to be at or below 50 pct of your maximum HP.",
        ),
        511 => (
            "Your target's HP must be at 55 pct of its maximum or below.",
            "This ability requires you to be at or below 55 pct of your maximum HP.",
        ),
        512 => (
            "Your target's HP must be at 60 pct of its maximum or below.",
            "This ability requires you to be at or below 60 pct of your maximum HP.",
        ),
        513 => (
            "Your target's HP must be at 65 pct of its maximum or below.",
            "This ability requires you to be at or below 65 pct of your maximum HP.",
        ),
        514 => (
            "Your target's HP must be at 70 pct of its maximum or below.",
            "This ability requires you to be at or below 70 pct of your maximum HP.",
        ),
        515 => (
            "Your target's HP must be at 75 pct of its maximum or below.",
            "This ability requires you to be at or below 75 pct of your maximum HP.",
        ),
        516 => (
            "Your target's HP must be at 80 pct of its maximum or below.",
            "This ability requires you to be at or below 80 pct of your maximum HP.",
        ),
        517 => (
            "Your target's HP must be at 85 pct of its maximum or below.",
            "This ability requires you to be at or below 85 pct of your maximum HP.",
        ),
        518 => (
            "Your target's HP must be at 90 pct of its maximum or below.",
            "This ability requires you to be at or below 90 pct of your maximum HP.",
        ),
        519 => (
            "Your target's HP must be at 95 pct of its maximum or below.",
            "This ability requires you to be at or below 95 pct of your maximum HP.",
        ),
        522 => (
            "This ability requires you to be at or below 40 pct of your maximum endurance.",
            "This ability requires you to be at or below 40 pct of your maximum endurance.",
        ),
        523 => (
            "This spells requires you to be at or below 40 pct of your maximum mana.",
            "This spells requires you to be at or below 40 pct of your maximum mana.",
        ),
        524 => (
            "Your target's HP must be at least 21 pct of its maximum.",
            "Your target's HP must be at least 21 pct of its maximum.",
        ),
        600 => (
            "This spell will only work on creatures with an undefined body type.",
            "This spell will only work on creatures with an undefined body type.",
        ),
        601 => (
            "This spell will only work on humanoid creatures.",
            "This spell will only work on humanoid creatures.",
        ),
        602 => (
            "This spell will only work on lycanthrope creatures.",
            "This spell will only work on lycanthrope creatures.",
        ),
        603 => (
            "This spell will only work on undead creatures.",
            "This spell will only work on undead creatures.",
        ),
        604 => (
            "This spell will only work on giants.",
            "This spell will only work on giants.",
        ),
        605 => (
            "This spell will only work on constructs.",
            "This spell will only work on constructs.",
        ),
        606 => (
            "This spell will only work on extraplanar creatures.",
            "This spell will only work on extraplanar creatures.",
        ),
        607 => (
            "This spell will only work on creatures constructed from magic.",
            "This spell will only work on creatures constructed from magic.",
        ),
        608 => (
            "This spell will only work on animated undead servants.",
            "This spell will only work on animated undead servants.",
        ),
        609 => (
            "This spell will only work on the Giants of Kael Drakkal.",
            "This spell will only work on the Giants of Kael Drakkal.",
        ),
        610 => (
            "This spell will only work on Coldain Dwarves.",
            "This spell will only work on Coldain Dwarves.",
        ),
        612 => (
            "This spell will only work on vampires.",
            "This spell will only work on vampires.",
        ),
        613 => (
            "This spell will only work on Aten Ha Ra.",
            "This spell will only work on Aten Ha Ra.",
        ),
        614 => (
            "This spell will only work on Greater Ahkevans.",
            "This spell will only work on Greater Ahkevans.",
        ),
        615 => (
            "This spell will only work on Khati Sha.",
            "This spell will only work on Khati Sha.",
        ),
        616 => (
            "This spell will only work on Lord Inquisitor Seru.",
            "This spell will only work on Lord Inquisitor Seru.",
        ),
        617 => (
            "This spell will only work on Grieg Veneficus.",
            "This spell will only work on Grieg Veneficus.",
        ),
        619 => (
            "This spell will only work on creatures from the Plane of War.",
            "This spell will only work on creatures from the Plane of War.",
        ),
        620 => (
            "This spell will only work on Luggalds.",
            "This spell will only work on Luggalds.",
        ),
        621 => (
            "This spell will only work on animals.",
            "This spell will only work on animals.",
        ),
        622 => (
            "This spell will only work on insects.",
            "This spell will only work on insects.",
        ),
        623 => (
            "This spell will only work on monsters.",
            "This spell will only work on monsters.",
        ),
        624 => (
            "This spell will only work on elemental creatures.",
            "This spell will only work on elemental creatures.",
        ),
        625 => (
            "This spell will only work on plants.",
            "This spell will only work on plants.",
        ),
        626 => (
            "This spell will only work on dragons.",
            "This spell will only work on dragons.",
        ),
        627 => (
            "This spell will only work on summoned elementals.",
            "This spell will only work on summoned elementals.",
        ),
        630 => (
            "This spell will only work on Dragons of Veeshan's Temple.",
            "This spell will only work on Dragons of Veeshan's Temple.",
        ),
        631 => (
            "This spell will only work on familiars.",
            "This spell will only work on familiars.",
        ),
        634 => (
            "This spell will only work on Muramites.",
            "This spell will only work on Muramites.",
        ),
        635 => (
            "This spell will only targets that are not undead or summoned.",
            "This spell will only targets that are not undead or summoned.",
        ),
        636 => (
            "This spell will not affect plants.",
            "This spell will not affect plants.",
        ),
        700 => (
            "This spell will not work on adventurers.",
            "This spell will not work on adventurers.",
        ),
        701 => (
            "This spell will only work on adventurers.",
            "This spell will only work on adventurers.",
        ),
        800 => (
            "This spell will only work on level 43 or higher adventurers.",
            "This spell will only work on level 43 or higher adventurers.",
        ),
        815 => (
            "This spell will only work on treants.",
            "This spell will only work on treants.",
        ),
        816 => (
            "This spell will only work on bixies.",
            "This spell will only work on bixies.",
        ),
        817 => (
            "This spell will only work on scarecrows.",
            "This spell will only work on scarecrows.",
        ),
        818 => (
            "This spell will only work on vampires, undead, or animated undead creatures.",
            "This spell will only work on vampires, undead, or animated undead creatures.",
        ),
        819 => (
            "This spell will not work on vampires or undead creatures.",
            "This spell will not work on vampires or undead creatures.",
        ),
        820 => (
            "This spell will only work on knights, hybrids, or melee classes.",
            "This spell will only work on knights, hybrids, or melee classes.",
        ),
        821 => (
            "This spell will only work on warriors, casters, or priests.",
            "This spell will only work on warriors, casters, or priests.",
        ),
        825 => (
            "This ability requires you to be at or below 21 pct of your maximum endurance.",
            "This ability requires you to be at or below 21 pct of your maximum endurance.",
        ),
        826 => (
            "This ability requires you to be at or below 25 pct of your maximum endurance.",
            "This ability requires you to be at or below 25 pct of your maximum endurance.",
        ),
        827 => (
            "This ability requires you to be at or below 29 pct of your maximum endurance.",
            "This ability requires you to be at or below 29 pct of your maximum endurance.",
        ),
        842 => (
            "This spell will only work on humanoids up to level 84.",
            "This spell will only work on humanoids up to level 84.",
        ),
        843 => (
            "This spell will only work on humanoids up to level 86.",
            "This spell will only work on humanoids up to level 86.",
        ),
        844 => (
            "This spell will only work on humanoids up to level 88.",
            "This spell will only work on humanoids up to level 88.",
        ),
        845 => (
            "This spell will only work on targets afflicted by Crystallized Flame.",
            "This spell will only work on targets afflicted by Crystallized Flame.",
        ),
        847 => (
            "This spell will only work on targets afflicted by Incendiary Ooze.",
            "This spell will only work on targets afflicted by Incendiary Ooze.",
        ),
        860 => (
            "This spell will ony work targets level up to level 90.",
            "This spell will ony work targets level up to level 90.",
        ),
        861 => (
            "This spell will ony work targets level up to level 92.",
            "This spell will ony work targets level up to level 92.",
        ),
        862 => (
            "This spell will ony work targets level up to level 94.",
            "This spell will ony work targets level up to level 94.",
        ),
        863 => (
            "This spell will ony work targets level up to level 95.",
            "This spell will ony work targets level up to level 95.",
        ),
        864 => (
            "This spell will ony work targets level up to level 97.",
            "This spell will ony work targets level up to level 97.",
        ),
        865 => (
            "This spell will ony work targets level up to level 99.",
            "This spell will ony work targets level up to level 99.",
        ),
        869 => (
            "This spell will ony work targets level up to level 100.",
            "This spell will ony work targets level up to level 100.",
        ),
        870 => (
            "This spell will ony work targets level up to level 102.",
            "This spell will ony work targets level up to level 102.",
        ),
        871 => (
            "This spell will ony work targets level up to level 104.",
            "This spell will ony work targets level up to level 104.",
        ),
        872 => (
            "This spell will ony work targets level up to level 105.",
            "This spell will ony work targets level up to level 105.",
        ),
        873 => (
            "This spell will ony work targets level up to level 107.",
            "This spell will ony work targets level up to level 107.",
        ),
        874 => (
            "This spell will ony work targets level up to level 109.",
            "This spell will ony work targets level up to level 109.",
        ),
        875 => (
            "This spell will ony work targets level up to level 110.",
            "This spell will ony work targets level up to level 110.",
        ),
        876 => (
            "This spell will ony work targets level up to level 112.",
            "This spell will ony work targets level up to level 112.",
        ),
        877 => (
            "This spell will ony work targets level up to level 114.",
            "This spell will ony work targets level up to level 114.",
        ),
        997 => (
            "This spell will only transport adventurers who have gained access to Esianti: Palace of the Winds.",
            "This spell will only transport adventurers who have gained access to Esianti: Palace of the Winds.",
        ),
        1000 => (
            "This spell will only work on targets between level 1 and 75.",
            "This spell will only work on targets between level 1 and 75.",
        ),
        1001 => (
            "This spell will only work on targets between level 76 and 85.",
            "This spell will only work on targets between level 76 and 85.",
        ),
        1002 => (
            "This spell will only work on targets between level 86 and 95.",
            "This spell will only work on targets between level 86 and 95.",
        ),
        1003 => (
            "This spell will only work on targets between level 96 and 105.",
            "This spell will only work on targets between level 96 and 105.",
        ),
        1004 => (
            "Your target's HP must be at 80 pct of its maximum or below.",
            "Your target's HP must be at 80 pct of its maximum or below.",
        ),
        1474 => (
            "Your target must be level 35 or higher.",
            "Your target must be level 35 or higher.",
        ),
        2000 => (
            "You must be in your two-handed stance to use this ability.",
            "You must be in your two-handed stance to use this ability.",
        ),
        2001 => (
            "You must be in your dual-wielding stance to use this ability.",
            "You must be in your dual-wielding stance to use this ability.",
        ),
        2002 => (
            "You must be in your shield stance to use this ability.",
            "You must be in your shield stance to use this ability.",
        ),
        2010 => (
            "You may not use this ability if you are in your two-handed stance.",
            "You may not use this ability if you are in your two-handed stance.",
        ),
        2011 => (
            "You may not use this ability if you are in your dual-wielding stance.",
            "You may not use this ability if you are in your dual-wielding stance.",
        ),
        2012 => (
            "You may not use this ability if you are in your shield stance.",
            "You may not use this ability if you are in your shield stance.",
        ),
        2761 => (
            "Your target must be level 46 or below.",
            "Your target must be level 46 or below.",
        ),
        8450 => (
            "This spell will not take hold until the effects of the previous Mana Burn have expired.",
            "This spell will not take hold until the effects of the previous Mana Burn have expired.",
        ),
        11044 => (
            "Your target wouldn't look right as that Jann.",
            "Your target wouldn't look right as that Jann.",
        ),
        11090 => (
            "Your target wouldn't look right as that Jann.",
            "Your target wouldn't look right as that Jann.",
        ),
        11209 => (
            "Your target wouldn't look right as that Jann.",
            "Your target wouldn't look right as that Jann.",
        ),
        11210 => (
            "Your target wouldn't look right as that Jann.",
            "Your target wouldn't look right as that Jann.",
        ),
        11211 => (
            "Your target wouldn't look right as that Jann.",
            "Your target wouldn't look right as that Jann.",
        ),
        11248 => (
            "Your target wouldn't look right as that Jann.",
            "Your target wouldn't look right as that Jann.",
        ),
        11260 => (
            "You must travel to Stratos at least once before wishing to go there.",
            "You must travel to Stratos at least once before wishing to go there.",
        ),
        11261 => (
            "You must travel to Aalishai at least once before wishing to go there.",
            "You must travel to Aalishai at least once before wishing to go there.",
        ),
        11268 => (
            "You must travel to Mearatas at least once before wishing to go there.",
            "You must travel to Mearatas at least once before wishing to go there.",
        ),
        16010 => (
            "This target must be above 50 pct of its maximum hit points.",
            "This target must be above 50 pct of its maximum hit points.",
        ),
        16031 => (
            " This target must be at oe below 50 pct of its maximum hit points.",
            " This target must be at oe below 50 pct of its maximum hit points.",
        ),
        27672 => (
            "You must be wielding a weapon or shield in your offhand to use this ability.",
            "You must be wielding a weapon or shield in your offhand to use this ability.",
        ),
        29556 => (
            "This spell will not work while Pact of Fate Recourse is active.",
            "This spell will not work while Pact of Fate Recourse is active.",
        ),
        32339 => (
            "Your target cannot receive another Quiet Prayer this soon.",
            "Your target cannot receive another Quiet Prayer this soon.",
        ),
        38311 => (
            "This ability requires you to be at or below 20 pct of your maximum mana.",
            "This ability requires you to be at or below 20 pct of your maximum mana.",
        ),
        38312 => (
            "This ability requires you to be at or above 50 pct of your maximum mana.",
            "This ability requires you to be at or above 50 pct of your maximum mana.",
        ),
        39281 => (
            "You have completed Legendary Answerer.",
            "You have completed Legendary Answerer.",
        ),
        40297 => (
            "This spell will not affect anyone that currently has Rogue's Fury active.",
            "This spell will not affect anyone that currently has Rogue's Fury active.",
        ),
        42280 => (
            "You must complete Legendary Answerer.",
            "You must complete Legendary Answerer.",
        ),
        49326 => (
            "This spell can only be used on summoned or undead.",
            "This spell can only be used on summoned or undead.",
        ),
        49529 => (
            "This ability requires you to be a caster or priest.",
            "This ability requires you to be a caster or priest.",
        ),
        49543 => (
            "You must have at least 20 pct of your maximum mana and endurance to use this ability.",
            "You must have at least 20 pct of your maximum mana and endurance to use this ability.",
        ),
        49573 => (
            "Your target already has 30 pct or more of their maximum mana or endurance.",
            "Your target already has 30 pct or more of their maximum mana or endurance.",
        ),
        49574 => (
            "This spell will only affect Bards.",
            "This ability can only be used by Bards.",
        ),
        49575 => (
            "This spell can not affect Bards.",
            "This ability can not be used by Bards.",
        ),
        49612 => (
            "This ability cannot be activated while Furious Rampage is active.",
            "This ability cannot be activated while Furious Rampage is active.",
        ),
        49809 => (
            "You can only perform this solo if you have less than 30 pct mana or endurance.",
            "You can only perform this solo if you have less than 30 pct mana or endurance.",
        ),
        50003 => (
            "This spell will not work if you have the Harmonious Precision line active.",
            "This spell will not work if you have the Harmonious Precision line active.",
        ),
        50009 => (
            "This spell will not work if you have the Harmonious Expanse line active.",
            "This spell will not work if you have the Harmonious Expanse line active.",
        ),
        _ if target_requirement => {
            return "Your target does not meet the spell requirements.".into();
        }
        _ => return "Your spell would not take hold on your target.".into(),
    };
    format!(
        "{prefix} {}",
        if target_requirement { spell } else { caster }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};
    const IS_DRAGON: i32 = 101;

    fn npc() -> RMob {
        RMob {
            body: 3,
            race: 40,
            class: 1,
            level: 50,
            hp_ratio: 40.0,
            mana_ratio: 100.0,
            ..RMob::default()
        }
    }

    /// The restriction ids by kind: body types, races, classes, hit point bands, levels, the ranges and the ids
    /// upstream lets through; 0 and less always pass, an unknown id never does.
    #[test]
    fn restriction_ids_follow_the_upstream_switch() {
        let x = npc();
        assert!(pass(0, &x) && pass(-5, &x));
        assert!(pass(120, &x), "IS_UNDEAD");
        assert!(!pass(105, &x), "IS_PLANT");
        assert!(pass(131, &x), "IS_CLASS_WARRIOR");
        assert!(!pass(133, &x), "IS_CLASS_PALADIN");
        // IS_HP_BELOW_5_PCT .. IS_HP_BELOW_95_PCT: 501 is 5 percent, 509 is 45 percent
        assert!(pass(509, &x) && !pass(507, &x));
        // IS_BODY_TYPE_UNDEFINED + 3 (undead)
        assert!(pass(603, &x) && !pass(604, &x));
        // the custom race range
        assert!(pass(10040, &x) && !pass(10041, &x));
        // ids upstream does not handle pass; an unknown one fails
        assert!(pass(7000, &x) && pass(99999, &x));
        assert!(!pass(123456, &x));
        // kept: the "not animal or humanoid" id is an `||` of two `!=`: always true
        assert!(pass(108, &RMob { body: 21, ..npc() }));
    }

    /// Pets on the hate list, mana and endurance states, the buff checks.
    #[test]
    fn counted_and_buff_restrictions() {
        let mut x = npc();
        x.pets_on_hate = 4;
        // HAS_BETWEEN_3_TO_5_PETS_ON_HATELIST 261, HAS_AT_LEAST_4_PETS 224, 5 pets 225
        assert!(pass(261, &x) && pass(224, &x) && !pass(225, &x) && !pass(260, &x));
        x.mana_burn = true;
        assert!(!pass(8450, &x));
        x.mana_burn = false;
        assert!(pass(8450, &x));
        // a warrior reads endurance, a wizard mana, a non client never has endurance
        x.class = 1;
        x.client = true;
        x.end_percent = 15;
        assert!(!pass(49545, &x), "15 percent is above 10");
        x.end_percent = 9;
        assert!(pass(49545, &x));
        // a non client has no endurance
        x.client = false;
        assert!(!pass(49545, &x));
    }

    /// An NPC reads its hit points, and a damage spell with a limit restriction lands only on a target that
    /// passes it; the same restriction on a cast stops a client's cast.
    #[tokio::test]
    async fn a_limit_restriction_decides_a_damage_landing() {
        let (mut s, caster, npc_id) = zone_fixture();
        // the fixture NPC has 100 of 100: IS_HP_BELOW_50_PCT (510) fails
        assert!(!s.pass_cast_restriction(npc_id, 510));
        s.entity.npcs.get_mut(&npc_id).unwrap().current_hp = 40;
        assert!(s.pass_cast_restriction(npc_id, 510));
        let mut hit = spell(970, 0, -20, 0, true);
        hit.limit_value[0] = 502; // IS_HP_BELOW_10_PCT
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, npc_id, &mob, &hit).await;
        assert_eq!(
            s.entity.npcs[&npc_id].current_hp, 40,
            "40 percent is not below 10"
        );
        s.entity.npcs.get_mut(&npc_id).unwrap().current_hp = 5;
        s.land_spell(caster, npc_id, &mob, &hit).await;
        assert!(s.entity.npcs.get(&npc_id).is_none_or(|n| n.current_hp < 5));
    }

    #[test]
    fn the_restriction_texts_follow_who_failed() {
        // an id without a case upstream: the plain default texts
        assert_eq!(
            cast_restriction_message(9999, true, false),
            "Your target does not meet the spell requirements."
        );
        assert_eq!(
            cast_restriction_message(9999, false, false),
            "Your spell would not take hold on your target."
        );
        // IS_DRAGON (the prefix ends with a space and the text starts with one: two spaces)
        assert_eq!(
            cast_restriction_message(IS_DRAGON, true, false),
            "Your target does not meet the spell requirements.  This spell will only work on dragons."
        );
        assert_eq!(
            cast_restriction_message(IS_DRAGON, false, true),
            "Your combat ability is interrupted.  This spell will only work on dragons."
        );
    }

    /// DoCastingChecksOnTarget (spells.cpp:880): a charm aimed at a client by a client is refused when the cast
    /// starts (CANNOT_AFFECT_PC), one at a free NPC is not.
    #[tokio::test]
    async fn a_charm_on_a_client_is_refused_at_the_cast_start() {
        let (mut s, client, npc_id) = zone_fixture();
        let mut charm = spell(975, 22, 0, 0, true);
        charm.formula.cast_time = 3000;
        charm.formula.target_type = 5;
        s.spells.insert_for_test(charm.clone());
        assert!(s.target_restriction_fails(client, client, &charm));
        assert!(!s.target_restriction_fails(client, npc_id, &charm));
        // CANNOT_SAC_SELF: a sacrifice aimed at oneself is refused with its line
        let mut sac = spell(977, 95, 0, 0, true);
        sac.formula.target_type = 5;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        assert!(s.target_restriction_fails(client, client, &sac));
        assert!(!s.entity.clients[&client].outbox.is_empty());
        assert!(!s.target_restriction_fails(client, npc_id, &sac));
    }

    /// SpellOnTarget runs DoCastingChecksOnTarget again (spells.cpp:4038): a spell with a cast restriction does not
    /// land on a target that fails it, whatever started the landing (an area wave, a proc).
    #[tokio::test]
    async fn landing_on_a_target_obeys_the_cast_restriction() {
        let (mut s, client, npc_id) = zone_fixture();
        let mut sp = spell(978, 0, -20, 0, true);
        let mob = s.spell_mob(client).unwrap();
        let hp = s.entity.npcs[&npc_id].current_hp;
        s.land_spell_with(client, npc_id, &mob, &sp, None).await;
        assert!(s.entity.npcs[&npc_id].current_hp < hp, "control");
        let hp = s.entity.npcs[&npc_id].current_hp;
        // 502: the target is below 10 percent of its hit points
        sp.cast_restriction = 502;
        s.land_spell_with(client, npc_id, &mob, &sp, None).await;
        assert_eq!(s.entity.npcs[&npc_id].current_hp, hp);
    }

    /// `DoCastingChecksOnTarget(true)` returns at once for the area types around the caster, the ring and the beam (spells.cpp:759-765): a
    /// point blank spell with a cast restriction its target fails is not refused as the cast begins, a single target one is, and the
    /// landing (`SpellOnTarget`'s call) checks it.
    #[tokio::test]
    async fn an_area_spell_is_not_checked_against_a_target_as_the_cast_begins() {
        let (mut s, client, npc_id) = zone_fixture();
        // 502: the target is below 10 percent of its hit points, the fixture NPC is not
        let mut sp = spell(979, 0, -20, 0, true);
        sp.cast_restriction = 502;
        for (tt, stops_at_begin) in [(4, false), (2, false), (44, false), (45, false), (5, true)] {
            sp.formula.target_type = tt;
            assert_eq!(
                s.target_restriction_fails(client, npc_id, &sp),
                stops_at_begin,
                "target type {tt} as the cast begins"
            );
            assert!(
                s.landing_restriction_fails(client, npc_id, &sp),
                "target type {tt} at the landing"
            );
        }
    }

    /// A cast from a script by an NPC is stopped by the spell's caster requirement and by the restriction
    /// its target must pass (`CastSpell`'s checks); a client is told which.
    #[tokio::test]
    async fn caster_requirement_and_target_restriction_stop_an_npc_cast() {
        let (mut s, client, npc_id) = zone_fixture();
        let mut sp = spell(971, 0, -20, 0, true);
        sp.formula.cast_time = 3000;
        // a single target spell (the stock row's type is an area one, which is no target to check as a cast begins)
        sp.formula.target_type = 5;
        let casting = |s: &Server| s.entity.npcs[&npc_id].mob.casting.is_casting();
        // the fixture NPC has 100 of 100 hit points: IS_HP_BELOW_50_PCT (510) fails for it
        sp.caster_requirement = 510;
        s.spells.insert_for_test(sp.clone());
        s.quest_cast_spell(npc_id, client, 971, -1).await;
        assert!(!casting(&s), "the caster does not pass");
        s.entity.npcs.get_mut(&npc_id).unwrap().current_hp = 40;
        s.quest_cast_spell(npc_id, client, 971, -1).await;
        assert!(casting(&s), "it does now");
        // the target restriction: the client has far more than 10 percent of its hit points
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.max_hp = 100;
            c.set_combat_hp(100);
        }
        s.entity.npcs.get_mut(&npc_id).unwrap().mob.casting.active = None;
        sp.caster_requirement = 0;
        sp.cast_restriction = 502;
        s.spells.insert_for_test(sp);
        s.quest_cast_spell(npc_id, client, 971, -1).await;
        assert!(!casting(&s));
        // an item click is stopped by it too
        let mut it = spell(973, 0, -20, 0, true);
        it.caster_requirement = 101;
        s.cast_spell_from_item_slot(client, npc_id, &std::sync::Arc::new(it), -1, 3000)
            .await;
        assert!(!s.entity.clients[&client].casting.is_casting());
        // a beneficial spell for out of combat only is stopped while an NPC hates the caster, and one for
        // combat only while none does (`can_cast_in_combat`, `can_cast_out_of_combat`)
        let mut rest = spell(974, 0, 20, 0, false);
        rest.formula.target_type = 6;
        rest.formula.good_effect = 1;
        (rest.extra.ints.in_combat, rest.extra.ints.out_of_combat) = (0, 1);
        assert!(rest.is_beneficial());
        assert!(!s.caster_requirement_fails(client, &rest));
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .vitals
            .aggro_count = 1;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        assert!(s.caster_requirement_fails(client, &rest));
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.len() >= 4 && b[..4] == 9190u32.to_le_bytes()),
            "You can not cast this spell while in combat."
        );
        (rest.extra.ints.in_combat, rest.extra.ints.out_of_combat) = (1, 0);
        assert!(!s.caster_requirement_fails(client, &rest));
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .vitals
            .aggro_count = 0;
        assert!(s.caster_requirement_fails(client, &rest));
        // both or neither: no limit
        (rest.extra.ints.in_combat, rest.extra.ints.out_of_combat) = (1, 1);
        assert!(!s.caster_requirement_fails(client, &rest));
        // a detrimental one looks at the target: out of combat only, and the NPC is not engaged
        let mut pull = spell(975, 0, -20, 0, true);
        pull.formula.target_type = 5;
        (pull.extra.ints.in_combat, pull.extra.ints.out_of_combat) = (0, 1);
        assert!(!pull.is_beneficial());
        assert!(!s.entity.npcs[&npc_id].is_engaged());
        assert!(!s.target_restriction_fails(client, npc_id, &pull));
        (pull.extra.ints.in_combat, pull.extra.ints.out_of_combat) = (1, 0);
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        assert!(s.target_restriction_fails(client, npc_id, &pull));
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .any(|(_, b)| b.len() >= 4 && b[..4] == 268u32.to_le_bytes()),
            "Your target looks unaffected."
        );
        // a client caster is told why
        let mut sp = spell(972, 0, -20, 0, true);
        sp.caster_requirement = 101;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        assert!(s.caster_requirement_fails(client, &sp));
        let told = s.entity.clients[&client].outbox.iter().any(|(_, b)| {
            String::from_utf8_lossy(b)
                .contains("Your spell is interrupted.  This spell will only work on dragons.")
        });
        assert!(told);
    }
}
