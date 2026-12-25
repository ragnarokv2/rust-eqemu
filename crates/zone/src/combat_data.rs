//! Zone data that feeds the existing eq-formulas combat, faction, and stats methods.

use std::collections::HashMap;

use eq_db_repos::tables::{
    base_data::BaseData as BaseRow, faction_association::FactionAssociation,
    faction_base_data::FactionBaseData, faction_list::FactionList,
    faction_list_mod::FactionListMod, faction_values::FactionValues, npc_faction::NpcFaction,
    npc_faction_entries::NpcFactionEntries, npc_types::NpcTypes, skill_caps::SkillCaps,
};
use eq_formulas::{faction::Faction, mob::special, stats::BaseData};

use crate::db::{Db, ok};

/// `skill_caps` by (class, level, skill). Every formula `Mob` asks it once per skill, so it has its
/// own hasher: the keys are three bytes from this server's database, not input to defend against.
pub type CapTable = HashMap<(u8, u8, u8), u16, std::hash::BuildHasherDefault<CapHasher>>;

/// (class, skill) to the last level of [`CapTable`], with its hasher
pub type MaxLevelTable = HashMap<(u8, u8), u8, std::hash::BuildHasherDefault<CapHasher>>;

/// The hasher of [`CapTable`]: the key's bytes side by side (no two keys alike), multiplied, and
/// the high half folded into the low bits the table indexes with.
#[derive(Clone, Copy, Default)]
pub struct CapHasher(u64);

impl std::hash::Hasher for CapHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u8(b);
        }
    }

    fn write_u8(&mut self, b: u8) {
        self.0 = (self.0 << 8) | u64::from(b);
    }

    fn finish(&self) -> u64 {
        let h = self.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^ (h >> 32)
    }
}

#[derive(Clone, Default)]
pub struct CombatData {
    pub base: Vec<BaseData>,
    pub caps: CapTable,
    /// `skill_max_level` of common/skill_caps.cpp by (class, skill): the last level the table has a row
    /// for, held to [`SKILL_CAP_MAX_LEVEL`] (empty in a hand built table: no clamp)
    pub cap_max_level: MaxLevelTable,
    pub npc_factions: HashMap<i32, i32>,
    pub factions: HashMap<i32, Faction>,
    /// `faction_list.name` (`GetFactionName`)
    pub faction_names: HashMap<i32, String>,
    /// `Zone::GetNPCFactionEntries`: one entry per faction id, the first row wins
    pub npc_faction_entries: HashMap<i32, Vec<NpcFactionEntries>>,
    /// `npc_faction.ignore_primary_assist`
    pub ignore_primary_assist: HashMap<i32, bool>,
    /// `Zone::GetFactionAssociation`
    pub faction_associations: HashMap<i32, FactionAssociation>,
    /// the formulas that have the last word on a skill cap (`Formulas::skill_cap`); the zone sets it
    /// at boot, upstream's until then
    pub formulas: crate::rules::FormulaHandle,
}

/// `skill_cap_max_level` of common/skill_caps.cpp. C++ reads `Character:SkillCapMaxLevel` in the initializer of
/// a global, before the rules are loaded, so it is always the rule's default (75) whatever the rule table says
/// (kept; a server that sets the rule, to -1 for "MaxLevel" for one, gets 75 all the same).
pub const SKILL_CAP_MAX_LEVEL: u8 = 75;

/// `SkillCaps::LoadSkillCaps`: per (class, skill) the highest level of the table, which a second row (and
/// every later one) holds to [`SKILL_CAP_MAX_LEVEL`]; a lone row keeps its own level.
pub(crate) fn cap_max_levels(rows: &[eq_db_repos::tables::skill_caps::SkillCaps]) -> MaxLevelTable {
    let mut m: HashMap<(u8, u8), (u8, u32)> = HashMap::new();
    for r in rows {
        let e = m.entry((r.class_id, r.skill_id)).or_insert((0, 0));
        e.0 = e.0.max(r.level);
        e.1 += 1;
    }
    m.into_iter()
        .map(|(k, (level, n))| {
            (
                k,
                if n > 1 {
                    level.min(SKILL_CAP_MAX_LEVEL)
                } else {
                    level
                },
            )
        })
        .collect()
}

/// `MIN_PERSONAL_FACTION` / `MAX_PERSONAL_FACTION` (common/features.h)
pub const MIN_PERSONAL_FACTION: i16 = -2000;
pub const MAX_PERSONAL_FACTION: i16 = 2000;

