//! Faction: con from a faction value, the race/class/deity mods, special (negative) faction ids,
//! the client's standing with an NPC and personal faction changes (common/faction.cpp,
//! zone/client.cpp, zone/zonedb.cpp, zone/mob.cpp).

use crate::Rules;
use crate::mob::{Mob, class, player_class_bit};
use crate::rng::EqRandom;
use std::collections::HashMap;

/// `FACTION_VALUE` (common/faction.h)
pub mod value {
    pub const ALLY: i32 = 1;
    pub const WARMLY: i32 = 2;
    pub const KINDLY: i32 = 3;
    pub const AMIABLY: i32 = 4;
    pub const INDIFFERENTLY: i32 = 5;
    pub const APPREHENSIVELY: i32 = 6;
    pub const DUBIOUSLY: i32 = 7;
    pub const THREATENINGLY: i32 = 8;
    pub const SCOWLS: i32 = 9;
}
use value::*;

/// `FactionMods` (common/faction.h)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FactionMods {
    pub base: i32,
    pub min: i16,
    pub max: i16,
    pub class_mod: i32,
    pub race_mod: i32,
    pub deity_mod: i32,
}

/// One `faction_list` record with its `faction_list_mod` rows (`mods` keyed `c<class>`, `r<race>`,
/// `d<deity>`), as `Faction` in common/faction.h.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Faction {
    pub base: i16,
    pub min: i16,
    pub max: i16,
    pub mods: HashMap<String, i16>,
}

/// `CalculateFaction`
pub fn calculate_faction(r: &Rules, fm: Option<&FactionMods>, character_value: i32) -> i32 {
    let mut v = character_value;
    if let Some(fm) = fm {
        v += fm.base + fm.class_mod + fm.race_mod + fm.deity_mod;
    }
    [
        (r.faction_ally_faction_minimum, ALLY),
        (r.faction_warmly_faction_minimum, WARMLY),
        (r.faction_kindly_faction_minimum, KINDLY),
        (r.faction_amiably_faction_minimum, AMIABLY),
        (r.faction_indifferently_faction_minimum, INDIFFERENTLY),
        (r.faction_apprehensively_faction_minimum, APPREHENSIVELY),
        (r.faction_dubiously_faction_minimum, DUBIOUSLY),
        (r.faction_threateningly_faction_minimum, THREATENINGLY),
    ]
    .iter()
    .find(|(min, _)| v >= *min)
    .map_or(SCOWLS, |&(_, f)| f)
}

const HUMAN: i32 = 1;
const BARBARIAN: i32 = 2;
const ERUDITE: i32 = 3;
const WOOD_ELF: i32 = 4;
const HIGH_ELF: i32 = 5;
const DARK_ELF: i32 = 6;
const HALF_ELF: i32 = 7;
const DWARF: i32 = 8;
const TROLL: i32 = 9;
const OGRE: i32 = 10;
const HALFLING: i32 = 11;
const GNOME: i32 = 12;
const NERIAK_CITIZEN: i32 = 77;
const HALAS_CITIZEN: i32 = 90;
const VAHSHIR: i32 = 130;

/// `IsOfEqualRace`
pub fn is_of_equal_race(r1: i32, r2: i32) -> bool {
    r1 == r2 || (r1 == DARK_ELF && r2 == NERIAK_CITIZEN) || (r1 == BARBARIAN && r2 == HALAS_CITIZEN)
}

/// `IsOfIndiffRace`
pub fn is_of_indiff_race(r1: i32, r2: i32) -> bool {
    if r1 == r2 {
        return true;
    }
    match r1 {
        DARK_ELF | OGRE | TROLL => matches!(r2, OGRE | TROLL | DARK_ELF),
        HUMAN | BARBARIAN | HALF_ELF | GNOME | HALFLING | WOOD_ELF => {
            matches!(
                r2,
                HUMAN
                    | BARBARIAN
                    | ERUDITE
                    | HALF_ELF
                    | GNOME
                    | HALFLING
                    | DWARF
                    | HIGH_ELF
                    | WOOD_ELF
            )
        }
        ERUDITE => matches!(r2, HUMAN | HALF_ELF),
        DWARF => matches!(r2, HALFLING | GNOME),
        HIGH_ELF => r2 == WOOD_ELF,
        VAHSHIR => true,
        _ => false,
    }
}

