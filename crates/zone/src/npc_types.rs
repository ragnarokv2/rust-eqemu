//! ZoneDatabase::LoadNPCTypesData (zone/zonedb.cpp) and the NPCType fields (zone/zonedump.h)
//! that spawning, the spawn packet and movement read. The zone keeps the loaded types in
//! `npctable` like `zone->npctable`; a type is read once and kept until a repop.

use std::collections::HashMap;
use std::sync::Arc;

use eq_db_repos::tables::npc_types::NpcTypes;

use crate::db::{Db, cell, ok};
use crate::log;
use crate::strings::to_int;

/// NPCType: the fields this port uses (see PORTING_STATUS.md for the rest).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NpcType {
    pub npc_id: u32,
    /// npc_types.npc_spells_id: the spell list (npc_spells.rs)
    pub npc_spells_id: u32,
    /// npc_types.npc_spells_effects_id (npc_spells.rs)
    pub npc_spells_effects_id: u32,
    pub name: String,
    pub lastname: String,
    pub current_hp: i64,
    pub max_hp: i64,
    pub size: f32,
    pub runspeed: f32,
    pub gender: u8,
    pub race: u16,
    pub class_: u8,
    pub bodytype: u8,
    /// not loaded from the DB (always 0)
    pub deity: u32,
    pub level: u8,
    pub texture: u8,
    pub helmtexture: u8,
    pub herosforgemodel: u32,
    pub light: u8,
    pub haircolor: u8,
    pub beardcolor: u8,
    pub eyecolor1: u8,
    pub eyecolor2: u8,
    pub hairstyle: u8,
    pub luclinface: u8,
    pub beard: u8,
    pub drakkin_heritage: u32,
    pub drakkin_tattoo: u32,
    pub drakkin_details: u32,
    /// EQ::TintProfile, slots 0..8
    pub armor_tint: [u32; 9],
    pub d_melee_texture1: u32,
    pub d_melee_texture2: u32,
    pub aggroradius: i32,
    pub assistradius: i32,
    /// `see_invis`, `see_invis_undead` (levels and chances), `see_hide`, `see_improved_hide`
    pub see_invis: i16,
    pub see_invis_undead: i16,
    pub see_hide: i8,
    pub see_improved_hide: i8,
    pub spawn_limit: u8,
    pub findable: bool,
    pub trackable: bool,
    pub maxlevel: u8,
    /// npc_types.scalerate: how much of a level difference `NPC::LevelScale` turns into stats (percent)
    pub scalerate: i32,
    pub unique_spawn_by_name: bool,
    pub underwater: bool,
    /// npc_types.multiquest_enabled (`NPC:MultiQuestEnable` sets it)
    pub multiquest_enabled: bool,
    pub no_target_hotkey: bool,
    pub armtexture: u8,
    pub bracertexture: u8,
    pub handtexture: u8,
    pub legtexture: u8,
    pub feettexture: u8,
    pub ignore_despawn: bool,
    pub show_name: bool,
    pub untargetable: bool,
    pub stuck_behavior: i8,
    pub use_model: u16,
    pub flymode: i8,
    pub npc_aggro: bool,
    pub is_quest_npc: bool,
    pub merchanttype: u32,
    /// `greed`: the merchant's markup for `CalcClassicPriceMod`
    pub greed: u8,
    /// `alt_currency_id`: what an alternate currency merchant takes
    pub alt_currency_type: u32,
    /// npc_types.emoteid: the npc_emotes group (#show emotes)
    pub emoteid: u32,
    /// npc_types.trap_template: the ldon_trap_entries id a chest rolls its trap from
    pub trap_template: u32,
    /// npc_types.adventure_template_id: the adventure theme this NPC hands out
    pub adventure_template: u32,
    pub loottable_id: u32,
    pub keeps_sold_items: bool,
    /// npc_types.skip_global_loot / raid_target / rare_spawn
    pub skip_global_loot: bool,
    /// npc_types.ranged_type (`NPC::GetRangedSkill`): the skill of its ranged attack; None: Archery (the default)
    pub ranged_type: Option<u8>,
    pub raid_target: bool,
    pub rare_spawn: bool,
    pub is_parcel_merchant: bool,
    pub m_npc_tint_id: u32,
    pub special_abilities: String,
    pub combat: crate::combat_data::NpcCombatData,
}

/// strn0cpy into a `char[n]`: at most n - 1 bytes (latin1 text: one byte per char).
fn strn0(s: &str, n: usize) -> String {
    s.chars().take(n - 1).collect()
}