impl CombatData {
    /// The tables `load` reads.
    pub const TABLES: [&'static str; 8] = {
        use eq_db_repos::Entity;
        [
            BaseRow::TABLE,
            SkillCaps::TABLE,
            NpcFaction::TABLE,
            FactionList::TABLE,
            FactionListMod::TABLE,
            FactionBaseData::TABLE,
            NpcFactionEntries::TABLE,
            FactionAssociation::TABLE,
        ]
    };

    pub async fn load(db: &Db) -> Self {
        let Ok(mut conn) = db.conn().await else {
            return Self::default();
        };
        let base = ok(db.repo::<BaseRow>().all(&mut conn).await, "LoadBaseData");
        let caps = ok(db.repo::<SkillCaps>().all(&mut conn).await, "LoadSkillCaps");
        // Zone::LoadNPCFactions, Zone::LoadNPCFaction, Zone::LoadNPCFactionAssociations,
        // Zone::LoadNPCFactionAssociation, Zone::LoadFactionAssociations, Zone::LoadFactionAssociation: every row at
        // boot instead of the zone's NPCs' ones as they spawn (what a later spawn needs is already there)
        let npc = ok(
            db.repo::<NpcFaction>().all(&mut conn).await,
            "LoadNPCFaction",
        );
        let rows = ok(
            db.repo::<FactionList>().all(&mut conn).await,
            "LoadFactionData",
        );
        let mods = ok(
            db.repo::<FactionListMod>().all(&mut conn).await,
            "LoadFactionMods",
        );
        let base_data = ok(
            db.repo::<FactionBaseData>().all(&mut conn).await,
            "LoadFactionBaseData",
        );
        let entries = ok(
            db.repo::<NpcFactionEntries>().all(&mut conn).await,
            "LoadNPCFactionEntries",
        );
        let assoc = ok(
            db.repo::<FactionAssociation>().all(&mut conn).await,
            "LoadFactionAssociations",
        );
        let faction_names = rows.iter().map(|r| (r.id, r.name.clone())).collect();
        // LoadFactionData: every faction starts at the personal min and max
        let mut factions: HashMap<_, _> = rows
            .into_iter()
            .map(|row| {
                (
                    row.id,
                    Faction {
                        base: row.base,
                        min: MIN_PERSONAL_FACTION,
                        max: MAX_PERSONAL_FACTION,
                        ..Default::default()
                    },
                )
            })
            .collect();
        // faction_base_data: the personal min and max
        for row in base_data {
            if let Some(faction) = factions.get_mut(&i32::from(row.client_faction_id)) {
                faction.min = row.min;
                faction.max = row.max;
            }
        }
        let mut npc_faction_entries: HashMap<i32, Vec<NpcFactionEntries>> = HashMap::new();
        for e in entries {
            let list = npc_faction_entries
                .entry(e.npc_faction_id as i32)
                .or_default();
            // GetNPCFactionEntries lists one entry for each faction id
            if !list.iter().any(|x| x.faction_id == e.faction_id) {
                list.push(e);
            }
        }
        let ignore_primary_assist = npc
            .iter()
            .map(|r| (r.id, r.ignore_primary_assist != 0))
            .collect();
        for row in mods {
            if let Some(faction) = factions.get_mut(&(row.faction_id as i32)) {
                faction.mods.insert(row.mod_name, row.r#mod);
            }
        }
        Self {
            base: base
                .into_iter()
                .map(|row| BaseData {
                    level: row.level,
                    class: row.class_,
                    hp: row.hp,
                    mana: row.mana,
                    end: row.end,
                    hp_regen: row.hp_regen,
                    end_regen: row.end_regen,
                    hp_fac: row.hp_fac,
                    mana_fac: row.mana_fac,
                    end_fac: row.end_fac,
                })
                .collect(),
            cap_max_level: cap_max_levels(&caps),
            caps: caps
                .into_iter()
                .map(|row| ((row.class_id, row.level, row.skill_id), row.cap as u16))
                .collect(),
            npc_factions: npc
                .into_iter()
                .map(|row| (row.id, row.primaryfaction))
                .collect(),
            factions,
            faction_names,
            npc_faction_entries,
            ignore_primary_assist,
            faction_associations: assoc.into_iter().map(|a| (a.id, a)).collect(),
            formulas: Default::default(),
        }
    }

    /// `NPC::primary_faction` from `SetNPCFactionID` -> `GetFactionIDsForNPC`: a non-positive
    /// npc_faction_id is its own (special) primary faction.
    /// (`Zone::GetNPCFaction(id)->primaryfaction`)
    pub fn primary_faction(&self, npc_faction_id: i32) -> i32 {
        if npc_faction_id <= 0 {
            npc_faction_id
        } else {
            self.npc_factions.get(&npc_faction_id).copied().unwrap_or(0)
        }
    }

    pub fn cap(&self, class: u8, level: u8, skill: usize) -> u16 {
        // SkillCaps::GetSkillCap (common/skill_caps.cpp:51): no skill above `HIGHEST_SKILL + 1` has a cap (the id is not
        // cut to a byte: skill 263 is no skill 7)
        if skill > eq_formulas::mob::HIGHEST_SKILL + 1 {
            return 0;
        }
        // SkillCaps::GetSkillCap: a level above the class's last row takes that row
        let level = match self.cap_max_level.get(&(class, skill as u8)) {
            Some(&max) if level > max => max,
            _ => level,
        };
        let db_cap = self
            .caps
            .get(&(class, level, skill as u8))
            .copied()
            .unwrap_or_default();
        self.formulas.0.skill_cap(class, level, skill, db_cap)
    }

    /// Client::MaxSkill: the highest cap over every class of `class_mask` (`1 << class` bits, see
    /// `ZoneHooks::class_mask`); a stock character is its one class (mask 0 or `1 << class`).
    pub fn client_cap(&self, class: u8, class_mask: u32, level: u8, skill: usize) -> u16 {
        if class_mask == 0 || class_mask == crate::hooks::class_mask_bit(class) {
            return self.cap(class, level, skill);
        }
        (1u8..=16)
            .filter(|c| class_mask & (1u32 << c) != 0)
            .map(|c| self.cap(c, level, skill))
            .max()
            .unwrap_or_default()
    }
}

/// The character's faction values at zone-in: `ZoneDatabase::RemoveTempFactions` (the values a
/// temporary faction hit left are gone with the zone), then `LoadCharacterFactionValues`.
pub async fn character_factions(db: &Db, id: u32) -> HashMap<i32, i32> {
    let Ok(mut conn) = db.conn().await else {
        return HashMap::new();
    };
    ok(
        db.repo::<FactionValues>()
            .remove_temp_factions(&mut conn, id)
            .await,
        "RemoveTempFactions",
    );
    ok(
        db.repo::<FactionValues>()
            .get_where(&mut conn, &format!("char_id = {id}"))
            .await,
        "LoadFactionValues",
    )
    .into_iter()
    .map(|row| (row.faction_id, i32::from(row.current_value)))
    .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NpcCombatData {
    pub min_damage: u32,
    pub max_damage: u32,
    pub attack_delay: u32,
    pub attack_speed: f32,
    pub ac: i32,
    pub atk: i32,
    pub strength: i32,
    pub agility: i32,
    pub dexterity: i32,
    pub intelligence: i32,
    pub wisdom: i32,
    /// npc_types.mana / mana_regen_rate
    pub mana: i64,
    pub mana_regen: i64,
    pub accuracy: i32,
    pub avoidance: i32,
    pub resists: [i32; 7],
    pub heroic_strikethrough: i32,
    /// npc_types.slow_mitigation (percent of a slow that does not apply)
    pub slow_mitigation: i32,
    pub faction: i32,
    /// npc_types.faction_amount
    pub faction_amount: i32,
    /// npc_types.always_aggro
    pub always_aggro: bool,
    pub kill_exp_mod: i32,
    pub skill: usize,
    pub secondary_skill: usize,
    pub attack_count: i16,
    pub stamina: i32,
    pub charisma: i32,
    /// npc_types.hp_regen_rate / hp_regen_per_second
    pub hp_regen: i64,
    pub hp_regen_per_second: i64,
    /// npc_types.spellscale / healscale
    pub spell_scale: f32,
    pub heal_scale: f32,
    /// npc_types.charm_*: what a charmed NPC fights with (0 keeps the normal value); the delay in the same
    /// units as `attack_delay`, the damages raw
    pub charm_ac: i32,
    pub charm_min_dmg: u32,
    pub charm_max_dmg: u32,
    pub charm_attack_delay: u32,
    pub charm_accuracy_rating: i32,
    pub charm_avoidance_rating: i32,
    pub charm_atk: i32,
}

impl From<&NpcTypes> for NpcCombatData {
    fn from(n: &NpcTypes) -> Self {
        Self {
            min_damage: n.mindmg,
            max_damage: n.maxdmg,
            attack_delay: u32::from(n.attack_delay) * 100,
            attack_speed: n.attack_speed,
            ac: i32::from(n.AC),
            atk: n.ATK,
            strength: n.STR as i32,
            agility: n.AGI as i32,
            dexterity: n.DEX as i32,
            intelligence: n._INT as i32,
            wisdom: n.WIS as i32,
            mana: n.mana,
            mana_regen: n.mana_regen_rate,
            accuracy: n.Accuracy,
            avoidance: n.Avoidance as i32,
            resists: [
                i32::from(n.MR),
                i32::from(n.FR),
                i32::from(n.CR),
                i32::from(n.PR),
                i32::from(n.DR),
                i32::from(n.Corrup),
                i32::from(n.PhR),
            ],
            heroic_strikethrough: n.heroic_strikethrough,
            slow_mitigation: i32::from(n.slow_mitigation),
            faction: n.npc_faction_id,
            faction_amount: n.faction_amount,
            always_aggro: n.always_aggro != 0,
            kill_exp_mod: n.exp_mod,
            skill: n.prim_melee_type as usize,
            secondary_skill: n.sec_melee_type as usize,
            attack_count: n.attack_count,
            stamina: n.STA as i32,
            charisma: n.CHA as i32,
            hp_regen: n.hp_regen_rate,
            hp_regen_per_second: n.hp_regen_per_second,
            charm_ac: i32::from(n.charm_ac),
            charm_min_dmg: n.charm_min_dmg.max(0) as u32,
            charm_max_dmg: n.charm_max_dmg.max(0) as u32,
            charm_attack_delay: u32::from(n.charm_attack_delay.max(0) as u8) * 100,
            charm_accuracy_rating: n.charm_accuracy_rating,
            charm_avoidance_rating: n.charm_avoidance_rating,
            charm_atk: n.charm_atk,
            spell_scale: n.spellscale,
            heal_scale: n.healscale,
        }
    }
}

/// The entries of an NPC type's `special_abilities` column ("id,value[,param ...]^..."): the
/// id, the value and the parameter fields that follow. An entry without an id under
/// `special::MAX` is skipped.
fn ability_entries(input: &str) -> impl Iterator<Item = (usize, i32, std::str::Split<'_, char>)> {
    input.split('^').filter_map(|ability| {
        let mut fields = ability.split(',');
        let id = fields
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&id| id < special::MAX)?;
        let value = fields
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();
        Some((id, value, fields))
    })
}

/// The value and the parameters of every ability of the column.
pub fn abilities(
    input: &str,
) -> (
    [i32; special::MAX],
    [[i32; special::MAX_PARAMETERS]; special::MAX],
) {
    let mut values = [0; special::MAX];
    let mut params = [[0; special::MAX_PARAMETERS]; special::MAX];
    abilities_into(input, &mut values, &mut params);
    (values, params)
}

/// [`abilities`] written over two zeroed tables in place (2.3 KB that `npc_mob` would otherwise
/// copy into its `Mob`).
pub fn abilities_into(
    input: &str,
    values: &mut [i32; special::MAX],
    params: &mut [[i32; special::MAX_PARAMETERS]; special::MAX],
) {
    for (id, value, fields) in ability_entries(input) {
        values[id] = value;
        for (parameter, field) in params[id].iter_mut().zip(fields) {
            *parameter = field.parse().unwrap_or_default();
        }
    }
}

/// What [`abilities`] has for the one ability `id`, without the two tables: for the code that
/// asks about one ability every pass.
pub fn ability(input: &str, id: usize) -> (i32, [i32; special::MAX_PARAMETERS]) {
    let mut found = (0, [0; special::MAX_PARAMETERS]);
    for (_, value, fields) in ability_entries(input).filter(|&(i, ..)| i == id) {
        found.0 = value;
        for (parameter, field) in found.1.iter_mut().zip(fields) {
            *parameter = field.parse().unwrap_or_default();
        }
    }
    found
}

#[cfg(test)]
mod cap_table_tests {
    use super::*;
    use std::hash::BuildHasher;

