//! The table-driven script reads and writes of one mob (`QuestHost::mob_get`, `MobOp::Set`: the
//! rows of eq-quest-lua `get_api.rs`, keyed by the Lua name), `Mob::TryMoveAlong` and
//! `NPC::SetNPCFactionID`.

use std::sync::Arc;

use eq_map::{BEST_Z_INVALID, Vec3};

use crate::Server;

/// `FastMath::lut_sin` / `lut_cos`: the heading (512 per circle) as a float, computed in double
fn lut(i: i32, cos: bool) -> f32 {
    let a = f64::from(i & 0x1ff) * std::f64::consts::PI * 2.0 / 512.0;
    (if cos { a.cos() } else { a.sin() }) as f32
}

impl Server {
    /// `Mob::TryMoveAlong(distance, angle, send)` of an NPC (a client's movement is its own): the new spot
    /// `distance` along `angle` from the heading, on the map's ground, stopped by a wall, then `Teleport`.
    pub(crate) fn quest_try_move_along(&mut self, id: u16, distance: f32, angle: f32) {
        let Some(zone) = self.zone.as_mut() else {
            return;
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let angle = crate::movement::fix_heading_misc(angle + n.position[3]);
        let here = Vec3::new(n.position[0], n.position[1], n.position[2]);
        let mut new = here;
        new.x += distance * lut(angle as i32, false);
        new.y += distance * lut(angle as i32, true);
        new.z += n.z_offset();
        let sp = &mut zone.spawns;
        if let Some(map) = sp.map.as_ref() {
            let z = map.find_closest_z(&new, None);
            if z != BEST_Z_INVALID {
                new.z = z;
            }
            let mut hit = Vec3::ZERO;
            if map.line_intersects_zone(here, new, 0.0, Some(&mut hit)) {
                new = hit;
            }
        }
        let mut out = vec![];
        let ctx = crate::movement::Ctx {
            map: sp.map.as_ref(),
            water: sp.water.as_ref(),
            pathing: sp.pathing.as_mut(),
            rules: &self.rules,
            frame_time: sp.frame_time,
            now: crate::timer::current_time(),
            out: &mut out,
        };
        new.z = crate::movement::get_fixed_z(&ctx, n, new, 5);
        let h = n.position[3];
        crate::movement::teleport(n, new.x, new.y, new.z, h);
    }

    /// `NPC::SetNPCFactionID`: the NPC's own copy of its type takes the id (every faction read goes through it)
    pub(crate) fn quest_set_npc_faction(&mut self, id: u16, faction: i32) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            Arc::make_mut(&mut n.npc_type).combat.faction = faction;
        }
    }

    /// `QuestHost::mob_get`
    pub(crate) fn quest_mob_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let npc = self.entity.npcs.get(&id);
        let t = npc.map(|n| &*n.npc_type);
        let c = self.entity.clients.get(&id);
        Some(match key {
            "GetAnon" => f64::from(c?.pp.anon),
            "GetAFK" => f64::from(c?.is_afk),
            "GetBaseFace" | "GetFace" => f64::from(c?.pp.face),
            "GetBaseSTR" => f64::from(c?.pp.STR as u8),
            "GetBaseSTA" => f64::from(c?.pp.STA as u8),
            "GetBaseCHA" => f64::from(c?.pp.CHA as u8),
            "GetBaseDEX" => f64::from(c?.pp.DEX as u8),
            "GetBaseINT" => f64::from(c?.pp.INT as u8),
            "GetBaseAGI" => f64::from(c?.pp.AGI as u8),
            "GetBaseWIS" => f64::from(c?.pp.WIS as u8),
            "GetEXP" => f64::from(c?.pp.exp),
            "GetPVPPoints" => f64::from(c?.pp.PVPCurrentPoints),
            "GetRadiantCrystals" => f64::from(c?.pp.currentRadCrystals),
            "GetEbonCrystals" => f64::from(c?.pp.currentEbonCrystals),
            "GetRaidPoints" => f64::from(c?.pp.raid_leadership_points),
            "GetGroupPoints" => f64::from(c?.pp.group_leadership_points),
            "GetTotalSecondsPlayed" => f64::from(c?.total_seconds_played),
            "GetHorseId" => f64::from(c?.horse_id),
            "GetAAPoints" => f64::from(c?.pp.aapoints),
            "GetHunger" => f64::from(c?.pp.hunger_level),
            "GetThirst" => f64::from(c?.pp.thirst_level),
            "GetIntoxication" => f64::from(c?.pp.intoxication as i32),
            "GetNPCFactionID" => f64::from(t?.combat.faction),
            "IsMultiQuestEnabled" => f64::from(t?.multiquest_enabled),
            "GetAccuracyRating" => f64::from(t?.combat.accuracy),
            "GetAvoidanceRating" => f64::from(t?.combat.avoidance),
            "GetRawAC" => f64::from(t?.combat.ac),
            "GetAttackDelay" => f64::from(t?.combat.attack_delay),
            "GetAttackSpeed" => f64::from(t?.combat.attack_speed),
            "GetSlowMitigation" => f64::from(t?.combat.slow_mitigation),
            "GetFollowDistance" => f64::from(npc?.follow_distance as u32),
            "GetFollowCanRun" => f64::from(npc?.follow_can_run),
            "GetKeepsSoldItems" => f64::from(t?.keeps_sold_items),
            "GetNPCAggro" => f64::from(npc?.npc_aggro),
            "GetNPCSpellsID" => f64::from(t?.npc_spells_id),
            "GetNPCSpellsEffectsID" => f64::from(t?.npc_spells_effects_id),
            "GetNPCTintIndex" => f64::from(t?.m_npc_tint_id),
            "GetPrimSkill" => t?.combat.skill as f64,
            "GetSecSkill" => t?.combat.secondary_skill as f64,
            // BodyType::Animal
            "IsAnimal" => f64::from(npc?.bodytype == 21),
            "IsGuarding" => f64::from(npc?.guard_point[3] != 0.0),
            "IsRaidTarget" => f64::from(t?.raid_target),
            "IsRareSpawn" => f64::from(t?.rare_spawn),
            "IsUnderwaterOnly" => f64::from(t?.underwater),
            "GetMaxWp" => f64::from(npc?.wp.max_wp),
            // `wp_m` is only ever set by SetWaypointMax
            "GetWaypointMax" => 0.0,
            // NPC::GetMaxDamage(tlevel): the 40 to 49 band uses the NPC's own level (kept C++ quirk)
            "GetMaxDamage" => {
                let tl = args[0] as i64 as u8 as i64;
                (match tl {
                    ..40 => tl * 2 + 2,
                    40..50 => i64::from(npc?.level) * 25 / 10 + 2,
                    50..60 => (tl * 3 + 2) + (tl - 50) * 30,
                    _ => (tl * 3 + 2) + (tl - 50) * 35,
                }) as f64
            }
            "GetNPCHate" => npc?.combat.hate.hate_of(args[0] as u16) as f64,
            "GetSwarmOwner" => f64::from(npc?.swarm.as_ref().map_or(0, |s| s.owner)),
            "GetSwarmTarget" => f64::from(npc?.swarm.as_ref().map_or(0, |s| s.target)),
            "IsLDoNTrapped" => f64::from(npc?.ldon.trapped),
            "GetLDoNTrapType" => f64::from(npc?.ldon.trap_type),
            "GetLDoNTrapSpellID" => f64::from(npc?.ldon.spell_id),
            "IsLDoNLocked" => f64::from(npc?.ldon.locked),
            "GetLDoNLockedSkill" => f64::from(npc?.ldon.locked_skill),
            "IsLDoNTrapDetected" => f64::from(npc?.ldon.detected),
            _ => return None,
        })
    }

    /// `MobOp::Set`
    pub(crate) fn quest_mob_set(&mut self, id: u16, key: &str, a: [f64; 4]) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        match key {
            "MultiQuestEnable" => Arc::make_mut(&mut n.npc_type).multiquest_enabled = true,
            "SetFollowDistance" => n.follow_distance = a[0] as i64 as u32 as i32,
            "SetFollowCanRun" => n.follow_can_run = a[0] != 0.0,
            "SetKeepsSoldItems" => Arc::make_mut(&mut n.npc_type).keeps_sold_items = a[0] != 0.0,
            "SetPrimSkill" => {
                Arc::make_mut(&mut n.npc_type).combat.skill = a[0] as i64 as u8 as usize
            }
            "SetSecSkill" => {
                Arc::make_mut(&mut n.npc_type).combat.secondary_skill = a[0] as i64 as u8 as usize
            }
            "SetSaveWaypoint" => n.wp.save_wp = a[0] as i64 as u16 as i32,
            "SetCopper" => n.loot_coin.copper = a[0] as i64 as u32,
            "SetSilver" => n.loot_coin.silver = a[0] as i64 as u32,
            "SetGold" => n.loot_coin.gold = a[0] as i64 as u32,
            "SetPlatinum" => n.loot_coin.platinum = a[0] as i64 as u32,
            // AddCash is AddLootCash: the loot coin becomes these amounts
            "AddCash" => {
                n.loot_coin = crate::loot::Coin {
                    copper: a[0] as i64 as u32,
                    silver: a[1] as i64 as u32,
                    gold: a[2] as i64 as u32,
                    platinum: a[3] as i64 as u32,
                }
            }
            "SetLDoNTrapped" => n.ldon.trapped = a[0] != 0.0,
            "SetLDoNTrapType" => n.ldon.trap_type = a[0] as i64 as u8,
            "SetLDoNTrapSpellID" => n.ldon.spell_id = a[0] as i64 as u16,
            "SetLDoNLocked" => n.ldon.locked = a[0] != 0.0,
            "SetLDoNLockedSkill" => n.ldon.locked_skill = a[0] as i64 as u16,
            "SetLDoNTrapDetected" => n.ldon.detected = a[0] != 0.0,
            // SetNPCTintIndex: only the appearance packet (the stored index is not changed)
            "SetNPCTintIndex" => {
                // AppearanceType::NPCTintIndex
                self.send_appearance(id, 39, a[0] as i64 as u32, true);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn server_with_npc(pos: [f32; 4]) -> (Server, u16) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = NpcType {
            name: "Guard_Test".into(),
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, pos, None));
        (s, id)
    }

    #[test]
    fn set_npc_faction_id_changes_the_npcs_own_type_only() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        let other = s.add_npc(Npc::new(
            s.entity.npcs[&id].npc_type.clone(),
            0,
            [0.0; 4],
            None,
        ));
        s.quest_set_npc_faction(id, 77);
        assert_eq!(s.entity.npcs[&id].npc_type.combat.faction, 77);
        assert_eq!(s.quest_mob_get(id, "GetNPCFactionID", [0.0; 2]), Some(77.0));
        assert_eq!(s.entity.npcs[&other].npc_type.combat.faction, 0);
        // not an NPC: no answer
        assert_eq!(s.quest_mob_get(60000, "GetNPCFactionID", [0.0; 2]), None);
    }

    #[test]
    fn multiquest_enable_sets_the_flag_the_hand_in_asks_for() {
        let (mut s, id) = server_with_npc([0.0; 4]);
        assert_eq!(
            s.quest_mob_get(id, "IsMultiQuestEnabled", [0.0; 2]),
            Some(0.0)
        );
        s.quest_mob_set(id, "MultiQuestEnable", [0.0; 4]);
        assert_eq!(
            s.quest_mob_get(id, "IsMultiQuestEnabled", [0.0; 2]),
            Some(1.0)
        );
    }

    #[test]
    fn try_move_along_teleports_along_the_heading_without_a_map() {
        // heading 128 + angle 0: sin(128 * 2 pi / 512) = 1, so +x
        let (mut s, id) = server_with_npc([10.0, 20.0, 5.0, 128.0]);
        s.quest_try_move_along(id, 5.0, 0.0);
        let n = &s.entity.npcs[&id];
        assert!(
            n.mv.commands.iter().any(|c| matches!(
                c,
                crate::movement::Cmd::Teleport { x, y, .. }
                    if (*x - 15.0).abs() < 1e-3 && (*y - 20.0).abs() < 1e-3
            )),
            "{:?}",
            n.mv.commands
        );
        // the angle adds to the heading: 128 + 128 = 256, cos = -1, so -y
        let (mut s, id) = server_with_npc([10.0, 20.0, 5.0, 128.0]);
        s.quest_try_move_along(id, 5.0, 128.0);
        assert!(s.entity.npcs[&id].mv.commands.iter().any(|c| matches!(
            c,
            crate::movement::Cmd::Teleport { x, y, .. }
                if (*x - 10.0).abs() < 1e-3 && (*y - 15.0).abs() < 1e-3
        )));
    }

    #[test]
    fn npc_getters_and_setters_work_on_the_npcs_own_state() {
        let (mut s, id) = server_with_npc([1.0, 2.0, 3.0, 64.0]);
        let get = |s: &Server, k: &str, a: f64| s.quest_mob_get(id, k, [a, 0.0]);
        // the type's values
        assert_eq!(get(&s, "GetNPCAggro", 0.0), Some(0.0));
        assert_eq!(get(&s, "IsGuarding", 0.0), Some(0.0));
        s.entity.npcs.get_mut(&id).unwrap().guard_point = [1.0, 2.0, 3.0, 9.0];
        assert_eq!(get(&s, "IsGuarding", 0.0), Some(1.0));
        // GetMaxDamage: below 40, the 40s use this NPC's level (0 here), the 50s and over
        assert_eq!(get(&s, "GetMaxDamage", 10.0), Some(22.0));
        assert_eq!(get(&s, "GetMaxDamage", 45.0), Some(2.0));
        assert_eq!(get(&s, "GetMaxDamage", 55.0), Some(167.0 + 150.0));
        assert_eq!(get(&s, "GetMaxDamage", 60.0), Some(182.0 + 350.0));
        // setters
        s.quest_mob_set(id, "SetFollowDistance", [400.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetFollowCanRun", [1.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetPrimSkill", [7.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetLDoNLockedSkill", [300.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "SetLDoNTrapped", [1.0, 0.0, 0.0, 0.0]);
        s.quest_mob_set(id, "AddCash", [1.0, 2.0, 3.0, 4.0]);
        s.quest_mob_set(id, "SetGold", [9.0, 0.0, 0.0, 0.0]);
        assert_eq!(get(&s, "GetFollowDistance", 0.0), Some(400.0));
        assert_eq!(get(&s, "GetFollowCanRun", 0.0), Some(1.0));
        assert_eq!(get(&s, "GetPrimSkill", 0.0), Some(7.0));
        assert_eq!(get(&s, "GetLDoNLockedSkill", 0.0), Some(300.0));
        assert_eq!(get(&s, "IsLDoNTrapped", 0.0), Some(1.0));
        let c = &s.entity.npcs[&id].loot_coin;
        assert_eq!((c.copper, c.silver, c.gold, c.platinum), (1, 2, 9, 4));
        // hate: an entry
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .combat
            .hate
            .add(77, 40, 0);
        assert_eq!(get(&s, "GetNPCHate", 77.0), Some(40.0));
        assert_eq!(get(&s, "GetNPCHate", 78.0), Some(0.0));
    }

    #[test]
    fn client_getters_read_the_profile() {
        let (mut s, _) = server_with_npc([0.0; 4]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.pp.STR = 91;
        c.pp.face = 3;
        c.pp.hunger_level = 4000;
        c.pp.exp = 12345;
        c.pp.aapoints = 7;
        c.is_afk = true;
        c.horse_id = 42;
        c.total_seconds_played = 99;
        let id = s.entity.add_client(c);
        let get = |k: &str| s.quest_mob_get(id, k, [0.0; 2]);
        assert_eq!(get("GetBaseSTR"), Some(91.0));
        assert_eq!(get("GetFace"), Some(3.0));
        assert_eq!(get("GetHunger"), Some(4000.0));
        assert_eq!(get("GetEXP"), Some(12345.0));
        assert_eq!(get("GetAAPoints"), Some(7.0));
        assert_eq!(get("GetAFK"), Some(1.0));
        assert_eq!(get("GetHorseId"), Some(42.0));
        assert_eq!(get("GetTotalSecondsPlayed"), Some(99.0));
        // an NPC has none of it
        assert_eq!(s.quest_mob_get(1, "GetHunger", [0.0; 2]), None);
    }
}
