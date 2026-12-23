//! zone/npc_scale_manager.cpp: the `npc_scale_global_base` table, `ScaleNPC` (what an NPC gets for the stats its
//! type leaves at 0, run when the NPC spawns), the static and dynamic global base scaling of an NPC type
//! (`#scale`), and `#scale` itself (zone/gm_commands/scale.cpp).
//! The `modify_stat_<name>` entity variables ScaleNPC leaves on the NPC are stored by `Server::store_modified_stats`
//! (`#show aggro` marks the stats with " *").
//! Not ported: `ResetNPCScaling` reading them, the `NPCScaling` log lines, `skip_auto_scale` (the column is not in
//! this schema).

use std::collections::HashMap;

use eq_db_repos::tables::npc_scale_global_base::NpcScaleGlobalBase as Row;

use crate::Server;
use crate::gmcmd::{Sep, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::npc::Npc;

/// NpcScaleManager::npc_global_base_scaling_data: (type, level, zone id, instance version) -> row
#[derive(Default)]
pub struct NpcScale {
    pub loaded: bool,
    pub data: HashMap<(i32, i32, u32, u16), Row>,
}

/// NpcScaleManager::GetClassLevelDamageMod
pub fn class_level_damage_mod(level: u32, class: u32) -> u32 {
    let steps = |table: &[(u32, u32)], last: u32| {
        table
            .iter()
            .find(|(below, _)| level < *below)
            .map_or(last, |(_, m)| *m)
    };
    match class {
        1 => steps(
            &[
                (20, 220),
                (30, 230),
                (40, 250),
                (53, 270),
                (57, 280),
                (60, 290),
                (70, 300),
            ],
            311,
        ),
        // druid, cleric, shaman
        6 | 2 | 10 => steps(&[(70, 150)], 157),
        // berserker, paladin, shadow knight
        16 | 3 | 5 => steps(
            &[
                (35, 210),
                (45, 220),
                (51, 230),
                (56, 240),
                (60, 250),
                (68, 260),
            ],
            270,
        ),
        // monk, bard, rogue, beastlord
        7..=9 | 15 => steps(&[(51, 180), (58, 190), (70, 200)], 210),
        4 => steps(&[(58, 200), (70, 210)], 220),
        // magician, wizard, necromancer, enchanter
        11..=14 => steps(&[(70, 120)], 127),
        _ => steps(
            &[(35, 210), (45, 220), (51, 230), (56, 240), (60, 250)],
            260,
        ),
    }
}

/// NpcScaleManager::GetNPCScalingType: 2 raid, 1 named (rare, a `#` or a capital first letter), else 0
pub(crate) fn scaling_type(n: &Npc) -> i32 {
    if n.npc_type.raid_target {
        2
    } else if n.npc_type.rare_spawn
        || n.name.contains(&b'#')
        || n.name.first().is_some_and(u8::is_ascii_uppercase)
    {
        1
    } else {
        0
    }
}

/// NpcScaleManager::IsAutoScaled: every stat the scaling would fill is 0
fn is_auto_scaled(n: &Npc) -> bool {
    let c = &n.npc_type.combat;
    n.current_hp == 0
        && c.max_damage == 0
        && c.min_damage == 0
        && c.strength == 0
        && c.stamina == 0
        && c.dexterity == 0
        && c.agility == 0
        && c.intelligence == 0
        && c.wisdom == 0
        && c.charisma == 0
        && c.resists[..5].iter().all(|r| *r == 0)
}

impl Server {
    /// NpcScaleManager::LoadScaleData (once per process, the rows are content)
    pub(crate) async fn load_npc_scale_data(&mut self) {
        if self.npc_scale.loaded {
            return;
        }
        let db = self.db.clone();
        let rows = async {
            let mut c = db.conn().await?;
            db.repo::<Row>().all(&mut c).await
        }
        .await
        .unwrap_or_default();
        self.npc_scale.loaded = true;
        for s in &rows {
            if s.zone_id_list.is_empty() || s.instance_version_list.is_empty() {
                continue;
            }
            let zones: Vec<u32> = s
                .zone_id_list
                .split('|')
                .map(|z| to_int(z) as u32)
                .collect();
            let versions: Vec<u16> = s
                .instance_version_list
                .split('|')
                .map(|v| to_int(v) as u16)
                .collect();
            for z in &zones {
                for v in &versions {
                    // emplace: the first row of a key wins
                    self.npc_scale
                        .data
                        .entry((s.r#type, s.level, *z, *v))
                        .or_insert_with(|| s.clone());
                }
            }
        }
        crate::log!(
            Info,
            "Loaded [{}] global scaling data entries",
            crate::gmcmd::commify(rows.len() as i64)
        );
    }

    /// NpcScaleManager::GetGlobalScaleDataForTypeLevel: this version, this zone's version 0, every zone
    fn global_scale_data(&self, ty: i32, level: i32, zone: u32, version: u16) -> Option<&Row> {
        let d = &self.npc_scale.data;
        d.get(&(ty, level, zone, version))
            .or_else(|| d.get(&(ty, level, zone, 0)))
            .or_else(|| d.get(&(ty, level, 0, 0)))
    }

    fn scale_key(&self, n: &Npc) -> Option<(i32, i32, u32, u16)> {
        let z = self.zone.as_ref()?;
        Some((
            scaling_type(n),
            i32::from(n.level),
            z.zone_id,
            self.content_version(),
        ))
    }

    /// NpcScaleManager::ScaleNPC(npc, always_scale, override_special_abilities)
    pub(crate) fn scale_npc(&self, n: &mut Npc, always: bool, override_sa: bool) {
        if n.npc_type.npc_id == 0 || self.npc_scale.data.is_empty() {
            return;
        }
        let Some((ty, level, zone, ver)) = self.scale_key(n) else {
            return;
        };
        let auto = is_auto_scaled(n);
        let Some(d) = self.global_scale_data(ty, level, zone, ver).cloned() else {
            return;
        };
        let c = n.npc_type.combat.clone();
        let set = |n: &mut Npc, cond: bool, stat: &str, v: String| {
            if always || cond {
                n.modify_stat(stat, &v);
            }
        };
        set(n, c.ac == 0 && auto, "ac", d.ac.to_string());
        if always || n.max_hp == 0 {
            n.modify_stat("max_hp", &d.hp.to_string());
            // RestoreHealth
            n.mob.current_hp = n.mob.max_hp;
        }
        set(n, c.accuracy == 0, "accuracy", d.accuracy.to_string());
        set(
            n,
            c.slow_mitigation == 0,
            "slow_mitigation",
            d.slow_mitigation.to_string(),
        );
        set(n, c.atk == 0, "atk", d.attack.to_string());
        set(n, c.strength == 0, "str", d.strength.to_string());
        set(n, c.stamina == 0, "sta", d.stamina.to_string());
        set(n, c.dexterity == 0, "dex", d.dexterity.to_string());
        set(n, c.agility == 0, "agi", d.agility.to_string());
        set(n, c.intelligence == 0, "int", d.intelligence.to_string());
        set(n, c.wisdom == 0, "wis", d.wisdom.to_string());
        set(n, c.charisma == 0, "cha", d.charisma.to_string());
        set(n, c.resists[0] == 0, "mr", d.magic_resist.to_string());
        set(n, c.resists[2] == 0, "cr", d.cold_resist.to_string());
        set(n, c.resists[1] == 0, "fr", d.fire_resist.to_string());
        set(n, c.resists[3] == 0, "pr", d.poison_resist.to_string());
        set(n, c.resists[4] == 0, "dr", d.disease_resist.to_string());
        set(
            n,
            c.resists[5] == 0 && auto,
            "cor",
            d.corruption_resist.to_string(),
        );
        set(
            n,
            c.resists[6] == 0 && auto,
            "phr",
            d.physical_resist.to_string(),
        );
        // both damages are scaled when either is 0
        if always || c.min_damage == 0 || c.max_damage == 0 {
            let (mut lo, mut hi) = (i64::from(d.min_dmg), i64::from(d.max_dmg));
            if self.rules.b("Combat:UseNPCDamageClassLevelMods") {
                let m = i64::from(class_level_damage_mod(
                    u32::from(n.level),
                    u32::from(n.class_),
                ));
                lo = lo * m / 220;
                hi = hi * m / 220;
            }
            n.modify_stat("min_hit", &lo.to_string());
            n.modify_stat("max_hit", &hi.to_string());
        }
        set(
            n,
            c.hp_regen == 0 && auto,
            "hp_regen",
            d.hp_regen_rate.to_string(),
        );
        set(
            n,
            // Mob::GetHPRegenPerSecond
            c.hp_regen_per_second == 0 && auto,
            "hp_regen_per_second",
            d.hp_regen_per_second.to_string(),
        );
        set(
            n,
            c.attack_delay == 0,
            "attack_delay",
            d.attack_delay.to_string(),
        );
        set(
            n,
            c.spell_scale == 0.0,
            "spellscale",
            d.spell_scale.to_string(),
        );
        set(
            n,
            c.heal_scale == 0.0,
            "healscale",
            d.heal_scale.to_string(),
        );
        set(n, c.avoidance == 0, "avoidance", d.avoidance.to_string());
        set(
            n,
            c.heroic_strikethrough == 0,
            "heroic_strikethrough",
            d.heroic_strikethrough.to_string(),
        );
        if override_sa || (n.npc_type.special_abilities.is_empty() && auto) {
            n.modify_stat("special_abilities", &d.special_abilities);
            n.ai.special.fill(0);
            n.ai.special_param.iter_mut().for_each(|p| p.fill(0));
            crate::combat_data::abilities_into(
                &d.special_abilities,
                &mut n.ai.special,
                &mut n.ai.special_param,
            );
        }
    }

    /// (NpcScaleManager::ApplyGlobalBaseScalingToNPCDynamically: `statically` false)
    /// NpcScaleManager::ApplyGlobalBaseScalingToNPCStatically / Dynamically: the NPC type row gets the global base
    /// stats, or zeroes (so the scaling runs at every spawn). False when there is no scaling data for the NPC.
    async fn apply_global_base_scaling(&self, nid: u16, statically: bool) -> bool {
        let Some(n) = self.entity.npcs.get(&nid) else {
            return false;
        };
        let Some((ty, level, zone, ver)) = self.scale_key(n) else {
            return false;
        };
        let Some(d) = self.global_scale_data(ty, level, zone, ver) else {
            return false;
        };
        let s = statically;
        let g = |v: String| if s { v } else { "0".to_string() };
        let fields: [(&str, String); 28] = [
            ("AC", g(d.ac.to_string())),
            ("hp", g(d.hp.to_string())),
            ("Accuracy", g(d.accuracy.to_string())),
            ("slow_mitigation", g(d.slow_mitigation.to_string())),
            ("ATK", g(d.attack.to_string())),
            ("STR", g(d.strength.to_string())),
            ("STA", g(d.stamina.to_string())),
            ("DEX", g(d.dexterity.to_string())),
            ("AGI", g(d.agility.to_string())),
            ("_INT", g(d.intelligence.to_string())),
            ("WIS", g(d.wisdom.to_string())),
            ("CHA", g(d.charisma.to_string())),
            ("MR", g(d.magic_resist.to_string())),
            ("CR", g(d.cold_resist.to_string())),
            ("FR", g(d.fire_resist.to_string())),
            ("PR", g(d.poison_resist.to_string())),
            ("DR", g(d.disease_resist.to_string())),
            ("Corrup", g(d.corruption_resist.to_string())),
            ("PhR", g(d.physical_resist.to_string())),
            ("mindmg", g(d.min_dmg.to_string())),
            ("maxdmg", g(d.max_dmg.to_string())),
            ("hp_regen_rate", g(d.hp_regen_rate.to_string())),
            ("hp_regen_per_second", g(d.hp_regen_per_second.to_string())),
            ("attack_delay", g(d.attack_delay.to_string())),
            ("spellscale", g(d.spell_scale.to_string())),
            ("healscale", g(d.heal_scale.to_string())),
            ("Avoidance", g(d.avoidance.to_string())),
            (
                "heroic_strikethrough",
                g(d.heroic_strikethrough.to_string()),
            ),
        ];
        let mut set: Vec<String> = fields.iter().map(|(c, v)| format!("`{c}` = {v}")).collect();
        set.push(format!(
            "special_abilities = '{}'",
            if s {
                eq_db_repos::escape(&d.special_abilities)
            } else {
                String::new()
            }
        ));
        let sql = format!(
            "UPDATE {} SET {} WHERE id = {}",
            self.db.t("npc_types"),
            set.join(", "),
            n.npc_type.npc_id
        );
        self.db.raw_ok(&sql).await.is_some()
    }

    /// #scale [Scale Type] (a targeted NPC) | [Search Criteria | all] [Scale Type] [apply]
    pub(crate) async fn cmd_scale(&mut self, id: u16, sep: &Sep) {
        let usage = |s: &mut Self| {
            for l in [
                "Usage: #scale [Scale Type] - Must target an NPC",
                "Usage: #scale [Search Criteria] [Scale Type] - Zone-wide Changes",
                "Usage: #scale all [Scale Type] - Scale every NPC in the zone",
                "Note: Scale Type can be \"dynamic\" or \"static\".",
            ] {
                s.gm_msg(id, l);
            }
        };
        let args = sep.argnum;
        if args == 0 {
            usage(self);
            return;
        }
        let target = self.gm_target(id);
        if let Some(Tgt::Npc(n)) = target
            && args < 2
        {
            let kind = sep.a(1);
            let dynamic = kind.eq_ignore_ascii_case("dynamic");
            let stat = kind.eq_ignore_ascii_case("static");
            if !dynamic && !stat {
                usage(self);
                return;
            }
            let d = self.npc_desc(n);
            self.gm_msg(
                id,
                &format!(
                    "Applying global base scaling to {d} {kind}ally, all stats set to zeroes."
                ),
            );
            let ok = self.apply_global_base_scaling(n, stat).await;
            self.gm_msg(
                id,
                &if ok {
                    format!("Applied global base scaling to {d} {kind}ally successfully.")
                } else {
                    format!(
                        "Failed to load scaling data from the database for {d}, see 'NPCScaling' log for more info."
                    )
                },
            );
        } else if target.is_some() && args < 2 {
            self.gm_msg(id, "You must target an NPC to use targeted scaling!");
        }
        if args > 1 {
            let all = sep.a(1).eq_ignore_ascii_case("all");
            let kind = sep.a(2);
            let dynamic = kind.eq_ignore_ascii_case("dynamic");
            let stat = kind.eq_ignore_ascii_case("static");
            if !dynamic && !stat {
                usage(self);
                return;
            }
            let apply = args == 3 && sep.a(3).eq_ignore_ascii_case("apply");
            let search = sep.a(1);
            let mut ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
            ids.sort_unstable();
            let mut found = 0;
            for nid in ids {
                let Some(n) = self.entity.npcs.get(&nid) else {
                    continue;
                };
                let name = String::from_utf8_lossy(&n.name).into_owned();
                if !search.is_empty() && !name.contains(&search) && !all {
                    continue;
                }
                let (npc_id, p) = (n.npc_type.npc_id, n.position);
                if apply {
                    self.apply_global_base_scaling(nid, stat).await;
                }
                let d = self.npc_desc(nid);
                self.gm_msg(
                    id,
                    &format!(
                        "Entity {} | Name: {d} | NPC ID: {npc_id} | Position: {:.2}, {:.2}, {:.2}, {:.2} {}",
                        found + 1,
                        p[0],
                        p[1],
                        p[2],
                        p[3],
                        if apply { "(Applying)" } else { "(Searching)" }
                    ),
                );
                found += 1;
            }
            let plural = if found != 1 { "s" } else { "" };
            if apply {
                let mut k = kind.to_lowercase();
                k[..1].make_ascii_uppercase();
                self.gm_msg(
                    id,
                    &format!("{k} scaling applied against {found} NPC{plural}."),
                );
            } else {
                let matching = if all {
                    String::new()
                } else {
                    format!(" matching '{search}'")
                };
                self.gm_msg(id, &format!("Found {found} NPC{plural}{matching}."));
                self.gm_msg(
                    id,
                    &format!(
                        "Would you like to apply (#scale {} {} apply) these changes?",
                        sep.a(1),
                        sep.a(2)
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::gmcmd_rest::tests::{gm, run};
    use crate::npc_types::NpcType;

    #[test]
    fn class_level_damage_mods_follow_the_table() {
        assert_eq!(class_level_damage_mod(10, 1), 220);
        assert_eq!(class_level_damage_mod(70, 1), 311);
        assert_eq!(class_level_damage_mod(69, 2), 150);
        assert_eq!(class_level_damage_mod(70, 14), 127);
        assert_eq!(class_level_damage_mod(36, 99), 220);
    }

    /// Zone::Init (zone.cpp:1164) loads the scale data before PopulateZoneSpawnList (zone.cpp:1192), so what the
    /// first spawn pass makes is scaled; the port loaded it after the spawn groups and the first NPCs went unscaled.
    #[tokio::test]
    async fn the_scale_data_is_loaded_with_the_spawn_list() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        assert!(!s.npc_scale.loaded);
        s.zone_init_npcs().await;
        assert!(s.npc_scale.loaded);
    }

    /// `NPC::ModifyNPCStat` raises the entity variable event on the NPC as it stands (npc.cpp:2270), from `ScaleNPC` on a
    /// fighting NPC and from a script: engaged, with its hate list, and its `Say` heard. Before, `ScaleNPC`'s events saw
    /// a dying NPC's state (not engaged, an empty list, no Say) and a script's `ModifyNPCStat` raised none.
    #[tokio::test]
    async fn a_stat_change_raises_the_variable_event_on_the_npc_as_it_stands() {
        let (mut s, a, _b) = gm();
        let row = Row {
            r#type: 0,
            level: 7,
            zone_id_list: "0".into(),
            instance_version_list: "0".into(),
            strength: 77,
            ..Row::default()
        };
        let zone = s.zone.as_ref().unwrap();
        let key = (0, 7, zone.zone_id, zone.instance_version);
        s.npc_scale.data.insert(key, row.clone());
        s.npc_scale.data.insert((0, 7, 0, 0), row);
        let at = s.entity.clients[&a].position;
        let n = s.add_npc(Npc::new(
            Arc::new(NpcType {
                npc_id: 5,
                name: "a_rat".into(),
                level: 5,
                max_hp: 100,
                current_hp: 100,
                ..NpcType::default()
            }),
            0,
            at,
            None,
        ));
        let dir = std::env::temp_dir().join(format!("zz_stat_events_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_entity_variable_set(e)\n\
               e.self:Say('[' .. e.variable_name .. ' ' .. tostring(e.self:IsEngaged()) .. ' ' .. #e.self:GetHateList().entries .. ']')\n\
             end\n\
             event_entity_variable_update = event_entity_variable_set\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            Default::default(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let engaged = s.entity.npcs.get_mut(&n).unwrap();
        engaged.combat.add_hate(a, 10, 0, false);
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        let heard = |s: &mut crate::Server| {
            let c = s.entity.clients.get_mut(&a).unwrap();
            std::mem::take(&mut c.outbox)
                .iter()
                .map(|(_, p)| String::from_utf8_lossy(p).into_owned())
                .collect::<String>()
        };
        let op = eq_quest_lua::NpcOp::ScaleNpc {
            level: 7,
            override_special_abilities: false,
        };
        s.quest_act_npc(n, op).await;
        s.quest_flush().await;
        let text = heard(&mut s);
        assert!(text.contains("[modify_stat_str true 1]"), "{text}");
        s.quest_do(eq_quest_lua::HostAction::ModifyNpcStat {
            id: u32::from(n),
            stat: "atk".into(),
            value: "5".into(),
        })
        .await;
        s.quest_flush().await;
        let text = heard(&mut s);
        assert!(text.contains("[modify_stat_atk true 1]"), "{text}");
        assert_eq!(
            s.quest_prox.npc_vars[&(n, "modify_stat_atk".to_string())],
            "5"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `NPC::NPC` ends its scaling with `RestoreMana()` (npc.cpp:443-445): a caster whose type leaves the intelligence at 0 is made a pool
    /// of `((INT / 2) + 1) * level` by `ScaleNPC` (`ModifyNPCStat("int")` -> `CalcMaxMana`) and spawns with all of it. Before, it kept the
    /// mana of the pool it had before the scale (level 5: 5 of 255).
    #[tokio::test]
    async fn a_scaled_caster_spawns_with_its_full_mana_pool() {
        let (mut s, _a, _b) = gm();
        let row = Row {
            r#type: 0,
            level: 5,
            zone_id_list: "0".into(),
            instance_version_list: "0".into(),
            hp: 100,
            intelligence: 100,
            ..Row::default()
        };
        let zone = s.zone.as_ref().unwrap();
        let key = (0, 5, zone.zone_id, zone.instance_version);
        s.npc_scale.data.insert(key, row.clone());
        s.npc_scale.data.insert((0, 5, 0, 0), row);
        let mut npc = Npc::new(
            Arc::new(NpcType {
                npc_id: 7,
                name: "a_mage".into(),
                level: 5,
                class_: 12,
                max_hp: 100,
                current_hp: 100,
                ..NpcType::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        // the spawn path gives the NPC its mana before the scale (npc_add_spells): ((0 / 2) + 1) * 5
        s.npc_init_mana(&mut npc);
        assert_eq!((npc.mob.mana, npc.mob.max_mana), (5, 5));
        let n = s.add_npc(npc);
        let m = &s.entity.npcs[&n].mob;
        assert_eq!((m.mana, m.max_mana), (255, 255));
    }

    #[tokio::test]
    async fn spawning_scales_the_stats_a_type_leaves_at_zero() {
        let (mut s, a, _b) = gm();
        let row = Row {
            r#type: 0,
            level: 5,
            zone_id_list: "0".into(),
            instance_version_list: "0".into(),
            hp: 321,
            ac: 40,
            min_dmg: 3,
            max_dmg: 9,
            strength: 77,
            ..Row::default()
        };
        let zone = s.zone.as_ref().unwrap();
        let key = (0, 5, zone.zone_id, zone.instance_version);
        s.npc_scale.data.insert(key, row.clone());
        s.npc_scale.data.insert((0, 5, 0, 0), row);
        let mk = |hp: i64, id: u32| {
            Npc::new(
                Arc::new(NpcType {
                    npc_id: id,
                    name: "a_rat".into(),
                    level: 5,
                    max_hp: hp,
                    current_hp: hp,
                    ..NpcType::default()
                }),
                0,
                [0.0; 4],
                None,
            )
        };
        let n = s.add_npc(mk(0, 5));
        assert_eq!(
            (s.entity.npcs[&n].max_hp, s.entity.npcs[&n].current_hp),
            (321, 321)
        );
        let c = &s.entity.npcs[&n].npc_type.combat;
        assert_eq!(
            (c.ac, c.strength, c.min_damage, c.max_damage),
            (40, 77, 2, 8)
        );
        // NPC::ModifyNPCStat left the `modify_stat_<stat>` entity variables (they mark the stat in #show aggro)
        assert_eq!(
            s.quest_prox
                .npc_vars
                .get(&(n, "modify_stat_ac".to_string())),
            Some(&"40".to_string())
        );
        assert!(s.entity.npcs[&n].modified_stats.is_empty());
        // a type that sets its own hp keeps it, its zero stats are still filled
        let m = s.add_npc(mk(10, 6));
        assert_eq!(s.entity.npcs[&m].max_hp, 10);
        // no npc type id (a spawned marker): nothing is scaled
        let z = s.add_npc(mk(0, 0));
        assert_eq!(s.entity.npcs[&z].max_hp, 0);
        s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
        assert_eq!(run(&mut s, a, "#scale").await.len(), 4, "usage");
        let r = run(&mut s, a, "#scale rat static").await;
        assert!(
            r.iter()
                .any(|l| l.starts_with("Found 3 NPCs matching 'rat'")),
            "{r:?}"
        );
    }
}