impl NpcType {
    /// `NPC::LevelScale` for a spawn that rolled `roll` between its level and `maxlevel`: the type with the
    /// stats a higher level adds. `NPC:NewLevelScaling` (default): a scale rate of 0 or a max level up to 25
    /// adds hit points (20 per level, 100 from level 48 outside the old world) and 2 maximum damage per level,
    /// else everything scales by the level ratio times the rate; off: the same ratio, softened for the
    /// first 25 levels, with AC and ATK too. The caller gives the NPC `roll` as its level.
    pub fn level_scaled(&self, roll: u8, new_scaling: bool, zone_id: u32) -> NpcType {
        let mut t = self.clone();
        let level = i32::from(self.level);
        let diff = i32::from(roll) - level;
        // `uint32 scalerate`. The sums below wrap as the server's build does; its float casts saturate as `as` does.
        // A level 0 type divides by 0.0 there too.
        let scaling =
            ((f32::from(roll) / level as f32) - 1.0) * (self.scalerate as u32 as f32 / 100.0);
        // npc.cpp:201: a reversed damage pair is swapped before the scaling adds to it
        if t.combat.max_damage < t.combat.min_damage {
            std::mem::swap(&mut t.combat.min_damage, &mut t.combat.max_damage);
        }
        let scale =
            |v: i32, adjust: i32| v.wrapping_add((v as f32 * scaling / adjust as f32) as i32);
        let dmg = |c: &mut crate::combat_data::NpcCombatData, adjust: i32| {
            if c.max_damage != 0 {
                let add =
                    |v: u32| i64::from(v).wrapping_add((v as f32 * scaling / adjust as f32) as i64);
                c.max_damage = add(c.max_damage) as u32;
                c.min_damage = add(c.min_damage) as u32;
            }
        };
        let stats = |c: &mut crate::combat_data::NpcCombatData, adjust: i32| {
            c.strength = scale(c.strength, adjust);
            c.stamina = scale(c.stamina, adjust);
            c.agility = scale(c.agility, adjust);
            c.dexterity = scale(c.dexterity, adjust);
            c.intelligence = scale(c.intelligence, adjust);
            c.wisdom = scale(c.wisdom, adjust);
            c.charisma = scale(c.charisma, adjust);
            // MR FR CR PR DR, when there is a resist at all
            for r in c.resists.iter_mut().take(5) {
                if *r != 0 {
                    *r = scale(*r, adjust);
                }
            }
        };
        if new_scaling {
            if self.scalerate == 0 || self.maxlevel <= 25 {
                if t.max_hp > 0 {
                    let per = if zone_id < 200 || level < 48 { 20 } else { 100 };
                    t.max_hp = t.max_hp.wrapping_add(i64::from(diff * per));
                    t.current_hp = t.max_hp;
                }
                if t.combat.max_damage > 0 {
                    t.combat.max_damage = t.combat.max_damage.wrapping_add_signed(diff * 2);
                }
            } else {
                t.max_hp = t.max_hp.wrapping_add((t.max_hp as f32 * scaling) as i64);
                t.current_hp = t.max_hp;
                dmg(&mut t.combat, 1);
                stats(&mut t.combat, 1);
            }
        } else {
            let adjust = match level {
                1..=5 => 10,
                6..=10 => 5,
                11..=15 => 3,
                16..=25 => 2,
                _ => 1,
            };
            t.combat.ac = scale(t.combat.ac, 1);
            t.combat.atk = scale(t.combat.atk, 1);
            t.max_hp = t.max_hp.wrapping_add((t.max_hp as f32 * scaling) as i64);
            t.current_hp = t.max_hp;
            stats(&mut t.combat, adjust);
            dmg(&mut t.combat, adjust);
        }
        t
    }