/// `ZoneDatabase::GetFactionData`. `faction` is `faction_array[faction_id]`: `None` when the id is
/// out of range or has no record (the C++ returns false).
pub fn faction_data(
    faction: Option<&Faction>,
    class_mod: u32,
    race_mod: u32,
    deity_mod: u32,
) -> Option<FactionMods> {
    let f = faction?;
    let get = |prefix: char, id: u32| {
        if id > 0 {
            f.mods.get(&format!("{prefix}{id}")).copied().unwrap_or(0) as i32
        } else {
            0
        }
    };
    Some(FactionMods {
        base: f.base as i32,
        min: f.min,
        max: f.max,
        class_mod: get('c', class_mod),
        race_mod: get('r', race_mod),
        deity_mod: get('d', deity_mod),
    })
}

/// `Mob::GetSpecialFactionCon`. `me` and `other` are already `GetOwnerOrSelf()`; `None` other is
/// a null `iOther`.
pub fn special_faction_con(me: &Mob, other: Option<&Mob>) -> i32 {
    let Some(other) = other else {
        return INDIFFERENTLY;
    };
    let (self_ai, other_ai) = (me.ai_controlled, other.ai_controlled);
    let (self_pf, other_pf) = (me.primary_faction, other.primary_faction);
    if self_pf >= 0 && self_ai {
        return INDIFFERENTLY;
    }
    if other_pf >= 0 {
        return INDIFFERENTLY;
    }
    let both_ai = self_ai && other_ai;
    let same = self_pf == other_pf;
    // (player value, AI value on special values, AI value on the same value, AI value on another)
    match other_pf {
        -2 => {
            if both_ai {
                ALLY
            } else {
                INDIFFERENTLY
            }
        }
        -3 => {
            if both_ai {
                ALLY
            } else {
                DUBIOUSLY
            }
        }
        -4 => {
            if both_ai {
                ALLY
            } else {
                SCOWLS
            }
        }
        -5 => INDIFFERENTLY,
        -6 => {
            if both_ai {
                INDIFFERENTLY
            } else {
                DUBIOUSLY
            }
        }
        -7 => {
            if both_ai {
                INDIFFERENTLY
            } else {
                SCOWLS
            }
        }
        -10..=-8 => {
            let player = [INDIFFERENTLY, DUBIOUSLY, SCOWLS][(-8 - other_pf) as usize];
            if both_ai {
                if same { ALLY } else { INDIFFERENTLY }
            } else {
                player
            }
        }
        -13..=-11 => {
            let player = [INDIFFERENTLY, DUBIOUSLY, SCOWLS][(-11 - other_pf) as usize];
            if both_ai {
                if same { ALLY } else { SCOWLS }
            } else {
                player
            }
        }
        _ => INDIFFERENTLY,
    }
}

/// The NPC side of `Client::GetFactionLevel`.
#[derive(Clone, Copy, Debug)]
pub struct FactionTarget<'a> {
    pub npc: &'a Mob,
    /// `tnpc->GetOwner()`
    pub owner: Option<&'a Mob>,
}

