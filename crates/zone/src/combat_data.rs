//! Zone data that feeds the existing eq-formulas combat, faction, and stats methods.

use std::collections::HashMap;

use eq_db_repos::tables::{
    base_data::BaseData as BaseRow, faction_list::FactionList, faction_list_mod::FactionListMod,
    faction_values::FactionValues, npc_faction::NpcFaction, npc_types::NpcTypes,
    skill_caps::SkillCaps,
};
use eq_formulas::{faction::Faction, mob::special, stats::BaseData};

use crate::db::{Db, ok};

#[derive(Default)]
pub struct CombatData {
    pub base: Vec<BaseData>,
    pub caps: HashMap<(u8, u8, u8), u16>,
    pub npc_factions: HashMap<i32, i32>,
    pub factions: HashMap<i32, Faction>,
}

impl CombatData {
    pub async fn load(db: &Db) -> Self {
        let Ok(mut conn) = db.conn().await else {
            return Self::default();
        };
        let base = ok(db.repo::<BaseRow>().all(&mut conn).await, "LoadBaseData");
        let caps = ok(db.repo::<SkillCaps>().all(&mut conn).await, "LoadSkillCaps");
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
        let mut factions: HashMap<_, _> = rows
            .into_iter()
            .map(|row| {
                (
                    row.id,
                    Faction {
                        base: row.base,
                        ..Default::default()
                    },
                )
            })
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
            caps: caps
                .into_iter()
                .map(|row| ((row.class_id, row.level, row.skill_id), row.cap as u16))
                .collect(),
            npc_factions: npc
                .into_iter()
                .map(|row| (row.id, row.primaryfaction))
                .collect(),
            factions,
        }
    }

    pub fn cap(&self, class: u8, level: u8, skill: usize) -> u16 {
        self.caps
            .get(&(class, level, skill as u8))
            .copied()
            .unwrap_or_default()
    }
}

pub async fn character_factions(db: &Db, id: u32) -> HashMap<i32, i32> {
    let Ok(mut conn) = db.conn().await else {
        return HashMap::new();
    };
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
    pub accuracy: i32,
    pub avoidance: i32,
    pub resists: [i32; 7],
    pub heroic_strikethrough: i32,
    pub faction: i32,
    pub kill_exp_mod: i32,
    pub skill: usize,
    pub secondary_skill: usize,
    pub attack_count: i16,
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
            faction: n.npc_faction_id,
            kill_exp_mod: n.exp_mod,
            skill: n.prim_melee_type as usize,
            secondary_skill: n.sec_melee_type as usize,
            attack_count: n.attack_count,
        }
    }
}

pub fn abilities(
    input: &str,
) -> (
    [i32; special::MAX],
    [[i32; special::MAX_PARAMETERS]; special::MAX],
) {
    let mut values = [0; special::MAX];
    let mut params = [[0; special::MAX_PARAMETERS]; special::MAX];
    for ability in input.split('^') {
        let mut fields = ability.split(',');
        let Some(id) = fields
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&id| id < special::MAX)
        else {
            continue;
        };
        values[id] = fields
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();
        for (parameter, field) in params[id].iter_mut().zip(fields) {
            *parameter = field.parse().unwrap_or_default();
        }
    }
    (values, params)
}
