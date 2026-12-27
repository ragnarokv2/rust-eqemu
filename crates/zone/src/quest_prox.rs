//! NPC proximities set by quest scripts (`eq.set_proximity`, QuestManager::set_proximity): the box
//! check of EntityList::ProcessMove for a client (EVENT_ENTER / EVENT_EXIT), EVENT_PROXIMITY_SAY
//! (EntityList::ProcessProximitySay), and the other quest actions of this slice (`eq.set_anim`,
//! `Mob:SetRunning`, `NPC:ModifyNPCStat`).
//!
//! The area list (EVENT_ENTER_AREA / LEAVE_AREA) is below; the task proximities of
//! Client::ProcessTaskProximities are `handle_task_explore`, and `eq.set_proximity_range` sets the box.
//! `ModifyNPCStat` records the `modify_stat_<name>` entity variable and applies the stat (`modify_stat`; the combat state refactor is done).

use std::collections::HashMap;

use crate::Server;
use crate::quest::{EntRef, Event};
use crate::timer::Timer;

/// `EntityList::Area` (`eq.add_area`): a box that raises EVENT_ENTER_AREA / EVENT_LEAVE_AREA
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub id: i32,
    pub kind: i32,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Area {
    fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }
}

/// ClientProximity_interval
const CLIENT_PROXIMITY_INTERVAL: u32 = 150;

/// `min` / `max` are what NPC::GetProximityMinX, NPC::GetProximityMaxX, NPC::GetProximityMinY, NPC::GetProximityMaxY, NPC::GetProximityMinZ and NPC::GetProximityMaxZ return
/// NPCProximity
#[derive(Clone, Copy, Debug)]
pub struct Prox {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub say: bool,
}

#[derive(Default)]
pub struct QuestProx {
    /// (entity id, clean name, position) of the NPC whose event is being applied after it left the NPC list (a dying
    /// NPC): the C++ speaks while the mob still exists, here what its script said is sent afterwards
    pub(crate) departed: Option<(u16, String, [f32; 3])>,
    /// who targeted the speaker of the queued line being said when it left
    pub(crate) departed_listeners: Vec<u16>,
    /// an NPC with an entry here is NPC::IsProximitySet
    /// EntityList::proximity_list with each NPC's NPCProximity
    pub npcs: HashMap<u16, Prox>,
    /// QuestManager::HaveProximitySays
    pub say_in_use: bool,
    /// Client::m_Proximity (the last place the box check ran for); absent = FLT_MAX
    last: HashMap<u16, [f32; 3]>,
    pub(crate) timers: HashMap<u16, Timer>,
    /// (grouped, raided) of each client when EVENT_GROUP_CHANGE last looked
    pub group_state: HashMap<u16, (bool, bool)>,
    /// `EntityList::area_list`
    pub areas: Vec<Area>,
    /// where each NPC was when its area boxes were last checked (the C++ reads the NPC's own position before the
    /// step; here the last step or movement update)
    pub npc_last: HashMap<u16, [f32; 3]>,
    /// NPC::SetEntityVariable
    pub npc_vars: HashMap<(u16, String), String>,
    /// entity variable events `NPC::ModifyNPCStat` raised per NPC since the queued script actions last all ran
    pub stat_events: HashMap<u16, u32>,
    /// Zone::SetVariable (a std::map upstream: names sorted)
    pub zone_vars: std::collections::BTreeMap<String, String>,
}

impl Prox {
    fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }
}

