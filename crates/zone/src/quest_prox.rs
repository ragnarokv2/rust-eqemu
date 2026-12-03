//! NPC proximities set by quest scripts (`eq.set_proximity`, QuestManager::set_proximity): the box
//! check of EntityList::ProcessMove for a client (EVENT_ENTER / EVENT_EXIT), EVENT_PROXIMITY_SAY
//! (EntityList::ProcessProximitySay), and the other quest actions of this slice (`eq.set_anim`,
//! `Mob:SetRunning`, `NPC:ModifyNPCStat`).
//!
//! Not ported: the area list (EVENT_ENTER_AREA / LEAVE_AREA), the task proximities of
//! Client::ProcessTaskProximities, `eq.set_proximity_range`. `ModifyNPCStat` only records the
//! `modify_stat_<name>` entity variable: applying the stats waits for the combat state refactor.

use std::collections::HashMap;

use crate::Server;
use crate::quest::{EntRef, Event};
use crate::timer::Timer;

/// ClientProximity_interval
const CLIENT_PROXIMITY_INTERVAL: u32 = 150;

/// NPCProximity
#[derive(Clone, Copy, Debug)]
pub struct Prox {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub say: bool,
}

#[derive(Default)]
pub struct QuestProx {
    /// EntityList::proximity_list with each NPC's NPCProximity
    pub npcs: HashMap<u16, Prox>,
    /// QuestManager::HaveProximitySays
    pub say_in_use: bool,
    /// Client::m_Proximity (the last place the box check ran for); absent = FLT_MAX
    last: HashMap<u16, [f32; 3]>,
    timers: HashMap<u16, Timer>,
    /// NPC::SetEntityVariable
    pub npc_vars: HashMap<(u16, String), String>,
    /// Zone::SetVariable (a std::map upstream: names sorted)
    pub zone_vars: std::collections::BTreeMap<String, String>,
}

impl Prox {
    fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }
}

impl Server {
    /// The proximity_timer.Check() branch of Handle_OP_ClientUpdate.
    pub(crate) fn quest_proximity_update(&mut self, id: u16, loc: [f32; 3]) {
        let due = self
            .quest_prox
            .timers
            .entry(id)
            .or_insert_with(|| Timer::new(CLIENT_PROXIMITY_INTERVAL))
            .check();
        if !due {
            return;
        }
        self.quest_process_move(id, loc);
        self.quest_prox.last.insert(id, loc);
    }

    /// EntityList::ProcessMove(Client, location): an event for every box the client crossed.
    pub(crate) fn quest_process_move(&mut self, id: u16, loc: [f32; 3]) {
        let last = self.quest_prox.last.get(&id).copied();
        let mut events: Vec<(u16, Event)> = vec![];
        for (&npc, p) in &self.quest_prox.npcs {
            let old_in = last.is_some_and(|l| p.contains(l));
            let new_in = p.contains(loc);
            if old_in && !new_in {
                events.push((npc, Event::Exit));
            } else if new_in && !old_in {
                events.push((npc, Event::Enter));
            }
        }
        events.sort_by_key(|e| e.0);
        for (npc, ev) in events {
            self.quest_event_npc(ev, npc, Some(EntRef::client(id as u32)), "", 0, &[]);
        }
    }

    /// EntityList::ProcessProximitySay
    pub(crate) fn quest_proximity_say(&mut self, id: u16, message: &str, language: u8) {
        if !self.quest_prox.say_in_use {
            return;
        }
        let Some(pos) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let mut hit: Vec<u16> = self
            .quest_prox
            .npcs
            .iter()
            .filter(|(_, p)| p.say && p.contains([pos[0], pos[1], pos[2]]))
            .map(|(&n, _)| n)
            .collect();
        hit.sort_unstable();
        for npc in hit {
            self.quest_event_npc(
                Event::ProximitySay,
                npc,
                Some(EntRef::client(id as u32)),
                message,
                u32::from(language),
                &[],
            );
        }
    }

