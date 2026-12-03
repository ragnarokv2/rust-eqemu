//! `Mob::PassCastRestriction` (spell_effects.cpp, upstream 1d9cb5c): the SpellRestriction ids of a spell's
//! `CastRestriction` (the target must pass) and of the limit value of SE_CurrentHP / SE_CurrentHPOnce and the
//! trigger effects SE_TriggerOnReqTarget 442 / SE_TriggerOnReqCaster 443 (`Mob::TryTriggerOnCastRequirement`).
//! The single condition cases are generated from the C++ switch; the cases with blocks, the ranges and the ids
//! upstream lets through unhandled ("not handled, just allow them to pass") are written out below.
//! Kept C++ quirks: `IS_NOT_ANIMAL_OR_HUMANOID` is true for everything (an `||` of two `!=`), `IS_LEVEL_ABOVE_34`
//! tests `< 34`, `IS_GIANT` is true for giants, `IS_END_OR_MANA_*` read the endurance of a non client as 0.
//! Not ported: the caster requirement field of the spell and the cast restriction message (the spells table of
//! this port has neither the caster requirement column nor the dstr strings), stances, expansion locks and
//! achievements (they pass, as upstream), `IsBot` / `IsMerc` (never).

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
                crate::combat::can_dual_wield(c, &self.combat_data)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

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
}
