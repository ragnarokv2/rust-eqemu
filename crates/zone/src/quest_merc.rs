//! What `lua_merc.cpp` reads and does on a `Merc` (zone/lua_merc.cpp, zone/merc.cpp): answered to the Lua
//! layer through `QuestHost::mob_get` (the keys below) and `MobOp::Set`. Every key is `None` for an entity that
//! is no merc.

use crate::Server;

/// The `mob_get` keys of a merc (the Lua method names of lua_merc.cpp, plus `MercHasOwner`).
pub(crate) const KEYS: &[&str] = &[
    "GetCostFormula",
    "GetHatedCount",
    "GetMaxMeleeRangeToTarget",
    "GetMercenaryCharacterID",
    "GetMercenaryID",
    "GetMercenaryNameType",
    "GetMercenaryOwner",
    "GetMercenarySubtype",
    "GetMercenaryTemplateID",
    "GetMercenaryType",
    "GetOwnerOrSelf",
    "GetProficiencyID",
    "GetStance",
    "GetTierID",
    "HasOrMayGetAggro",
    "IsMercenaryCaster",
    "IsMercenaryCasterCombatRange",
    "MercHasOwner",
    "UseDiscipline",
];

/// zone/merc.h `MercAISpellRange`
const MERC_AI_SPELL_RANGE: f32 = 100.0;
/// zone/merc.h `HEALER` and `CASTERDPS`: the classes `IsMercCaster` names
const HEALER: u8 = 2;
const CASTERDPS: u8 = 12;

fn b(v: bool) -> f64 {
    f64::from(u8::from(v))
}

/// `Race::LavaDragon`, `Wurm`, `GhostDragon`: the races of a fixed size
fn fixed_size(race: u16) -> bool {
    matches!(race, 49 | 158 | 196)
}

/// `Merc::GetMaxMeleeRangeToTarget` (zone/merc.cpp:3932): the squared reach from the bigger of the two sizes.
pub fn max_melee_range(size: f32, race: u16, other_size: f32, other_race: u16) -> f32 {
    let (mut size_mod, mut other_mod) = (size, other_size);
    if fixed_size(race) {
        size_mod = 60.0;
    } else if size_mod < 6.0 {
        size_mod = 8.0;
    }
    if fixed_size(other_race) {
        other_mod = 60.0;
    } else if other_mod < 6.0 {
        other_mod = 8.0;
    }
    if other_mod > size_mod {
        size_mod = other_mod;
    }
    // this could still use some work, but for now it's an improvement....
    if size_mod > 29.0 {
        size_mod = size_mod * size_mod;
    } else if size_mod > 19.0 {
        size_mod = size_mod * size_mod * 2.0;
    } else {
        size_mod = size_mod * size_mod * 4.0;
    }
    // prevention of ridiculously sized hit boxes
    if size_mod > 10000.0 {
        size_mod /= 7.0;
    }
    size_mod
}