    /// The NPCType fields LoadNPCTypesData sets from a row (without the armor tint table).
    pub fn from_row(n: &NpcTypes, disable_last_names: bool) -> NpcType {
        let mut t = NpcType {
            npc_id: n.id as u32,
            npc_spells_id: n.npc_spells_id,
            npc_spells_effects_id: n.npc_spells_effects_id,
            name: strn0(&n.name, 50),
            level: n.level,
            race: n.race,
            class_: n.class_,
            max_hp: n.hp,
            current_hp: n.hp,
            gender: n.gender,
            texture: n.texture,
            helmtexture: n.helmtexture,
            herosforgemodel: n.herosforgemodel as u32,
            size: n.size,
            merchanttype: n.merchant_id,
            greed: n.greed,
            alt_currency_type: n.alt_currency_id,
            emoteid: n.emoteid,
            trap_template: n.trap_template,
            adventure_template: n.adventure_template_id,
            loottable_id: n.loottable_id,
            keeps_sold_items: n.keeps_sold_items != 0,
            skip_global_loot: n.skip_global_loot != 0,
            ranged_type: Some(n.ranged_type),
            raid_target: n.raid_target != 0,
            rare_spawn: n.rare_spawn != 0,
            is_parcel_merchant: n.is_parcel_merchant != 0,
            d_melee_texture1: n.d_melee_texture1,
            d_melee_texture2: n.d_melee_texture2,
            runspeed: n.runspeed,
            findable: n.findable != 0,
            is_quest_npc: n.isquest != 0,
            trackable: n.trackable != 0,
            combat: n.into(),
            ..NpcType::default()
        };
        t.see_invis = n.see_invis;
        t.see_invis_undead = n.see_invis_undead;
        t.see_hide = n.see_hide;
        t.see_improved_hide = n.see_improved_hide;
        t.aggroradius = n.aggroradius as i32;
        if t.aggroradius <= 0 {
            t.aggroradius = 70;
        }
        t.assistradius = n.assistradius as i32;
        if t.assistradius <= 0 {
            t.assistradius = t.aggroradius;
        }
        t.bodytype = if n.bodytype > 0 { n.bodytype as u8 } else { 0 };
        t.luclinface = n.face as u8;
        t.hairstyle = n.luclin_hairstyle as u8;
        t.haircolor = n.luclin_haircolor as u8;
        t.eyecolor1 = n.luclin_eyecolor as u8;
        t.eyecolor2 = n.luclin_eyecolor2 as u8;
        t.beardcolor = n.luclin_beardcolor as u8;
        t.beard = n.luclin_beard as u8;
        t.drakkin_heritage = n.drakkin_heritage as u32;
        t.drakkin_tattoo = n.drakkin_tattoo as u32;
        t.drakkin_details = n.drakkin_details as u32;
        let mut head = ((n.armortint_red as u32) << 16)
            | ((n.armortint_green as u32) << 8)
            | n.armortint_blue as u32;
        if head != 0 {
            head |= 0xFF << 24;
        }
        t.armor_tint[0] = head;
        if !disable_last_names && !n.lastname.is_empty() {
            t.lastname = strn0(&n.lastname, 64);
        }
        t.npc_aggro = n.npc_aggro != 0;
        t.spawn_limit = n.spawn_limit as u8;
        t.maxlevel = n.maxlevel as u8;
        t.scalerate = n.scalerate;
        t.unique_spawn_by_name = n.unique_spawn_by_name != 0;
        t.underwater = n.underwater != 0;
        t.multiquest_enabled = n.multiquest_enabled != 0;
        t.no_target_hotkey = n.no_target_hotkey != 0;
        t.light = (n.light & 0x0F) as u8;
        t.armtexture = n.armtexture as u8;
        t.bracertexture = n.bracertexture as u8;
        t.handtexture = n.handtexture as u8;
        t.legtexture = n.legtexture as u8;
        t.feettexture = n.feettexture as u8;
        t.ignore_despawn = n.ignore_despawn != 0;
        t.show_name = n.show_name != 0;
        t.untargetable = n.untargetable != 0;
        t.stuck_behavior = n.stuck_behavior;
        t.use_model = n.model as u16;
        t.flymode = n.flymode;
        t.m_npc_tint_id = n.npc_tint_id as u32;
        t.special_abilities = strn0(&n.special_abilities, 512);
        t
    }

    /// The npc_types_tint row (red1h, grn1h, blu1h, ... blu9x) as the nine slot colors, or the
    /// head tint copied to slots 1..8 when there is no row (the C++ "odd way to zero-out").
    pub fn apply_tint(&mut self, tint_row: Option<&[Option<Vec<u8>>]>) {
        match tint_row {
            Some(r) =>
            {
                #[allow(clippy::needless_range_loop)]
                for i in 0..9 {
                    let c = |k: usize| cell(r, k).map_or(0, |v| to_int(&v)) as u32;
                    let mut v = (c(i * 3) << 16) | (c(i * 3 + 1) << 8) | c(i * 3 + 2);
                    if v != 0 {
                        v |= 0xFF << 24;
                    }
                    self.armor_tint[i] = v;
                }
            }
            None => {
                let head = self.armor_tint[0];
                for t in self.armor_tint.iter_mut().skip(1) {
                    *t = head;
                }
            }
        }
    }
}

/// zone->npctable
pub type NpcTable = HashMap<u32, Arc<NpcType>>;

/// The bulk filter of LoadNPCTypesData(0, true): every type a spawn group of this zone names.
pub fn bulk_filter(t: &dyn Fn(&str) -> String, zone: &str, version: u16) -> String {
    let zone = eq_db_repos::escape(zone);
    format!(
        "id IN ( select npcID from {} where spawngroupID IN ( select spawngroupID from {} where `zone` = '{zone}' and (`version` = {version} OR `version` = -1) ) )",
        t("spawnentry"),
        t("spawn2")
    )
}