    /// Every (class, level, skill) a table can hold hashes apart, and the bits the table uses
    /// (the low ones for the bucket, the top seven for the tag) are spread as a random hash's
    /// would be.
    #[test]
    fn the_cap_hasher_spreads_the_keys() {
        let build = std::hash::BuildHasherDefault::<CapHasher>::default();
        let mut hashes = Vec::new();
        for class in 0..=16u8 {
            for level in 0..=100u8 {
                for skill in 0..=eq_formulas::mob::HIGHEST_SKILL as u8 {
                    hashes.push(build.hash_one((class, level, skill)));
                }
            }
        }
        let n = hashes.len();
        let distinct = |f: &dyn Fn(u64) -> u64| {
            hashes
                .iter()
                .map(|&h| f(h))
                .collect::<std::collections::HashSet<_>>()
                .len()
        };
        assert_eq!(distinct(&|h| h), n);
        // 2^18 buckets for these keys: a random hash fills about 0.8 n of them
        let buckets = distinct(&|h| h & ((1 << 18) - 1));
        assert!(buckets * 10 > n * 7, "{buckets} of {n}");
        assert_eq!(distinct(&|h| h >> 57), 128);
        // and the table works as a map
        let mut caps = CapTable::default();
        caps.insert((1, 50, 7), 100);
        caps.insert((7, 50, 1), 200);
        assert_eq!(caps.get(&(1, 50, 7)), Some(&100));
        assert_eq!(caps.get(&(7, 50, 1)), Some(&200));
        assert_eq!(caps.get(&(50, 1, 7)), None);
    }
}

#[cfg(test)]
mod ability_tests {
    use super::*;