impl Server {
    /// Client::Client builds proximity_timer running (client.cpp:460), so the first position update is checked.
    pub(crate) fn quest_prox_joined(&mut self, id: u16) {
        self.quest_prox
            .timers
            .insert(id, Timer::new(CLIENT_PROXIMITY_INTERVAL));
    }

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
        // ClientTaskState::ProcessTaskProximities: only for a position that changed since the last pass
        if self.quest_prox.last.insert(id, loc) != Some(loc)
            && self.rules.b("TaskSystem:EnableTaskProximity")
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.explore_at = Some(loc);
        }
    }

    /// EVENT_HATE_LIST of NPC::Death's `WipeHateList()` (attack.cpp:2969, hate_list.cpp:50): the joins the quest pass has
    /// not raised yet, then a leave for every mob on the list, in list order. `n` is out of the NPC list.
    pub(crate) fn quest_npc_hate_wiped(&mut self, n: &mut crate::npc::Npc, corpse: bool) {
        if !self
            .quests
            .as_ref()
            .is_some_and(|q| q.event_mentioned("event_hate_list"))
        {
            return;
        }
        let mut changes = n.combat.hate.take_changes();
        changes.extend(n.combat.hate.ids().map(|who| (who, false)));
        for (who, joined) in changes {
            if let Some(r) = self.mob_entref(who) {
                let data = if joined { "1" } else { "0" };
                let known = Some((&*n, corpse));
                self.quest_event_npc_with(Event::HateList, n.id, known, Some(r), data, 0, &[]);
            }
        }
    }

    /// (`Mob::SetRaidGrouped`'s EVENT_GROUP_CHANGE; the flag itself is the raid membership)
    /// What the script events of this loop pass need that the engines only mark: EVENT_HATE_LIST (who joined or
    /// left an NPC's hate list; shortcut: raised here, at the start of the quest pass, not at the change) and
    /// EVENT_GROUP_CHANGE (`Mob::SetGrouped` / `SetRaidGrouped`; shortcut: raised when a client's group or raid
    /// state differs from the one seen last, not on every call)
    pub(crate) fn quest_poll_state_events(&mut self) {
        let Some(q) = self.quests.as_ref() else {
            return;
        };
        let hate = q.event_mentioned("event_hate_list");
        let group = q.event_mentioned("event_group_change");
        crate::hate_list::RECORD_CHANGES.set(hate);
        if hate {
            let mut ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
            ids.sort_unstable();
            for npc in ids {
                let changes = self
                    .entity
                    .npcs
                    .get_mut(&npc)
                    .map(|n| n.combat.hate.take_changes())
                    .unwrap_or_default();
                for (who, joined) in changes {
                    if let Some(r) = self.mob_entref(who) {
                        let data = if joined { "1" } else { "0" };
                        self.quest_event_npc(Event::HateList, npc, Some(r), data, 0, &[]);
                    }
                }
            }
        }
        if group {
            let mut ids: Vec<u16> = self.entity.clients.keys().copied().collect();
            ids.sort_unstable();
            for id in ids {
                let now = (
                    self.group_id_of_client(id).is_some(),
                    self.raid_of_client(id).is_some(),
                );
                let before = self.quest_prox.group_state.insert(id, now);
                if before.unwrap_or_default() != now {
                    self.quest_event_player(Event::GroupChange, id, "");
                }
            }
        }
    }

    /// `EntityList::AddArea` (replaces an area of the same id), `RemoveArea`, `ClearAreas`
    pub(crate) fn quest_add_area(&mut self, id: i32, kind: i32, b: [f32; 6]) {
        self.quest_prox.areas.retain(|a| a.id != id);
        let ord = |a: f32, b: f32| if a > b { (b, a) } else { (a, b) };
        let (x0, x1) = ord(b[0], b[1]);
        let (y0, y1) = ord(b[2], b[3]);
        let (z0, z1) = ord(b[4], b[5]);
        self.quest_prox.areas.push(Area {
            id,
            kind,
            min: [x0, y0, z0],
            max: [x1, y1, z1],
        });
    }

    /// The areas a client or NPC crossed between `last` (None: outside everything) and `loc`:
    /// (area, entered)
    fn areas_crossed(&self, last: Option<[f32; 3]>, loc: [f32; 3]) -> Vec<(Area, bool)> {
        self.quest_prox
            .areas
            .iter()
            .filter_map(|a| {
                let (old_in, new_in) = (last.is_some_and(|l| a.contains(l)), a.contains(loc));
                (old_in != new_in).then_some((*a, new_in))
            })
            .collect()
    }

    /// EntityList::ProcessMove(NPC, x, y, z): the area events of an NPC that moved
    pub(crate) fn quest_npc_area_move(&mut self, id: u16, loc: [f32; 3]) {
        if self.quest_prox.areas.is_empty() {
            return;
        }
        // the first sighting of an NPC is its baseline
        let Some(last) = self.quest_prox.npc_last.insert(id, loc) else {
            return;
        };
        for (a, entered) in self.areas_crossed(Some(last), loc) {
            let ev = if entered {
                Event::EnterArea
            } else {
                Event::LeaveArea
            };
            self.quest_event_npc(ev, id, None, &format!("{} {}", a.id, a.kind), 0, &[]);
        }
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
        // the areas, after the boxes (EVENT_ENTER_AREA / EVENT_LEAVE_AREA of the player's script)
        for (a, entered) in self.areas_crossed(last, loc) {
            let ev = if entered {
                Event::EnterArea
            } else {
                Event::LeaveArea
            };
            self.quest_event_player(ev, id, &format!("{} {}", a.id, a.kind));
        }
    }

    /// `Client::ClearAllProximities`: a move to nowhere, so that every proximity the client stood in gets its
    /// EVENT_EXIT and every area its EVENT_LEAVE_AREA (at a death, a sacrifice and a disconnect).
    pub(crate) fn quest_clear_all_proximities(&mut self, id: u16) {
        let nowhere = [f32::MAX; 3];
        self.quest_process_move(id, nowhere);
        self.quest_prox.last.insert(id, nowhere);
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

    /// (NPC::~NPC's entity_list.RemoveProximity; the rest of the destructor is the drop of the Npc)
    /// An entity left the zone: its proximity and the client's last place go.
    pub(crate) fn quest_prox_removed(&mut self, id: u16) {
        self.quest_prox.npcs.remove(&id);
        self.quest_prox.npc_last.remove(&id);
        self.quest_prox.group_state.remove(&id);
        self.quest_prox.last.remove(&id);
        self.quest_prox.timers.remove(&id);
        self.quest_prox.npc_vars.retain(|(n, _), _| *n != id);
    }

    /// A client got a new entity id (its corpse keeps the old one): what is kept for it by id follows it.
    /// In the C++ these are members of the `Client` (its entity variables, `m_Proximity`, the proximity
    /// timer), so its death does not touch them, and the corpse starts with none.
    pub(crate) fn quest_prox_rekey(&mut self, old: u16, new: u16) {
        let p = &mut self.quest_prox;
        if let Some(v) = p.last.remove(&old) {
            p.last.insert(new, v);
        }
        if let Some(v) = p.timers.remove(&old) {
            p.timers.insert(new, v);
        }
        if let Some(v) = p.group_state.remove(&old) {
            p.group_state.insert(new, v);
        }
        let names: Vec<String> = p
            .npc_vars
            .keys()
            .filter(|(id, _)| *id == old)
            .map(|(_, name)| name.clone())
            .collect();
        for name in names {
            if let Some(v) = p.npc_vars.remove(&(old, name.clone())) {
                p.npc_vars.insert((new, name), v);
            }
        }
    }

    /// Mob::SetAppearance(eaX, ignore_self): the animation to everyone, the client itself only without
    /// `ignore_self`; nothing for a client that has that appearance already (mob.cpp:4448).
    pub(crate) fn quest_set_appearance(&mut self, id: u16, value: u32, ignore_self: bool) {
        // _eaMaxAppearance = 5
        if value >= 5 {
            return;
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.appearance = value as u8;
        } else if let Some(c) = self.cl(id) {
            if c.combat.appearance == value as u8 {
                return;
            }
            c.combat.appearance = value as u8;
            // a charmed or feared client also gets the Freeze animation
            if self.client_ai_controlled(id) {
                self.send_appearance(
                    id,
                    14,
                    crate::npc::appearance_value(value as u8),
                    !ignore_self,
                );
                let mut sa: crate::structs::emu::SpawnAppearance_Struct = crate::pod::zeroed();
                (sa.spawn_id, sa.r#type, sa.parameter) = (id, 14, 102);
                if let Some(c) = self.cl(id) {
                    c.queue(eq_rof2::ops::OP_SpawnAppearance, crate::pod::to_vec(&sa));
                }
                return;
            }
        } else {
            return;
        }
        self.send_appearance(
            id,
            14,
            crate::npc::appearance_value(value as u8),
            !ignore_self,
        );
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
        // no map: everything is in sight (LOS_DEFAULT_CAN_SEE, Mob::CheckLosFN)
        let Some(map) = self.zone.as_ref().and_then(|zn| zn.spawns.map.as_ref()) else {
            return true;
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

    /// The proximity timer runs from the join, so the first position update 150 ms later is already checked.
    #[test]
    fn the_first_position_update_after_joining_is_checked_for_proximity() {
        crate::timer::set_for_test(1_000);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let id = s.client_new("127.0.0.1:0".parse().unwrap());
        crate::timer::set_for_test(1_151);
        s.quest_proximity_update(id, [1.0, 2.0, 3.0]);
        assert_eq!(s.quest_prox.last.get(&id), Some(&[1.0, 2.0, 3.0]));
    }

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

    /// `eq.add_area` / `remove_area` / `clear_areas` and EVENT_ENTER_AREA / EVENT_LEAVE_AREA for a client and
    /// an NPC
    #[tokio::test(flavor = "current_thread")]
    async fn areas_raise_enter_and_leave_events_for_clients_and_npcs() {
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
        let nid = s.add_npc(Npc::new(
            Arc::new(NpcType::default()),
            0,
            [0.0, 0.0, 0.0, 0.0],
            None,
        ));
        let dir = std::env::temp_dir().join(format!("zz_w4g_areas_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e)
               eq.add_area(7, 3, 100, 0, 0, 100, -10, 10)
             end
             function event_enter_area(e) e.self:SetEntityVariable('in', e.area_id .. ':' .. e.area_type) end
             function event_leave_area(e) e.self:SetEntityVariable('out', e.area_id .. ':' .. e.area_type) end",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_enter_area(e) e.self:SetEntityVariable('in', e.area_id .. ':' .. e.area_type) end
             function event_leave_area(e) e.self:SetEntityVariable('out', e.area_id .. ':' .. e.area_type) end",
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
        s.quest_event_player(crate::quest::Event::Say, id, "go");
        s.quest_flush().await;
        // the box was given with min and max swapped on x: 0..100
        assert_eq!(s.quest_prox.areas.len(), 1);
        assert_eq!(s.quest_prox.areas[0].min, [0.0, 0.0, -10.0]);
        let var = |s: &crate::Server, who: u16, k: &str| {
            s.quest_prox.npc_vars.get(&(who, k.to_string())).cloned()
        };
        // the client walks in, then out
        s.quest_prox.last.insert(id, [500.0, 500.0, 0.0]);
        s.quest_process_move(id, [50.0, 50.0, 0.0]);
        s.quest_prox.last.insert(id, [50.0, 50.0, 0.0]);
        s.quest_flush().await;
        assert_eq!(var(&s, id, "in").as_deref(), Some("7:3"));
        assert_eq!(var(&s, id, "out"), None);
        s.quest_process_move(id, [500.0, 500.0, 0.0]);
        s.quest_flush().await;
        assert_eq!(var(&s, id, "out").as_deref(), Some("7:3"));
        // ClearAllProximities (a death, a disconnect): a client inside the area leaves it
        s.quest_prox.npc_vars.remove(&(id, "out".to_string()));
        s.quest_prox.last.insert(id, [50.0, 50.0, 0.0]);
        s.quest_clear_all_proximities(id);
        s.quest_flush().await;
        assert_eq!(var(&s, id, "out").as_deref(), Some("7:3"));
        assert_eq!(s.quest_prox.last[&id], [f32::MAX; 3]);
        // the NPC: the first sighting is the baseline, the next one inside is an enter, the last one a leave
        s.quest_npc_area_move(nid, [500.0, 500.0, 0.0]);
        s.quest_npc_area_move(nid, [10.0, 10.0, 0.0]);
        s.quest_flush().await;
        assert_eq!(var(&s, nid, "in").as_deref(), Some("7:3"));
        s.quest_npc_area_move(nid, [-50.0, 10.0, 0.0]);
        s.quest_flush().await;
        assert_eq!(var(&s, nid, "out").as_deref(), Some("7:3"));
        // remove_area / clear_areas
        s.quest_prox.areas.clear();
        s.quest_npc_area_move(nid, [10.0, 10.0, 0.0]);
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
            ignore_self: true,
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