    /// An entity left the zone: its proximity and the client's last place go.
    pub(crate) fn quest_prox_removed(&mut self, id: u16) {
        self.quest_prox.npcs.remove(&id);
        self.quest_prox.last.remove(&id);
        self.quest_prox.timers.remove(&id);
        self.quest_prox.npc_vars.retain(|(n, _), _| *n != id);
    }

    /// Mob:SetAppearance(eaX): the animation to everyone, the client included. A client's sitting
    /// flag follows (standing/sitting only); other values are just shown.
    pub(crate) fn quest_set_appearance(&mut self, id: u16, value: u32) {
        // _eaMaxAppearance = 5
        if value >= 5 {
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.appearance = value as u8;
        } else if let Some(c) = self.cl(id) {
            if value <= 1 {
                c.combat.sitting = value == 1;
            }
        } else {
            return;
        }
        self.send_appearance(id, 14, crate::npc::appearance_value(value as u8), true);
    }

    /// QuestManager::setanim: Mob::SetAppearance of the first NPC of that type
    /// Mob::FindGroundZ: the map's best z under (x, y) at the mob's z + the offset
    pub(crate) fn quest_find_ground_z(&self, id: u16, x: f32, y: f32, z_offset: f32) -> f32 {
        let Some(z) = self
            .entity
            .clients
            .get(&id)
            .map(|c| c.position[2])
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.position[2]))
        else {
            return eq_map::BEST_Z_INVALID;
        };
        let Some(map) = self.zone.as_ref().and_then(|zn| zn.spawns.map.as_ref()) else {
            return eq_map::BEST_Z_INVALID;
        };
        map.find_best_z(&mut eq_map::Vec3::new(x, y, z + z_offset), None)
    }

    /// Mob::CheckLosFN(other) / CheckLosFN(x, y, z, size): false without a map or either mob
    /// (SetLastLosState is not ported: nothing here reads it).
    pub(crate) fn quest_check_los(&self, id: u16, to: eq_quest_lua::LosTarget) -> bool {
        let Some(me) = self.entity.mob_ref(id) else {
            return false;
        };
        let (pos, size) = match to {
            eq_quest_lua::LosTarget::Mob(o) => match self.entity.mob_ref(o as u16) {
                Some(m) => ([m.position[0], m.position[1], m.position[2]], m.size),
                None => return false,
            },
            eq_quest_lua::LosTarget::Loc { pos, size } => (pos, size),
        };
        let Some(map) = self.zone.as_ref().and_then(|zn| zn.spawns.map.as_ref()) else {
            return false;
        };
        eq_map::map::check_los_fn(
            map,
            eq_map::Vec3::new(me.position[0], me.position[1], me.position[2]),
            me.size,
            eq_map::Vec3::new(pos[0], pos[1], pos[2]),
            size,
        )
    }

    pub(crate) fn quest_set_anim(&mut self, npc_type: u32, anim: i32) {
        // _eaMaxAppearance = 5
        if !(0..5).contains(&anim) {
            return;
        }
        let Some(id) = self
            .entity
            .npcs
            .values()
            .filter(|n| n.npc_type.npc_id == npc_type)
            .map(|n| n.id)
            .min()
        else {
            return;
        };
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.appearance = anim as u8;
        }
        // AppearanceType::Animation
        self.send_appearance(id, 14, anim as u32, false);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::quest::HostAction;

    /// One entity-variable store and one zone-variable store: what the cross zone messages and the GM
    /// commands wrote (`quest_prox.npc_vars` / `zone_vars`) is what a script reads, and what a script
    /// writes is what they read; a removed entity loses its variables.
    #[tokio::test(flavor = "current_thread")]
    async fn scripts_share_the_entity_and_zone_variable_stores_with_the_server() {
        use crate::client::{Client, ClientState, ConnState};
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
        let id = s.entity.add_client(c);
        let dir = std::env::temp_dir().join(format!("zz_vars_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_say(e)\n\
               e.self:Message(15, 'got ' .. e.self:GetEntityVariable('flag') .. ' ' .. e.self:GetEntityVariable('none') .. '|')\n\
               e.self:SetEntityVariable('lua', 'set')\n\
               e.self:Message(15, 'again ' .. e.self:GetEntityVariable('lua') .. tostring(e.self:EntityVariableExists('lua')))\n\
               local z = eq.get_zone()\n\
               e.self:Message(15, 'zone ' .. z:GetVariable('fromgm') .. ' ' .. #z:GetVariables())\n\
               z:SetVariable('fromlua', '7')\n\
               z:DeleteVariable('fromgm')\n\
               e.self:Message(15, 'zone2 ' .. tostring(z:VariableExists('fromgm')) .. ' ' .. z:GetVariable('fromlua'))\n\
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
        // written by a cross zone message / the GM command
        s.quest_prox
            .npc_vars
            .insert((id, "flag".to_string()), "on".to_string());
        s.quest_prox
            .zone_vars
            .insert("fromgm".to_string(), "1".to_string());
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.quest_event_player(crate::quest::Event::Say, id, "hi");
        s.quest_flush().await;
        let has = |s: &crate::Server, text: &str| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text.as_bytes()))
        };
        assert!(
            has(&s, "got on |"),
            "a store write of the server reaches the script"
        );
        assert!(
            has(&s, "again settrue"),
            "a script reads its own write at once"
        );
        assert!(has(&s, "zone 1 1"));
        assert!(has(&s, "zone2 false 7"));
        // what the script wrote is in the server's stores
        assert_eq!(s.quest_prox.npc_vars[&(id, "lua".to_string())], "set");
        assert_eq!(
            s.quest_prox.zone_vars.get("fromlua").map(String::as_str),
            Some("7")
        );
        assert!(!s.quest_prox.zone_vars.contains_key("fromgm"));
        // the entity leaves: its variables go
        s.quest_prox_removed(id);
        assert!(s.quest_prox.npc_vars.is_empty());
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `GetEntityVariables` and `ClearEntityVariables` of a script, with a script's own writes seen at once
    #[tokio::test(flavor = "current_thread")]
    async fn the_list_and_clear_calls_of_the_entity_variables() {
        use crate::client::{Client, ClientState, ConnState};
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
        let id = s.entity.add_client(c);
        let dir = std::env::temp_dir().join(format!("zz_w4g_evars_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e)
               e.self:SetEntityVariable('b', 'x')
               e.self:SetEntityVariable('a', '1')
               e.self:DeleteEntityVariable('b')
               local names = e.self:GetEntityVariables()
               local cleared = e.self:ClearEntityVariables()
               e.self:SetEntityVariable('res', #names .. names[1] .. tostring(cleared) .. #e.self:GetEntityVariables())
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
        s.quest_prox
            .npc_vars
            .insert((id, "old".to_string()), "z".to_string());
        s.quest_event_player(crate::quest::Event::Say, id, "hi");
        s.quest_flush().await;
        let mut left: Vec<_> = s
            .quest_prox
            .npc_vars
            .iter()
            .filter(|((m, _), _)| *m == id)
            .map(|((_, k), v)| (k.clone(), v.clone()))
            .collect();
        left.sort();
        // 'a' and the one the server wrote ('old') were listed, sorted; the clear took both (none left when read), res is written after it
        assert_eq!(left, vec![("res".to_string(), "2atrue0".to_string())]);
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The zone script (`<zone>/zone.lua`, `global/global_zone.lua`): `e.self` is the zone and the events
    /// of a popup answer, an NPC despawn and a death reach it with their fields.
    #[tokio::test(flavor = "current_thread")]
    async fn the_zone_script_hears_popups_despawns_and_deaths() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::quest::Event;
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
            Arc::new(NpcType {
                npc_id: 9,
                name: "a_rat".into(),
                ..Default::default()
            }),
            0,
            [1.0; 4],
            None,
        ));
        let dir = std::env::temp_dir().join(format!("zz_zone_script_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("qeynos2")).unwrap();
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("qeynos2/zone.lua"),
            "function event_popup_response(e) e.self:SetVariable('popup', e.popup_id .. ' ' .. e.other:GetID() .. ' ' .. e.self:GetShortName()) end\n\
             function event_despawn_zone(e) e.self:SetVariable('despawn', tostring(e.other:GetID())) end\n\
             function event_death_zone(e) e.self:SetVariable('death', e.killer_id .. ' ' .. e.damage .. ' ' .. e.killed:GetID()) return 0 end",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_zone.lua"),
            "function event_popup_response(e) e.self:SetVariable('global', 'yes') end",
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
        let who = Some(eq_quest_lua::EntRef::client(u32::from(cid)));
        s.quest_event_zone(
            Event::PopupResponse,
            "77",
            0,
            eq_quest_lua::ZoneArgs {
                other: who,
                ..Default::default()
            },
        );
        s.quest_event_zone(
            Event::DespawnZone,
            "",
            0,
            eq_quest_lua::ZoneArgs {
                other: Some(eq_quest_lua::EntRef::npc(u32::from(nid))),
                ..Default::default()
            },
        );
        let z = |s: &crate::Server, k: &str| s.quest_prox.zone_vars.get(k).cloned();
        s.quest_flush().await;
        assert_eq!(z(&s, "popup"), Some(format!("77 {cid} qeynos2")));
        assert_eq!(
            z(&s, "global"),
            Some("yes".to_string()),
            "the global zone script too"
        );
        assert_eq!(z(&s, "despawn"), Some(nid.to_string()));
        // an event the scripts do not define costs nothing and runs nothing
        assert_eq!(
            s.quest_event_zone(Event::SpawnZone, "", 0, Default::default()),
            0
        );
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn script_actions_set_and_clear_the_box_and_the_npc_flags() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let t = NpcType {
            npc_id: 77,
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        s.quest_do(HostAction::SetProximity {
            npc: u32::from(id),
            min: [-10.0, -10.0, -5.0],
            max: [10.0, 10.0, 5.0],
            say: true,
        })
        .await;
        let p = s.quest_prox.npcs[&id];
        assert!(p.contains([0.0, 10.0, -5.0]) && !p.contains([0.0, 10.1, 0.0]));
        assert!(s.quest_prox.say_in_use);
        s.quest_do(HostAction::ProximitySay { enable: false }).await;
        assert!(!s.quest_prox.say_in_use);
        s.quest_do(HostAction::SetRunning {
            id: u32::from(id),
            running: true,
        })
        .await;
        assert!(s.entity.npcs[&id].is_running);
        s.quest_do(HostAction::ModifyNpcStat {
            id: u32::from(id),
            stat: "AC".into(),
            value: "9".into(),
        })
        .await;
        assert_eq!(
            s.quest_prox.npc_vars[&(id, "modify_stat_ac".to_string())],
            "9"
        );
        s.quest_do(HostAction::SetAppearance {
            id: u32::from(id),
            value: 3,
        })
        .await;
        assert_eq!(s.entity.npcs[&id].appearance, 3);
        s.quest_set_anim(77, 1);
        assert_eq!(s.entity.npcs[&id].appearance, 1);
        s.quest_set_anim(77, 9); // out of range: ignored
        assert_eq!(s.entity.npcs[&id].appearance, 1);
        s.quest_do(HostAction::ClearProximity { npc: u32::from(id) })
            .await;
        s.quest_prox_removed(id);
        assert!(s.quest_prox.npcs.is_empty() && s.quest_prox.npc_vars.is_empty());
    }
}