    /// `ability` and `abilities_into` against `abilities`, with a repeated id (the later entry
    /// wins, and keeps the parameters it does not list), ids out of range and fields that are not
    /// numbers.
    #[test]
    fn one_ability_is_what_the_tables_have() {
        for input in [
            "",
            "1,1^21,1",
            "5,1,100,2",
            "2,1,10,1200,5,6,7,8,9,10,11,12^57,1,3",
            "2,1,10,20,30^2,0,7",
            "58,1^x,1^3^4,y,z,9^^,,^7,1,",
            "31,1,40^32,1,60^31,1",
        ] {
            let (values, params) = abilities(input);
            for id in 0..special::MAX {
                assert_eq!(
                    ability(input, id),
                    (values[id], params[id]),
                    "{input:?} {id}"
                );
            }
            let mut into = (
                [0; special::MAX],
                [[0; special::MAX_PARAMETERS]; special::MAX],
            );
            abilities_into(input, &mut into.0, &mut into.1);
            assert_eq!(into, (values, params), "{input:?}");
        }
        assert_eq!(
            ability("2,1,10,20,30^2,0,7", 2),
            (0, [7, 20, 30, 0, 0, 0, 0, 0, 0])
        );
        assert_eq!(abilities("5,1,100,2").1[5][..2], [100, 2]);
    }
}

#[cfg(test)]
mod client_cap_tests {
    use super::*;

