//! `ActOp::Npc`: the waypoint, roam box, scale, swarm and taunt calls of `Lua_NPC` (W4g).

use eq_quest_lua::NpcOp;

use crate::Server;
use crate::movement::{self, Mode};

impl Server {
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
            }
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
                    Box::pin(self.npc_knight_attack(id, target)).await;
                    Box::pin(self.npc_class_attacks(id, target)).await;
                }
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
                now: crate::timer::current_time(),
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
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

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
        s.quests = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