impl Server {
    pub(crate) fn quest_merc_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let n = self.entity.npcs.get(&id)?;
        let m = n.merc.as_deref()?;
        let owner_in_zone = self.entity.clients.contains_key(&m.owner);
        // the other mob of a call (`target`)
        let other = |a: f64| {
            let t = a as i64 as u16;
            self.entity
                .npcs
                .get(&t)
                .map(|o| (o.size, o.race, o.position))
                .or_else(|| {
                    self.entity
                        .clients
                        .get(&t)
                        .map(|c| (c.size, c.race, c.position))
                })
        };
        Some(match key {
            "GetCostFormula" => f64::from(m.cost_formula),
            // `_hatedCount`, raised by Merc::AI_Process
            "GetHatedCount" => f64::from(m.ai.hated_count),
            "GetMaxMeleeRangeToTarget" => match other(args[0]) {
                Some((size, race, _)) => f64::from(max_melee_range(n.size, n.race, size, race)),
                None => 0.0,
            },
            "GetMercenaryCharacterID" => f64::from(m.owner_character_id),
            "GetMercenaryID" => f64::from(m.merc_id),
            // MercNameType: no template column sets it (zone/zone.cpp:736)
            "GetMercenaryNameType" => 0.0,
            "GetMercenaryOwner" => f64::from(if owner_in_zone { m.owner } else { 0 }),
            "GetMercenarySubtype" => f64::from(m.merc_sub_type),
            "GetMercenaryTemplateID" => f64::from(m.template_id),
            "GetMercenaryType" => f64::from(m.merc_type),
            "GetOwnerOrSelf" => f64::from(if owner_in_zone { m.owner } else { id }),
            "GetProficiencyID" => f64::from(m.proficiency_id),
            "GetStance" => f64::from(m.stance as u8),
            "GetTierID" => f64::from(m.tier_id),
            "HasOrMayGetAggro" => b(self.merc_may_get_aggro(id)),
            "IsMercenaryCaster" => b(matches!(n.class_, HEALER | CASTERDPS)),
            "IsMercenaryCasterCombatRange" => match other(args[0]) {
                Some((_, _, p)) => {
                    // half the squared spell range, in x and y
                    let range = MERC_AI_SPELL_RANGE * MERC_AI_SPELL_RANGE * 0.5;
                    let d = (n.position[0] - p[0]).powi(2) + (n.position[1] - p[1]).powi(2);
                    b(d <= range)
                }
                None => 0.0,
            },
            "MercHasOwner" => b(owner_in_zone),
            // Lua_Merc::UseDiscipline casts, so it is `quest_mob_query_mut`'s (`MobQuery::UseDiscipline`)
            "UseDiscipline" => 0.0,
            _ => return None,
        })
    }

    /// `Merc::HasOrMayGetAggro` (zone/merc.cpp:2119): the merc has the top hate of its target, or "90%" of it
    /// by upstream's unsigned arithmetic: `(uint8)((my / top) * 100) > 90` is true for `my` equal to `top` only
    /// (the division is of integers).
    fn merc_may_get_aggro(&self, id: u16) -> bool {
        let Some(target) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.combat.target)
            .and_then(|t| self.entity.npcs.get(&t))
        else {
            return false;
        };
        let Some(top) = target.combat.hate.target() else {
            return false;
        };
        if top == id {
            return true;
        }
        let my = target.combat.hate.hate_of(id) as u32;
        let top_amt = target.combat.hate.hate_of(top) as u32;
        my > 0 && top_amt > 0 && ((my / top_amt).wrapping_mul(100) as u8) > 90
    }

    /// `MobOp::Set` keys of a merc: `Sit`/`Stand` (`Merc::Sit` stops it moving, then sits), `ScaleStats`
    /// (`Merc::ScaleStats`, zone/merc.cpp:4510) and `MercSuspend` (async, `quest_merc_suspend`). False when the
    /// key is not one of these or the entity is no merc.
    pub(crate) fn quest_merc_set(&mut self, id: u16, key: &str, a: [f64; 4]) -> bool {
        if !self.entity.npcs.get(&id).is_some_and(|n| n.merc.is_some()) {
            return false;
        }
        match key {
            "Sit" => {
                self.quest_set_appearance(id, 1);
            }
            "Stand" => {
                self.quest_set_appearance(id, 0);
            }
            "ScaleStats" => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    scale_stats(n, a[0] as i64 as i32, a[1] != 0.0);
                }
            }
            _ => return false,
        }
        true
    }
}

/// `Merc::ScaleStats(scalepercent, setmax)` on the live merc: the maxima scale (the base values are what
/// `merc_calc_vitals` reads, so the type's are scaled in step); `setmax` also fills the current values.
/// shortcut: only health, mana and endurance, which the vitals use; the other stats are read from the type
/// the merc was built from and scale at the next load. Upgrade with the merc stats phase.
fn scale_stats(n: &mut crate::npc::Npc, scalepercent: i32, setmax: bool) {
    if scalepercent <= 0 {
        return;
    }
    let rate = scalepercent as f32 / 100.0;
    if (n.max_hp as f32 * rate) as i64 > 1 {
        n.max_hp = (n.max_hp as f32 * rate) as i64;
        if setmax {
            n.current_hp = n.max_hp;
        }
    }
    if n.max_mana != 0 {
        n.max_mana = (n.max_mana as f32 * rate) as i64;
        if setmax {
            n.mana = n.max_mana;
        }
    }
    if n.max_end != 0 {
        n.max_end = (n.max_end as f32 * rate) as i64;
        if setmax {
            n.endurance = n.max_end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// zone/merc.cpp:3932: the squared reach from the bigger size: small mobs count as size 8, a size under 20
    /// is x4, under 30 x2, and a result over 10000 is divided by 7; the dragons and the wurm are size 60.
    #[test]
    fn melee_reach_follows_the_bigger_size() {
        assert_eq!(max_melee_range(5.0, 1, 5.0, 1), 8.0 * 8.0 * 4.0);
        assert_eq!(max_melee_range(6.0, 1, 25.0, 1), 25.0 * 25.0 * 2.0);
        assert_eq!(max_melee_range(35.0, 1, 6.0, 1), 35.0 * 35.0);
        assert_eq!(max_melee_range(6.0, 49, 6.0, 1), 3600.0);
        assert_eq!(max_melee_range(120.0, 1, 6.0, 1), 120.0 * 120.0 / 7.0);
    }
}