impl Mob {
    /// `Client::_GetFactionLevel`. `faction` is the record for `faction_id` (see [`faction_data`]);
    /// `zone_can_do_combat` is `zone->CanDoCombat()`.
    #[allow(clippy::too_many_arguments)]
    fn faction_level_for_class(
        &self,
        r: &Rules,
        char_id: u32,
        race: u32,
        player_class: u32,
        deity: u32,
        faction_id: i32,
        faction: Option<&Faction>,
        t: FactionTarget,
        zone_can_do_combat: bool,
    ) -> i32 {
        if faction_id < 0 {
            return special_faction_con(self, Some(t.owner.unwrap_or(t.npc)));
        }
        if r.custom_multiclassing_enabled
            && self.has_class(r, class::ROGUE)
            && self.sneaking
            && self.hidden
        {
            return INDIFFERENTLY;
        }
        if self.feigned || !zone_can_do_combat {
            return INDIFFERENTLY;
        }
        if self.invisible_undead && !t.npc.see_invis_undead {
            return INDIFFERENTLY;
        }
        if self.invisible {
            return INDIFFERENTLY;
        }
        if let Some(o) = t.owner
            && o.is_client
        {
            return if char_id == o.char_id {
                AMIABLY
            } else {
                INDIFFERENTLY
            };
        }
        if faction_id <= 0 {
            return INDIFFERENTLY;
        }
        let mut fac = INDIFFERENTLY;
        if let Some(fm) = faction_data(faction, player_class, race, deity) {
            let v = self.char_faction + self.faction_bonus + self.item_faction_bonus;
            fac = calculate_faction(r, Some(&fm), v);
        }
        if t.npc.is_npc && t.npc.merchant_type != 0 && (fac == THREATENINGLY || fac == SCOWLS) {
            fac = DUBIOUSLY;
        }
        if fac != SCOWLS && t.npc.check_aggro {
            fac = THREATENINGLY;
        }
        fac
    }

    /// `Client::GetFactionLevel` (NMS: with multiclassing, the best standing of any of the classes).
    /// `self` is the client, `char_faction` its `GetCharacterFactionLevel(faction_id)`.
    #[allow(clippy::too_many_arguments)]
    pub fn faction_level(
        &self,
        r: &Rules,
        char_id: u32,
        race: u32,
        player_class: u32,
        deity: u32,
        faction_id: i32,
        faction: Option<&Faction>,
        target: Option<FactionTarget>,
        zone_can_do_combat: bool,
    ) -> i32 {
        let Some(t) = target else { return ALLY };
        if r.custom_multiclassing_enabled {
            let bits = self.classes_bits(r);
            return (class::WARRIOR..=class::BERSERKER)
                .filter(|&c| bits & player_class_bit(c) != 0)
                .map(|c| {
                    self.faction_level_for_class(
                        r,
                        char_id,
                        race,
                        c as u32,
                        deity,
                        faction_id,
                        faction,
                        t,
                        zone_can_do_combat,
                    )
                })
                .fold(SCOWLS, i32::min);
        }
        self.faction_level_for_class(
            r,
            char_id,
            race,
            player_class,
            deity,
            faction_id,
            faction,
            t,
            zone_can_do_combat,
        )
    }

    /// `Client::UpdatePersonalFaction`: the new value, and whether the C++ writes it to the database.
    pub fn update_personal_faction(
        &self,
        mut npc_value: i32,
        mut current: i32,
        min: i32,
        max: i32,
        rng: &mut impl EqRandom,
    ) -> (i32, bool) {
        if self.itembonuses.heroic_cha != 0 {
            let faction_mod = self.itembonuses.heroic_cha / 5;
            if npc_value * faction_mod / 100 != 0 {
                npc_value += npc_value * faction_mod / 100;
            } else if rng.int(0, 100) < faction_mod {
                npc_value *= 2;
            }
        }
        let mut repair = false;
        let mut change = false;
        if current > max {
            current = max;
            repair = true;
        } else if current < min {
            current = min;
            repair = true;
        } else if self.gm != 1
            && npc_value != 0
            && ((npc_value > 0 && current != max) || (npc_value < 0 && current != min))
        {
            change = true;
        }
        if change || repair {
            current += npc_value;
            if current > max {
                current = max;
            } else if current < min {
                current = min;
            }
        }
        (current, change || repair)
    }

    /// `Client::GetModCharacterFactionLevel`: personal value plus base and race/class/deity mods and
    /// the faction bonuses (`faction` as in [`faction_data`]).
    pub fn mod_character_faction_level(&self, faction: Option<&Faction>) -> i32 {
        let mut modded = self.char_faction;
        if let Some(fm) = faction_data(faction, self.class as u32, self.faction_race, self.deity) {
            modded += fm.base + fm.class_mod + fm.race_mod + fm.deity_mod;
            modded += self.faction_bonus;
            modded += self.item_faction_bonus;
        }
        modded
    }
}