    #[test]
    fn client_cap_is_the_highest_over_the_mask_and_stock_for_one_class() {
        let mut d = CombatData::default();
        d.caps.insert((1, 50, 7), 100); // Warrior
        d.caps.insert((9, 50, 7), 220); // Rogue
        assert_eq!(d.client_cap(1, 1 << 1, 50, 7), 100);
        assert_eq!(d.client_cap(1, 0, 50, 7), 100);
        assert_eq!(d.client_cap(1, (1 << 1) | (1 << 9), 50, 7), 220);
        assert_eq!(d.client_cap(1, (1 << 1) | (1 << 9), 50, 8), 0);
    }

    /// `SkillCaps::GetSkillCap` returns nothing for a skill above `HIGHEST_SKILL + 1` (skill_caps.cpp:51); the id was cut
    /// to a byte before, so skill 263 had the cap of skill 7.
    #[test]
    fn a_skill_id_above_the_highest_has_no_cap() {
        let mut d = CombatData::default();
        d.caps.insert((1, 50, 7), 100);
        d.caps.insert((1, 50, 78), 5);
        assert_eq!(d.cap(1, 50, 7), 100);
        assert_eq!(d.cap(1, 50, 263), 0);
        assert_eq!(d.client_cap(1, 0, 50, 263), 0);
        assert_eq!(d.client_cap(1, (1 << 1) | (1 << 9), 50, 263), 0);
        // the last id upstream still looks up is `HIGHEST_SKILL + 1`
        assert_eq!(d.cap(1, 50, 78), 5);
        assert_eq!(d.cap(1, 50, 79), 0);
    }
}