impl Db {
    /// ZoneDatabase::LoadNPCTypesData(npc_type_id, bulk_load): a cached type, else the row(s)
    /// into the cache. Returns the last type loaded (the C++ `npc`), or None.
    /// Kept C++ quirk: a type already in the cache stops the load there (returns None).
    pub async fn load_npc_types_data(
        &self,
        table: &mut NpcTable,
        npc_type_id: u32,
        bulk: Option<(&str, u16)>,
        disable_last_names: bool,
    ) -> Option<Arc<NpcType>> {
        if let Some(t) = table.get(&npc_type_id) {
            return Some(t.clone());
        }
        let filter = match bulk {
            Some((zone, version)) => {
                log!(Debug, "Performing bulk NPC Types load");
                bulk_filter(&|n| self.t(n), zone, version)
            }
            None => format!("id = {npc_type_id}"),
        };
        let rows = ok(
            async {
                let mut c = self.conn().await?;
                self.repo::<NpcTypes>().get_where(&mut c, &filter).await
            }
            .await,
            "LoadNPCTypesData",
        );
        // the C++ asks for the tint of each type by itself; one query for all of them here
        let mut tint_ids: Vec<i32> = rows.iter().map(|n| n.armortint_id as i32).collect();
        tint_ids.retain(|&id| id != 0);
        tint_ids.sort_unstable();
        tint_ids.dedup();
        let mut tints: HashMap<i32, Vec<Option<Vec<u8>>>> = HashMap::new();
        if !tint_ids.is_empty() {
            let ids: Vec<String> = tint_ids.iter().map(i32::to_string).collect();
            let r = self
                .raw(&format!(
                    "SELECT red1h, grn1h, blu1h, red2c, grn2c, blu2c, red3a, grn3a, blu3a, red4b, grn4b, blu4b, red5g, grn5g, blu5g, red6l, grn6l, blu6l, red7f, grn7f, blu7f, red8x, grn8x, blu8x, red9x, grn9x, blu9x, id FROM {} WHERE id IN ({})",
                    self.t("npc_types_tint"),
                    ids.join(",")
                ))
                .await;
            for row in r {
                let id = cell(&row, 27).map_or(0, |v| to_int(&v));
                tints.entry(id).or_insert(row);
            }
        }
        let mut npc = None;
        for n in &rows {
            let mut t = NpcType::from_row(n, disable_last_names);
            let tint = tints.get(&(n.armortint_id as i32));
            t.apply_tint(tint.map(Vec::as_slice));
            if table.contains_key(&t.npc_id) {
                log!(Error, "Error loading duplicate NPC {}", t.npc_id);
                return None;
            }
            let t = Arc::new(t);
            table.insert(t.npc_id, t.clone());
            npc = Some(t);
        }
        // factions and faction associations: combat_data.rs reads them all at zone boot (loot.rs rolls the loot table)
        npc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_fields_follow_load_npc_types_data() {
        let n = NpcTypes {
            id: 5,
            name: "a".repeat(60),
            lastname: "Guard".into(),
            aggroradius: 0,
            assistradius: 0,
            bodytype: -3,
            armortint_red: 1,
            armortint_green: 2,
            armortint_blue: 3,
            spawn_limit: -1,
            light: 0x37,
            model: 0,
            ..NpcTypes::default()
        };
        let mut t = NpcType::from_row(&n, false);
        assert_eq!(t.name.len(), 49, "strn0cpy(name, 50)");
        assert_eq!((t.aggroradius, t.assistradius, t.bodytype), (70, 70, 0));
        assert_eq!(t.armor_tint[0], 0xFF01_0203);
        assert_eq!((t.spawn_limit, t.light), (255, 7));
        assert_eq!(t.lastname, "Guard");
        assert_eq!(NpcType::from_row(&n, true).lastname, "");
        t.apply_tint(None);
        assert!(t.armor_tint.iter().all(|&c| c == 0xFF01_0203));
        let row: Vec<Option<Vec<u8>>> = (0..27)
            .map(|i| Some(format!("{}", i % 3).into_bytes()))
            .collect();
        t.apply_tint(Some(&row));
        assert_eq!(t.armor_tint[4], 0xFF00_0102);
        let zero: Vec<Option<Vec<u8>>> = (0..27).map(|_| Some(b"0".to_vec())).collect();
        t.apply_tint(Some(&zero));
        assert_eq!(t.armor_tint, [0; 9]);
    }
}
