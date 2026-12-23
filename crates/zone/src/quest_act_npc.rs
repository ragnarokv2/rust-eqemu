//! `ActOp::Npc`: the waypoint, roam box, scale, swarm and taunt calls of `Lua_NPC` (W4g).

use eq_quest_lua::NpcOp;

use crate::Server;
use crate::movement::{self, Mode};

impl Server {
    /// NPC::MoveTo(position, saveguardspot): a quest sends the NPC walking to the spot. On a grid the
    /// grid pauses (QuestControlGrid) and resumes after, else it roams there (QuestControlNoGrid); the
    /// spot's z is fixed to the ground, and with `save_guard` it becomes the guard point (heading -1:
    /// facing the spot, 0: a small value, so that the NPC counts as guarding).
    pub(crate) fn npc_move_to(&mut self, id: u16, position: [f32; 4], save_guard: bool) {
        let updates = &mut vec![];
        let Some(zone) = self.zone.as_mut() else {
            return;
        };
        let sp = &mut zone.spawns;
        let ctx = movement::Ctx {
            map: sp.map.as_ref(),
            water: sp.water.as_ref(),
            pathing: sp.pathing.as_mut(),
            rules: &self.rules,
            frame_time: sp.frame_time,
            now: crate::timer::current_time64(),
            out: updates,
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.wp.grid != 0 {
            if n.wp.grid < 0 {
                // stopped by a quest command: it moves again
                n.wp.grid = -n.wp.grid;
            }
            n.ai_walking_timer.disable();
            if n.wp.cur_wp >= 0 {
                n.wp.save_wp = n.wp.cur_wp;
                n.wp.cur_wp = movement::WP_QUEST_CONTROL_GRID;
            }
        } else {
            n.wp.roamer = true;
            n.wp.save_wp = 0;
            n.wp.cur_wp = movement::WP_QUEST_CONTROL_NO_GRID;
        }
        let dest = eq_map::Vec3::new(position[0], position[1], position[2]);
        // Mob::GetFixedZ(dest) takes its default z_find_offset of 5 (waypoints.cpp NPC::MoveTo)
        let z = movement::get_fixed_z(&ctx, n, dest, 5);
        n.wp.current = [position[0], position[1], z, position[3]];
        if save_guard {
            let mut g = n.wp.current;
            if g[3] == 0.0 {
                g[3] = 0.0001;
            }
            if g[3] == -1.0 {
                g[3] = eq_map::position::calculate_heading_angle_between_positions(
                    n.position[0],
                    n.position[1],
                    position[0],
                    position[1],
                );
            }
            n.guard_point = g;
        }
        n.wp.cur_wp_pause = 0;
        n.time_until_can_move = 0;
        if n.ai_walking_timer.enabled() {
            n.ai_walking_timer.start(100);
        }
    }

    pub(crate) async fn quest_act_npc(&mut self, id: u16, op: NpcOp) {
        match op {
            NpcOp::UpdateWaypoint(wp) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    movement::update_waypoint(n, wp);
                }
            }
            NpcOp::CalculateNewWaypoint => {
                if let (Some(z), Some(n)) = (self.zone.as_mut(), self.entity.npcs.get_mut(&id)) {
                    let sp = &mut z.spawns;
                    movement::calculate_new_waypoint(n, sp.map.as_ref(), sp.random.as_mut());
                }
            }
            NpcOp::NextGuardPosition => self.quest_next_guard_position(id),
            NpcOp::SetSimpleRoamBox {
                size,
                distance,
                delay,
            } => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    let [x, y, _, _] = n.position;
                    // NPC::SetSimpleRoamBox: AI_SetRoambox(distance or size / 2, box around the NPC, delay)
                    // (the minimum delay is the default 2500)
                    let distance = if distance != 0.0 {
                        distance
                    } else {
                        size / 2.0
                    };
                    movement::ai_set_roambox(
                        n,
                        distance,
                        x + size,
                        x - size,
                        y + size,
                        y - size,
                        delay,
                        2500,
                    );
                }
            }
            NpcOp::ScaleNpc {
                level,
                override_special_abilities,
            } => {
                // NPC::ScaleNPC: a new level reloads the spell list; the scaling is then applied again.
                // shortcut: RecalculateSkills is not needed (`npc_mob` takes the skills from the class and the level
                // each time), nor is ResetNPCScaling (the scale manager here does not leave `modify_stat_` variables)
                let Some(mut n) = self.entity.npcs.remove(&id) else {
                    return;
                };
                if n.level != level {
                    n.level = level;
                    self.npc_load_spell_list(&mut n).await;
                }
                self.scale_npc(&mut n, true, override_special_abilities);
                self.entity.npcs.insert(id, n);
                // after it is back in the list: the events' scripts see the NPC as it stands
                self.store_modified_stats(id);
            }
            // NPC::SetSwarmTarget: only an NPC with swarm info
            NpcOp::SetSwarmTarget(target) => {
                if let Some(s) = self.entity.npcs.get_mut(&id).and_then(|n| n.swarm.as_mut()) {
                    s.target = target as u16;
                }
            }
            NpcOp::StartSwarmTimer(ms) => {
                if let Some(s) = self.entity.npcs.get_mut(&id).and_then(|n| n.swarm.as_mut()) {
                    s.duration.start(ms);
                }
            }
            NpcOp::SetTaunting(on) => {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    return;
                };
                n.taunting = on;
                // a pet of a client also moves the client's taunt button
                if let Some(p) = n.pet.as_mut() {
                    p.taunting = on;
                    let owner = p.owner;
                    if self.entity.clients.contains_key(&owner) {
                        self.pet_button(owner, crate::pets::button::TAUNT, u8::from(on));
                    }
                }
            }
            // NPC::ReloadSpells: AI_AddNPCSpells and AI_AddNPCSpellsEffects of the NPC's lists
            NpcOp::ReloadSpells => {
                let Some(mut n) = self.entity.npcs.remove(&id) else {
                    return;
                };
                self.npc_add_spell_effects(&mut n).await;
                self.npc_load_spell_list(&mut n).await;
                self.entity.npcs.insert(id, n);
            }
            NpcOp::PickPocket(thief) => {
                if self.entity.clients.contains_key(&(thief as u16)) {
                    Box::pin(self.npc_pick_pocket(id, thief as u16)).await;
                }
            }
            // NPC::DoClassAttacks(target): each part waits for its own timer
            NpcOp::DoClassAttacks(target) => {
                let target = target as u16;
                if self.entity.mob_ref(target).is_some() {
                    Box::pin(self.npc_class_attacks(id, target)).await;
                }
            }
            NpcOp::SpecialAttacks {
                letters,
                perm,
                reset,
                remove,
            } => {
                self.npc_special_attacks(id, &letters, perm, reset, remove)
                    .await
            }
        }
    }

    /// `NPC::NextGuardPosition`: walk (run when running) to the guard point; the moved flag clears when there
    fn quest_next_guard_position(&mut self, id: u16) {
        let mut updates = vec![];
        {
            let Some(zone) = self.zone.as_mut() else {
                return;
            };
            let sp = &mut zone.spawns;
            let mut ctx = movement::Ctx {
                map: sp.map.as_ref(),
                water: sp.water.as_ref(),
                pathing: sp.pathing.as_mut(),
                rules: &self.rules,
                frame_time: sp.frame_time,
                now: crate::timer::current_time64(),
                out: &mut updates,
            };
            let Some(n) = self.entity.npcs.get_mut(&id) else {
                return;
            };
            let g = n.guard_point;
            let mode = if n.is_running {
                Mode::Running
            } else {
                Mode::Walking
            };
            movement::navigate_to(&mut ctx, n, g[0], g[1], g[2], mode);
            // IsPositionEqualWithinCertainZ(m_Position, m_GuardPoint, 5.0f)
            let p = n.position;
            if (p[0] - g[0]).abs() < 0.0001
                && (p[1] - g[1]).abs() < 0.0001
                && (p[2] - g[2]).abs() <= 5.0
            {
                n.moved = false;
            }
        }
        self.deliver_updates(updates);
    }

    /// `Mob::NPCSpecialAttacks(parse, permtag, reset, remove)`: each letter sets (or clears) one special
    /// ability; permtag 1 writes the letters to the NPC type's `npcspecialattks`.
    async fn npc_special_attacks(
        &mut self,
        id: u16,
        letters: &str,
        perm: i32,
        reset: bool,
        remove: bool,
    ) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if reset {
            // Mob::ClearSpecialAbilities
            let (special, param) = crate::combat_data::abilities("");
            n.ai.special = special;
            n.ai.special_param = param;
        }
        let level = i32::from(!remove);
        for ch in letters.chars() {
            // the SpecialAbility ids (common/emu_constants.h) of each letter
            let ids: &[usize] = match ch {
                'E' => &[2],
                'F' => &[5],
                'R' => &[3],
                'r' => &[4],
                'S' => &[1],
                'T' => &[6],
                // quad requires triple to work properly (a removal leaves the triple)
                'Q' if remove => &[7],
                'Q' => &[6, 7],
                'b' => &[9],
                'm' => &[10],
                'U' => &[12],
                'M' => &[13],
                'C' => &[14],
                'N' => &[15],
                'I' => &[16],
                'D' => &[17],
                'K' => &[18],
                'A' => &[19],
                'B' => &[20],
                'f' => &[21],
                'O' => &[22],
                'W' => &[23],
                'H' => &[24],
                'G' => &[25],
                'g' => &[26],
                'd' => &[27],
                'Y' => &[11],
                'L' => &[8],
                't' => &[29],
                'n' => &[30],
                'p' => &[31],
                'J' => &[32],
                'j' => &[33],
                'o' => &[34],
                'Z' => &[35],
                'i' => &[28],
                'e' => &[36],
                'h' => &[37],
                _ => &[],
            };
            for &a in ids {
                if let Some(v) = n.ai.special.get_mut(a) {
                    *v = level;
                }
            }
            if ch == 'S' && remove {
                // Mob::StopSpecialAbilityTimer
                // StopSpecialAbilityTimer(Summon)
                n.combat.summon = None;
            }
            if ch == 'o' {
                // upstream quirk kept: a removal makes the NPC destructible
                n.destructible = remove;
            }
        }
        n.sync_special_abilities();
        let type_id = n.npc_type.npc_id;
        if perm == 1 && type_id > 0 {
            let t = self.db.t("npc_types");
            let sql = format!(
                "UPDATE {t} SET npcspecialattks='{}' WHERE id = {}",
                eq_db_repos::escape(letters),
                // SetSpecialAttkFlag takes the id as a uint8, which writes another type's row past
                // id 255: the whole id here
                type_id
            );
            self.db.raw_ok(&sql).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// NPC::MoveTo fixes the spot's z with GetFixedZ's default offset of 5. With 0 the probe for the ground
    /// started below a spot that was already ground z (it is lowered by half the NPC's z offset), found
    /// the floor under the floor and sank a quest-spawned NPC that walks to FindGroundZ into a lower level.
    #[test]
    fn move_to_a_ground_z_stays_on_that_floor() {
        // a V1 map: two 100 x 100 floors, z = 0 and z = -15
        let mut b = vec![];
        b.extend(0x0100_0000u32.to_le_bytes());
        b.extend(4u32.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        for z in [0.0f32, -15.0] {
            for f in [
                [0., 0., z, 100., 0., z, 100., 100., z],
                [0., 0., z, 100., 100., z, 0., 100., z],
            ] {
                for v in f.iter().chain(&[0., 0., 1., 0.]) {
                    b.extend(v.to_le_bytes());
                }
            }
        }
        let map = eq_map::Map::from_bytes(&b).unwrap();
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut zone = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        zone.spawns.map = Some(map);
        s.zone = Some(zone);
        let mut n = Npc::new(
            Arc::new(NpcType::default()),
            0,
            [50.0, 50.0, 10.0, 0.0],
            None,
        );
        n.size = 12.0;
        let offset = n.z_offset();
        assert!(
            offset > 2.0,
            "the offset is what lowers the probe: {offset}"
        );
        let id = s.add_npc(n);
        s.npc_move_to(id, [50.0, 50.0, 0.0, 0.0], false);
        let z = s.entity.npcs[&id].wp.current[2];
        assert!((z - offset).abs() < 0.01, "on the upper floor: {z}");
    }

    /// NPC:MoveTo / eq.move_to (NPC::MoveTo): the NPC is sent walking to the spot under quest
    /// control, with the spot as the guard point when asked; a grid NPC keeps its waypoint to go
    /// back to. Before, the NPC was teleported there.
    #[test]
    fn move_to_sends_the_npc_walking() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = Arc::new(NpcType::default());
        let id = s.add_npc(Npc::new(t.clone(), 0, [0.0; 4], None));
        s.npc_move_to(id, [10.0, 0.0, 5.0, -1.0], true);
        let n = &s.entity.npcs[&id];
        assert_eq!(n.position, [0.0; 4], "not teleported");
        assert_eq!(n.wp.cur_wp, crate::movement::WP_QUEST_CONTROL_NO_GRID);
        assert!(n.wp.roamer);
        assert_eq!(&n.wp.current[..3], &[10.0, 0.0, 5.0]);
        assert_ne!(n.guard_point[3], -1.0, "the heading faces the spot");
        let g = s.add_npc(Npc::new(t, 0, [0.0; 4], None));
        {
            let n = s.entity.npcs.get_mut(&g).unwrap();
            (n.wp.grid, n.wp.cur_wp) = (-7, 3);
        }
        s.npc_move_to(g, [1.0, 1.0, 1.0, 0.0], false);
        let n = &s.entity.npcs[&g];
        assert_eq!((n.wp.grid, n.wp.save_wp), (7, 3));
        assert_eq!(n.wp.cur_wp, crate::movement::WP_QUEST_CONTROL_GRID);
    }

    /// Lua `NPC:ReloadSpells()` reads the NPC's spell effects list again (id 0: none), `NPC:PickPocket(client)` lets
    /// a thief far under the NPC's level fail with the pick pocket answer. Before, both calls were nil.
    #[tokio::test]
    async fn reload_spells_and_pick_pocket_of_a_script() {
        use eq_quest_lua::NpcOp;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 1;
        let cid = s.entity.add_client(c);
        let t = NpcType {
            level: 50,
            ..NpcType::default()
        };
        let nid = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&nid).unwrap().spell_effects = vec![(1, 2, 3, 4)];
        s.quest_act_npc(nid, NpcOp::ReloadSpells).await;
        assert!(s.entity.npcs[&nid].spell_effects.is_empty());
        s.quest_act_npc(nid, NpcOp::PickPocket(u32::from(cid)))
            .await;
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_PickPocket)
        );
    }

    /// `NPC:PickPocket` of a script that takes coin is Client::AddMoneyToPP: it leaves the hand-in's note.
    #[tokio::test]
    async fn a_picked_pocket_of_coin_leaves_the_hand_in_note() {
        use eq_quest_lua::NpcOp;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        // without a zone every roll is its lowest: the thief would be noticed
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 1;
        c.pp.skills[48] = 200;
        let cid = s.entity.add_client(c);
        let t = NpcType {
            level: 1,
            ..NpcType::default()
        };
        let nid = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&nid).unwrap().loot_coin.copper = 1000;
        // 5 tries in 100 are noticed
        for _ in 0..20 {
            s.quest_act_npc(nid, NpcOp::PickPocket(u32::from(cid)))
                .await;
            if { s.entity.clients[&cid].pp.copper } > 0 {
                break;
            }
        }
        assert!({ s.entity.clients[&cid].pp.copper } > 0);
        assert!(s.handin_money_noted.contains(&cid));
    }

    /// Lua `Mob:NPCSpecialAttacks("ERQ", 0)`: enrage, rampage, triple and quad attack replace the abilities;
    /// with remove, Q clears the quad only. Before, the call was nil.
    #[tokio::test]
    async fn a_script_sets_special_attacks_by_letter() {
        use eq_quest_lua::NpcOp;
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let nid = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&nid).unwrap().ai.special[1] = 1;
        let op = |letters: &str, reset, remove| NpcOp::SpecialAttacks {
            letters: letters.into(),
            perm: 0,
            reset,
            remove,
        };
        s.quest_act_npc(nid, op("ERQ", true, false)).await;
        let sp = s.entity.npcs[&nid].ai.special;
        assert_eq!((sp[1], sp[2], sp[3], sp[6], sp[7]), (0, 1, 1, 1, 1));
        s.quest_act_npc(nid, op("Q", false, true)).await;
        let sp = s.entity.npcs[&nid].ai.special;
        assert_eq!((sp[6], sp[7]), (1, 0));
        assert!(
            s.entity.npcs[&nid]
                .npc_type
                .special_abilities
                .contains("2,1")
        );
    }

    /// the NPC calls of a script: waypoint update, roam box, taunting, swarm target, guard walk, scale
    #[tokio::test]
    async fn waypoint_roam_box_taunt_swarm_and_guard_calls_of_a_script() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        let nid = s.add_npc(Npc::new(
            Arc::new(NpcType::default()),
            0,
            [10.0, 20.0, 0.0, 0.0],
            None,
        ));
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.wp.list = vec![crate::movement::Wp {
                x: 1.0,
                y: 2.0,
                z: 3.0,
                heading: 4.0,
                pause: 5,
                ..Default::default()
            }];
            n.guard_point = [10.0, 20.0, 0.0, 0.0];
            n.moved = true;
        }
        let dir = std::env::temp_dir().join(format!("zz_w4g_npc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e)
               local n = eq.get_entity_list():GetNPCByID(tonumber(e.message:match('%d+')))
               if e.message:find('set') then
                 n:UpdateWaypoint(0)
                 n:SetSimpleRoamBox(30)
                 n:SetTaunting(true)
                 n:SetSwarmTarget(5)
                 n:StartSwarmTimer(1000)
                 n:NextGuardPosition()
                 n:CalculateNewWaypoint()
                 n:ScaleNPC(20)
               else
                 e.self:SetEntityVariable('taunt', tostring(n:IsTaunting()))
               end
             end",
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
        s.quest_event_player(crate::quest::Event::Say, cid, &format!("{nid} set"));
        s.quest_flush().await;
        let n = &s.entity.npcs[&nid];
        assert_eq!(n.wp.current, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(n.wp.cur_wp_pause, 5);
        assert_eq!((n.roambox.max_x, n.roambox.min_y), (40.0, -10.0));
        assert_eq!(n.roambox.distance, 15.0);
        assert!(n.taunting);
        assert!(!n.moved, "standing on the guard point clears moved");
        assert_eq!(n.level, 20);
        s.quest_event_player(crate::quest::Event::Say, cid, &format!("{nid} get"));
        s.quest_flush().await;
        assert_eq!(
            s.quest_prox
                .npc_vars
                .get(&(cid, "taunt".to_string()))
                .map(String::as_str),
            Some("true")
        );
        // a pet answers with what its owner's taunt button says
        let mut p =
            crate::pets::PetState::new(cid, b"Owner".to_vec(), crate::pets::pet_type::NORMAL, 0, 0);
        assert!(!p.taunting);
        for on in [false, true] {
            p.taunting = on;
            s.entity.npcs.get_mut(&nid).unwrap().pet = Some(p.clone());
            s.quest_event_player(crate::quest::Event::Say, cid, &format!("{nid} get"));
            s.quest_flush().await;
            assert_eq!(
                s.quest_prox.npc_vars.get(&(cid, "taunt".to_string())),
                Some(&on.to_string())
            );
        }
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
