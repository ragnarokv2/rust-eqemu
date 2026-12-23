//! `SharedTaskManager` (world/shared_task_manager.cpp), `SharedTaskWorldMessaging` (world/shared_task_world_messaging.cpp)
//! and `SharedTask` (common/shared_tasks.cpp) - upstream 1d9cb5c.
//!
//! World owns the shared tasks: the zones ask for a task, the members, the leader and the activity counts, and world
//! answers every member's zone with the `ServerOP_SharedTask*` messages. The state is kept in the `shared_tasks`,
//! `shared_task_members`, `shared_task_activity_state` and `shared_task_dynamic_zones` rows and restored at boot.
//!
//! The dynamic zone of a shared task (`LoadDynamicZoneTemplate`, `CreateDynamicZone`, the members, leader and end of
//! the task's dynamic zones) is made and kept in step through `dz_mgr.rs`.

use std::collections::HashMap;

use eq_db_repos::Cells;
use eq_db_repos::tables::{
    dynamic_zone_templates::DynamicZoneTemplates, task_activities::TaskActivities, tasks::Tasks,
};

use crate::ops;
use crate::timer::Timer;
use crate::world::World;

/// `TASK_TYPE_SHARED`
const TASK_TYPE_SHARED: i8 = 1;
/// `TaskTimerType`
const TIMER_REPLAY: i32 = 0;
const TIMER_REQUEST: i32 = 1;
/// `Chat::Yellow`, `Chat::Red`, `Chat::White`
const YELLOW: u32 = 15;
const RED: u32 = 13;
const WHITE: u32 = 0;

/// `TaskStr` (common/tasks.h)
mod task_str {
    pub const LVL_SPREAD_HIGH: u32 = 8890;
    pub const MAX_PLAYERS: u32 = 8891;
    pub const MIN_PLAYERS: u32 = 8895;
    pub const SEND_INVITE_TO: u32 = 8916;
    pub const COULD_NOT_BE_INVITED: u32 = 8917;
    pub const NOT_LEADER: u32 = 8919;
    pub const IS_NOT_MEMBER: u32 = 8922;
    pub const PLAYER_REMOVED: u32 = 8924;
    pub const LEADER_PRINT: u32 = 8928;
    pub const MEMBERS_PRINT: u32 = 8929;
    pub const COULD_NOT_JOIN: u32 = 8932;
    pub const PLAYER_DECLINED_OFFER: u32 = 8933;
    pub const REQUEST_HAVE: u32 = 8935;
    pub const REQUEST_RAID_HAS: u32 = 8936;
    pub const REQUEST_GROUP_HAS: u32 = 8937;
    pub const REQS_TWO_MIN: u32 = 8945;
    pub const YOU_REPLAY_TIMER: u32 = 8946;
    pub const PLAYER_REPLAY_TIMER: u32 = 8947;
    pub const PLAYER_NOW_LEADER: u32 = 8948;
    pub const HAS_ENDED: u32 = 8951;
    pub const YOU_ALREADY_LEADER: u32 = 8952;
    pub const YOU_REMOVED: u32 = 8956;
    pub const TASK_LOCKED: u32 = 8961;
    pub const NOT_ALLOWING_PLAYERS: u32 = 8962;
    pub const PLAYER_NOT_ONLINE: u32 = 8963;
    pub const PLAYER_ALREADY_MEMBER: u32 = 8964;
    pub const PLAYER_ALREADY_ASSIGNED: u32 = 8965;
    pub const PLAYER_INVITED: u32 = 8966;
    pub const PLAYER_INVITED_OTHER: u32 = 8967;
    pub const CANT_ADD_MAX_PLAYERS: u32 = 8968;
    pub const CANT_ADD_LVL_SPREAD: u32 = 8969;
    pub const CANT_ADD_PLAYER_REPLAY_TIMER: u32 = 8979;

    pub const LVL_TOO_LOW: &str =
        "You can not be assigned this shared task because your party's minimum level is too low.";
    pub const LVL_TOO_HIGH: &str =
        "You can not be assigned this shared task because your party's maximum level is too high.";
    pub const CANT_ADD_MAX_LEVEL: &str = "You can not add this player because their level exceeds the maximum level limit for this shared task.";
    pub const CANT_ADD_MIN_LEVEL: &str = "You can not add this player because their level is below the minimum required level for this shared task.";
    pub const YOU_REQUEST_TIMER: &str = "You may not request this shared task because you must wait {}d:{}h:{}m before you can request another task of this type.";
    pub const PLAYER_REQUEST_TIMER: &str = "You may not request this shared task because {} must wait {}d:{}h:{}m before they can request another task of this type.";
    pub const CANT_ADD_PLAYER_REQUEST_TIMER: &str = "You may not add {} because they must wait {}d:{}h:{}m before they can request another task of this type.";
    pub const RECEIVED_REPLAY_TIMER: &str =
        "You have received a replay timer for '{}': {}d:{}h:{}m remaining.";
}

/// `ActivityState` as world uses it: hidden or completed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActState {
    Hidden,
    Completed,
}

/// `SharedTaskActivityStateEntry`
#[derive(Clone, Debug)]
pub struct ActivityEntry {
    pub activity_id: u32,
    pub done_count: u32,
    pub max_done_count: u32,
    pub updated_time: i64,
    pub completed_time: i64,
    pub req_activity_id: i32,
    pub step: i32,
    pub optional: bool,
    pub state: ActState,
}

/// `SharedTaskMember`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Member {
    pub character_id: u32,
    pub name: String,
    pub is_leader: bool,
}

/// `SharedTask`
#[derive(Debug)]
pub struct SharedTask {
    pub id: i64,
    pub task_id: i32,
    pub accepted_time: i64,
    pub expire_time: i64,
    pub completion_time: i64,
    pub is_locked: bool,
    pub task: Tasks,
    pub state: Vec<ActivityEntry>,
    pub members: Vec<Member>,
    /// past and present members for the replay timers
    pub member_history: Vec<u32>,
    pub dynamic_zone_ids: Vec<u32>,
    pub terminate_timer: Timer,
}

impl SharedTask {
    fn leader(&self) -> Option<&Member> {
        self.members.iter().find(|m| m.is_leader)
    }

    fn member_by_id(&self, id: u32) -> Option<&Member> {
        self.members.iter().find(|m| m.character_id == id)
    }

    fn member_by_name(&self, name: &str) -> Option<&Member> {
        self.members
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(name))
    }

    fn add_history(&mut self, id: u32) {
        if !self.member_history.contains(&id) {
            self.member_history.push(id);
        }
    }

    fn is_expired(&self) -> bool {
        self.expire_time > 0 && self.expire_time < unix_now()
    }
}

/// An invitation to a shared task that is waiting for an answer
#[derive(Clone, Copy, Debug)]
struct Invitation {
    shared_task_id: i64,
    character_id: u32,
}

#[derive(Debug)]
pub struct SharedTasks {
    pub tasks: Vec<SharedTask>,
    task_data: Vec<Tasks>,
    activity_data: Vec<TaskActivities>,
    invitations: Vec<Invitation>,
    process_timer: Timer,
    /// The last load failed: what is held is not what the tables hold, and the load is tried again
    /// at the next `shared_tasks_process`.
    pub unread: bool,
}

impl Default for SharedTasks {
    fn default() -> Self {
        Self {
            tasks: vec![],
            task_data: vec![],
            activity_data: vec![],
            invitations: vec![],
            process_timer: Timer::new(6000),
            unread: false,
        }
    }
}

impl SharedTasks {
    /// a player has one outstanding invitation: a new one replaces the old
    fn queue_invitation(&mut self, shared_task_id: i64, character_id: u32) {
        self.invitations.retain(|i| i.character_id != character_id);
        self.invitations.push(Invitation {
            shared_task_id,
            character_id,
        });
    }

    /// SharedTaskManager::RemoveActiveInvitationByCharacterID: a player who left a zone without
    /// answering is no longer invited (and can be invited again)
    pub fn remove_invitation(&mut self, character_id: u32) {
        self.invitations.retain(|i| i.character_id != character_id);
    }

    /// the invitations of a task that is gone
    fn drop_invitations_of_task(&mut self, shared_task_id: i64) {
        self.invitations
            .retain(|i| i.shared_task_id != shared_task_id);
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn name_of(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).to_string()
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn put(p: &mut [u8], at: usize, v: u32) {
    p[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_name(p: &mut [u8], at: usize, name: &str) {
    let b = name.as_bytes();
    let n = b.len().min(63);
    p[at..at + n].copy_from_slice(&b[..n]);
}

/// `Tasks::GetActiveElements`: (is the task complete, the active activity indexes)
fn active_elements(state: &[ActivityEntry]) -> (bool, Vec<usize>) {
    let n = state.len();
    let mut complete = true;
    let mut completed = vec![true; n];
    let mut sequence_mode = true;
    let mut current_step = i32::MAX;
    for (i, e) in state.iter().enumerate() {
        if e.state != ActState::Completed {
            completed[i] = false;
            if !e.optional {
                current_step = current_step.min(e.step);
                complete = false;
            }
        }
        if e.step != 0 {
            sequence_mode = false;
        }
    }
    let mut active = vec![];
    let mut added_sequence = false;
    for (i, e) in state.iter().enumerate() {
        if e.state == ActState::Completed {
            continue;
        }
        let has_req = e.req_activity_id >= 0 && (e.req_activity_id as usize) < n;
        if (has_req && completed[e.req_activity_id as usize])
            || (!has_req && !sequence_mode && e.step <= current_step)
            || (!has_req && sequence_mode && !added_sequence)
        {
            active.push(i);
            if !has_req && sequence_mode {
                added_sequence = !e.optional;
            }
        }
    }
    (complete, active)
}

fn timer_text(template: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        out.push_str(it.next().copied().unwrap_or(""));
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

fn dhm(seconds: i64) -> [String; 3] {
    [
        (seconds / 86400).to_string(),
        ((seconds / 3600) % 24).to_string(),
        ((seconds / 60) % 60).to_string(),
    ]
}

impl World {
    // ---------------------------------------------------------------- messaging

    /// `ClientList::SendCharacterMessage`
    fn st_message(&self, character_id: u32, chat: u32, msg: &str) {
        let Some(cle) = self
            .find_cle_by_character_id(character_id)
            .and_then(|c| self.cle(c))
        else {
            return;
        };
        let Some(server) = cle.server else { return };
        // CZMessage_Struct (packed): u8 update_type, i32 identifier, u32 type, message[512], client_name[64]
        let mut p = vec![0u8; 1 + 4 + 4 + 512 + 64];
        p[0] = 5; // CZUpdateType_ClientName
        put(&mut p, 5, chat);
        let m = msg.as_bytes();
        let n = m.len().min(511);
        p[9..9 + n].copy_from_slice(&m[..n]);
        let name = &cle.name;
        let n = name.len().min(63);
        p[521..521 + n].copy_from_slice(&name[..n]);
        self.zone_send(server, ops::CZMessage, &p);
    }

    /// `ClientList::SendCharacterMessageID`
    fn st_message_id(&self, character_id: u32, chat: u32, string_id: u32, args: &[&str]) {
        let Some(cle) = self
            .find_cle_by_character_id(character_id)
            .and_then(|c| self.cle(c))
        else {
            return;
        };
        let Some(server) = cle.server else { return };
        let mut argbuf = vec![];
        for a in args {
            argbuf.extend(a.as_bytes());
            argbuf.push(0);
        }
        // CZClientMessageString_Struct (packed): string_id, u16 chat_type, client_name[64], args_size, args
        let mut p = vec![0u8; 74 + argbuf.len().max(1)];
        put(&mut p, 0, string_id);
        p[4..6].copy_from_slice(&(chat as u16).to_le_bytes());
        let name = &cle.name;
        let n = name.len().min(63);
        p[6..6 + n].copy_from_slice(&name[..n]);
        put(&mut p, 70, argbuf.len() as u32);
        p[74..74 + argbuf.len()].copy_from_slice(&argbuf);
        self.zone_send(server, ops::CZClientMessageString, &p);
    }

    fn st_send(&self, character_id: u32, op: u16, data: &[u8]) {
        if let Some(server) = self
            .find_cle_by_character_id(character_id)
            .and_then(|c| self.cle(c))
            .and_then(|c| c.server)
        {
            self.zone_send(server, op, data);
        }
    }

    fn st_leader_message_id(&self, t: &SharedTask, chat: u32, id: u32, args: &[&str]) {
        if let Some(l) = t.leader() {
            self.st_message_id(l.character_id, chat, id, args);
        }
    }

    fn st_leader_message(&self, t: &SharedTask, chat: u32, msg: &str) {
        if let Some(l) = t.leader() {
            self.st_message(l.character_id, chat, msg);
        }
    }

    fn st_members_message_id(&self, t: &SharedTask, chat: u32, id: u32, args: &[&str]) {
        for m in &t.members {
            self.st_message_id(m.character_id, chat, id, args);
        }
    }

    fn st_accept_new(&self, character_id: u32, task_id: u32, npc: u32, accept_time: i64) {
        let mut p = vec![0u8; 16];
        put(&mut p, 0, character_id);
        put(&mut p, 4, task_id);
        put(&mut p, 8, npc);
        put(&mut p, 12, accept_time as u32);
        self.st_send(character_id, ops::SharedTaskAcceptNewTask, &p);
    }

    fn st_send_quit(&self, character_id: u32, task_id: u32, remove_from_db: bool) {
        let mut p = vec![0u8; 12];
        put(&mut p, 0, character_id);
        put(&mut p, 4, task_id);
        p[8] = u8::from(remove_from_db);
        self.st_send(character_id, ops::SharedTaskQuit, &p);
    }

    fn st_send_failed(&self, character_id: u32, task_id: u32) {
        let mut p = vec![0u8; 8];
        put(&mut p, 0, character_id);
        put(&mut p, 4, task_id);
        self.st_send(character_id, ops::SharedTaskFailed, &p);
    }

    /// cereal `BinaryOutputArchive` of a `vector<SharedTaskMember>`
    fn st_serialize_members(members: &[Member]) -> Vec<u8> {
        let mut b = (members.len() as u64).to_le_bytes().to_vec();
        for m in members {
            b.extend(m.character_id.to_le_bytes());
            b.extend((m.name.len() as u64).to_le_bytes());
            b.extend(m.name.as_bytes());
            b.push(u8::from(m.is_leader));
        }
        b
    }

    fn st_send_member_list(&self, character_id: u32, members: &[Member]) {
        let ser = Self::st_serialize_members(members);
        let mut p = vec![0u8; 8];
        put(&mut p, 0, character_id);
        put(&mut p, 4, ser.len() as u32);
        p.extend(ser);
        self.st_send(character_id, ops::SharedTaskMemberlist, &p);
    }

    fn st_member_list_to_all(&self, t: &SharedTask) {
        for m in &t.members {
            self.st_send_member_list(m.character_id, &t.members);
        }
    }

    fn st_member_change(&self, to: u32, shared_task_id: i64, name: &str, removed: bool) {
        let mut p = vec![0u8; 76];
        put(&mut p, 0, to);
        put(&mut p, 4, shared_task_id as u32);
        p[8] = u8::from(removed);
        put_name(&mut p, 9, name);
        self.st_send(to, ops::SharedTaskMemberChange, &p);
    }

    fn st_member_change_to_all(&self, t: &SharedTask, name: &str, removed: bool) {
        for m in &t.members {
            self.st_member_change(m.character_id, t.id, name, removed);
        }
    }

    // ---------------------------------------------------------------- state

    /// `SharedTaskManager::LoadTaskData` and `LoadSharedTaskState`.
    ///
    /// Fixed vs C++: a read that fails is not taken for an empty table. A shared task read without
    /// its members is deleted by the next `shared_tasks_process`, and one read without its activity
    /// state counts as complete; so when one of the six reads fails nothing is taken over (what was
    /// held before stays) and the load is tried again at the next process tick.
    pub async fn shared_tasks_load(&mut self) {
        self.shared_tasks.unread = !self.shared_tasks_try_load().await;
        if self.shared_tasks.unread {
            eq_log::error!(
                "[tasks] The shared tasks could not be loaded; trying again at the next process tick"
            );
        }
    }

    /// False: a read failed and nothing was changed.
    async fn shared_tasks_try_load(&mut self) -> bool {
        let Some(task_data) = self.db.get_where_checked::<Tasks>("enabled = 1").await else {
            return false;
        };
        let Some(activity_data) = self.db.get_where_checked::<TaskActivities>("TRUE").await else {
            return false;
        };
        eq_log::info!(
            "[tasks] Loaded tasks [{}] activities [{}]",
            task_data.len(),
            activity_data.len()
        );
        let t = |n: &str| self.db.t(n);
        let mut by_id: HashMap<i64, Vec<ActivityEntry>> = HashMap::new();
        let mut act_rows = vec![];
        let Some(rows) = self
            .db
            .rows_checked(&format!(
                "SELECT shared_task_id, activity_id, done_count, UNIX_TIMESTAMP(updated_time), UNIX_TIMESTAMP(completed_time) FROM {}",
                t("shared_task_activity_state")
            ))
            .await
        else {
            return false;
        };
        for r in rows {
            let c = Cells(&r);
            act_rows.push((
                c.i64(0, 0),
                c.u32(1, 0),
                c.u32(2, 0),
                c.i64(3, 0),
                c.i64(4, 0),
            ));
        }
        let mut members: HashMap<i64, Vec<Member>> = HashMap::new();
        let Some(rows) = self
            .db
            .rows_checked(&format!(
                "SELECT m.shared_task_id, m.character_id, m.is_leader, COALESCE(c.name, '') \
                 FROM {} m LEFT JOIN {} c ON c.id = m.character_id",
                t("shared_task_members"),
                t("character_data")
            ))
            .await
        else {
            return false;
        };
        for r in rows {
            let c = Cells(&r);
            members.entry(c.i64(0, 0)).or_default().push(Member {
                character_id: c.u32(1, 0),
                is_leader: c.u32(2, 0) != 0,
                name: name_of(c.raw(3).unwrap_or_default()),
            });
        }
        let mut dzs: HashMap<i64, Vec<u32>> = HashMap::new();
        let Some(rows) = self
            .db
            .rows_checked(&format!(
                "SELECT shared_task_id, dynamic_zone_id FROM {}",
                t("shared_task_dynamic_zones")
            ))
            .await
        else {
            return false;
        };
        for r in rows {
            let c = Cells(&r);
            dzs.entry(c.i64(0, 0)).or_default().push(c.u32(1, 0));
        }
        let mut tasks = vec![];
        let Some(rows) = self
            .db
            .rows_checked(&format!(
                "SELECT id, task_id, UNIX_TIMESTAMP(accepted_time), UNIX_TIMESTAMP(expire_time), UNIX_TIMESTAMP(completion_time), is_locked FROM {}",
                t("shared_tasks")
            ))
            .await
        else {
            return false;
        };
        for r in rows {
            let c = Cells(&r);
            let (id, task_id) = (c.i64(0, 0), c.u32(1, 0));
            let Some(task) = task_data
                .iter()
                .find(|t| t.id == task_id && t.r#type == TASK_TYPE_SHARED)
                .cloned()
            else {
                continue;
            };
            let mut state = vec![];
            for (sid, aid, done, updated, completed) in &act_rows {
                if *sid != id {
                    continue;
                }
                let Some(a) = activity_data
                    .iter()
                    .find(|a| a.taskid == task_id && a.activityid == *aid)
                else {
                    continue;
                };
                state.push(ActivityEntry {
                    activity_id: *aid,
                    done_count: *done,
                    max_done_count: a.goalcount as u32,
                    updated_time: *updated,
                    completed_time: *completed,
                    req_activity_id: a.req_activity_id,
                    step: a.step,
                    optional: a.optional != 0,
                    state: if *completed > 0 {
                        ActState::Completed
                    } else {
                        ActState::Hidden
                    },
                });
            }
            let members = members.remove(&id).unwrap_or_default();
            let mut st = SharedTask {
                id,
                task_id: task_id as i32,
                accepted_time: c.i64(2, 0),
                expire_time: c.i64(3, 0),
                completion_time: c.i64(4, 0),
                is_locked: c.u32(5, 0) != 0,
                task,
                state,
                members,
                member_history: vec![],
                dynamic_zone_ids: dzs.remove(&id).unwrap_or_default(),
                terminate_timer: Timer::disabled(0),
            };
            for m in st.members.clone() {
                st.add_history(m.character_id);
            }
            tasks.push(st);
        }
        by_id.clear();
        eq_log::info!("[tasks] Loaded [{}] shared tasks", tasks.len());
        let rate = self
            .rules
            .i("TaskSystem:SharedTasksWorldProcessRate")
            .max(1) as u32;
        self.shared_tasks = SharedTasks {
            tasks,
            task_data,
            activity_data,
            invitations: vec![],
            process_timer: Timer::new(rate),
            unread: false,
        };
        true
    }

    fn st_find(&self, shared_task_id: i64) -> Option<usize> {
        self.shared_tasks
            .tasks
            .iter()
            .position(|s| s.id == shared_task_id)
    }

    /// `FindSharedTaskByTaskIdAndCharacterId`
    fn st_find_by_character(&self, task_id: u32, character_id: u32) -> Option<usize> {
        self.shared_tasks.tasks.iter().position(|s| {
            s.task.id == task_id && s.members.iter().any(|m| m.character_id == character_id)
        })
    }

    /// `SharedTaskManager::DeleteSharedTask`
    async fn st_delete(&mut self, shared_task_id: i64) {
        self.shared_tasks.tasks.retain(|s| s.id != shared_task_id);
        self.shared_tasks.drop_invitations_of_task(shared_task_id);
        for table in [
            "shared_tasks",
            "shared_task_members",
            "shared_task_activity_state",
            "shared_task_dynamic_zones",
        ] {
            let col = if table == "shared_tasks" {
                "id"
            } else {
                "shared_task_id"
            };
            self.db
                .exec(&format!(
                    "DELETE FROM {} WHERE {col} = {shared_task_id}",
                    self.db.t(table)
                ))
                .await;
        }
    }

    /// Guard: the rows are replaced in one transaction: a failed insert keeps the stored ones.
    async fn st_save_members(&self, t: &SharedTask) {
        let table = self.db.t("shared_task_members");
        let mut sql = vec![format!(
            "DELETE FROM {table} WHERE shared_task_id = {}",
            t.id
        )];
        if !t.members.is_empty() {
            let rows: Vec<String> = t
                .members
                .iter()
                .map(|m| format!("({}, {}, {})", t.id, m.character_id, u8::from(m.is_leader)))
                .collect();
            sql.push(format!(
                "INSERT INTO {table} (shared_task_id, character_id, is_leader) VALUES {}",
                rows.join(", ")
            ));
        }
        self.db.all_or_nothing(&sql).await;
    }

    async fn st_save_activity_state(&self, t: &SharedTask) {
        let table = self.db.t("shared_task_activity_state");
        let mut sql = vec![format!(
            "DELETE FROM {table} WHERE shared_task_id = {}",
            t.id
        )];
        if !t.state.is_empty() {
            let rows: Vec<String> = t
                .state
                .iter()
                .map(|a| {
                    format!(
                        "({}, {}, {}, FROM_UNIXTIME(NULLIF({}, 0)), FROM_UNIXTIME(NULLIF({}, 0)))",
                        t.id, a.activity_id, a.done_count, a.updated_time, a.completed_time
                    )
                })
                .collect();
            sql.push(format!(
                "INSERT INTO {table} (shared_task_id, activity_id, done_count, updated_time, completed_time) VALUES {}",
                rows.join(", ")
            ));
        }
        self.db.all_or_nothing(&sql).await;
    }

    // ---------------------------------------------------------------- requests

    /// `SharedTask::GetRequestCharacters`: the requester's group, else raid, else the requester alone
    async fn st_request_characters(&self, requested: u32) -> (u32, Vec<(Member, u32)>) {
        let t = |n: &str| self.db.t(n);
        let queries = [
            (
                1,
                format!(
                    "SELECT id, name, level FROM {} WHERE id IN (SELECT character_id FROM {} WHERE group_id = (SELECT group_id FROM {} WHERE character_id = {requested}))",
                    t("character_data"),
                    t("group_id"),
                    t("group_id")
                ),
            ),
            (
                2,
                format!(
                    "SELECT id, name, level FROM {} WHERE id IN (SELECT charid FROM {} WHERE raidid = (SELECT raidid FROM {} WHERE charid = {requested}))",
                    t("character_data"),
                    t("raid_members"),
                    t("raid_members")
                ),
            ),
            (
                0,
                format!(
                    "SELECT id, name, level FROM {} WHERE id = {requested} LIMIT 1",
                    t("character_data")
                ),
            ),
        ];
        for (group_type, sql) in queries {
            let rows = self.db.rows(&sql).await;
            if rows.is_empty() {
                continue;
            }
            let members = rows
                .iter()
                .map(|r| {
                    let c = Cells(r);
                    (
                        Member {
                            character_id: c.u32(0, 0),
                            name: name_of(c.raw(1).unwrap_or_default()),
                            is_leader: c.u32(0, 0) == requested,
                        },
                        c.u32(2, 0),
                    )
                })
                .collect();
            return (group_type, members);
        }
        (0, vec![])
    }

    /// `CanRequestSharedTask`
    async fn st_can_request(
        &mut self,
        task: &Tasks,
        leader: u32,
        group_type: u32,
        members: &[(Member, u32)],
    ) -> bool {
        // anybody in a shared task already
        let mut have = false;
        for t in &self.shared_tasks.tasks {
            for m in &t.members {
                if members
                    .iter()
                    .any(|(r, _)| r.character_id == m.character_id)
                {
                    have = true;
                    if m.character_id == leader {
                        self.st_message_id(leader, RED, task_str::REQUEST_HAVE, &[]);
                    } else if group_type == 1 {
                        self.st_message_id(leader, RED, task_str::REQUEST_GROUP_HAS, &[&m.name]);
                    } else {
                        self.st_message_id(leader, RED, task_str::REQUEST_RAID_HAS, &[&m.name]);
                    }
                }
            }
        }
        if have {
            return false;
        }
        let lowest = members.iter().map(|(_, l)| *l).min().unwrap_or(0);
        let highest = members.iter().map(|(_, l)| *l).max().unwrap_or(0);
        if task.min_level > 0 && lowest < u32::from(task.min_level) {
            self.st_message(leader, RED, task_str::LVL_TOO_LOW);
            return false;
        }
        if task.max_level > 0 && highest > u32::from(task.max_level) {
            self.st_message(leader, RED, task_str::LVL_TOO_HIGH);
            return false;
        }
        // a GM bypasses the minimum player count
        let is_gm = self
            .find_cle_by_character_id(leader)
            .and_then(|c| self.cle(c))
            .is_some_and(|c| c.gm != 0);
        if !is_gm && task.min_players > 0 && (members.len() as u32) < task.min_players {
            self.st_message_id(leader, RED, task_str::MIN_PLAYERS, &[]);
            return false;
        }
        if is_gm {
            self.st_message(
                leader,
                WHITE,
                "Your GM flag allows you to bypass shared task minimum player requirements.",
            );
        }
        if task.max_players > 0 && members.len() as u32 > task.max_players {
            self.st_message_id(leader, RED, task_str::MAX_PLAYERS, &[]);
            return false;
        }
        if task.level_spread > 0 && highest - lowest > task.level_spread {
            self.st_message_id(leader, RED, task_str::LVL_SPREAD_HIGH, &[]);
            return false;
        }
        // replay or request timers
        let ids: Vec<String> = members
            .iter()
            .map(|(m, _)| m.character_id.to_string())
            .collect();
        if let Some((cid, ttype, expire)) = self.st_first_timer(&ids.join(","), task).await {
            let seconds = expire - unix_now();
            let [d, h, m] = dhm(seconds);
            if cid == leader {
                if ttype == TIMER_REPLAY {
                    self.st_message_id(leader, RED, task_str::YOU_REPLAY_TIMER, &[&d, &h, &m]);
                } else {
                    let text = timer_text(task_str::YOU_REQUEST_TIMER, &[&d, &h, &m]);
                    self.st_message(leader, RED, &text);
                }
            } else if let Some((who, _)) = members.iter().find(|(m, _)| m.character_id == cid) {
                if ttype == TIMER_REPLAY {
                    self.st_message_id(
                        leader,
                        RED,
                        task_str::PLAYER_REPLAY_TIMER,
                        &[&who.name, &d, &h, &m],
                    );
                } else {
                    let text = timer_text(task_str::PLAYER_REQUEST_TIMER, &[&who.name, &d, &h, &m]);
                    self.st_message(leader, RED, &text);
                }
            }
            return false;
        }
        true
    }

    /// `GetCharacterTimers` (the first by type)
    async fn st_first_timer(&self, ids: &str, task: &Tasks) -> Option<(u32, i32, i64)> {
        let rows = self
            .db
            .rows(&format!(
                "SELECT character_id, timer_type, UNIX_TIMESTAMP(NOW()), UNIX_TIMESTAMP(expire_time) FROM {} WHERE character_id IN ({ids}) \
                 AND (task_id = {} OR (timer_group > 0 AND timer_type = {TIMER_REPLAY} AND timer_group = {}) \
                 OR (timer_group > 0 AND timer_type = {TIMER_REQUEST} AND timer_group = {})) \
                 AND expire_time > NOW() ORDER BY timer_type ASC LIMIT 1",
                self.db.t("character_task_timers"),
                task.id,
                task.replay_timer_group,
                task.request_timer_group
            ))
            .await;
        rows.first().map(|r| {
            let c = Cells(r);
            (c.u32(0, 0), c.i64(1, 0) as i32, c.i64(3, 0))
        })
    }

    /// `AttemptSharedTaskCreation`
    pub async fn shared_task_request(&mut self, task_id: u32, requested: u32, npc: u32) {
        let Some(task) = self
            .shared_tasks
            .task_data
            .iter()
            .find(|t| t.id == task_id && t.r#type == TASK_TYPE_SHARED)
            .cloned()
        else {
            return;
        };
        let (group_type, members) = self.st_request_characters(requested).await;
        if !self
            .st_can_request(&task, requested, group_type, &members)
            .await
        {
            return;
        }
        let now = unix_now();
        let expire = if task.duration > 0 {
            now + i64::from(task.duration)
        } else {
            0
        };
        let (_, new_id) = self
            .db
            .insert(&format!(
                "INSERT INTO {} (task_id, accepted_time, expire_time, completion_time, is_locked) VALUES ({task_id}, FROM_UNIXTIME(NULLIF({now}, 0)), FROM_UNIXTIME(NULLIF({expire}, 0)), NULL, 0)",
                self.db.t("shared_tasks")
            ))
            .await;
        let id = new_id as i64;
        let activities: Vec<TaskActivities> = self
            .shared_tasks
            .activity_data
            .iter()
            .filter(|a| a.taskid == task_id)
            .cloned()
            .collect();
        let mut st = SharedTask {
            id,
            task_id: task_id as i32,
            accepted_time: now,
            expire_time: expire,
            completion_time: 0,
            is_locked: false,
            task: task.clone(),
            state: activities
                .iter()
                .map(|a| ActivityEntry {
                    activity_id: a.activityid,
                    done_count: 0,
                    max_done_count: a.goalcount as u32,
                    updated_time: 0,
                    completed_time: 0,
                    req_activity_id: a.req_activity_id,
                    step: a.step,
                    optional: a.optional != 0,
                    state: ActState::Hidden,
                })
                .collect(),
            members: members.iter().map(|(m, _)| m.clone()).collect(),
            member_history: vec![],
            dynamic_zone_ids: vec![],
            terminate_timer: Timer::disabled(0),
        };
        let mut timers = vec![];
        for (m, _) in &members {
            st.add_history(m.character_id);
            if task.request_timer_seconds > 0 {
                timers.push(format!(
                    "({}, {task_id}, {TIMER_REQUEST}, {}, FROM_UNIXTIME(NULLIF({}, 0)))",
                    m.character_id,
                    task.request_timer_group,
                    now + i64::from(task.request_timer_seconds)
                ));
            }
        }
        self.st_save_members(&st).await;
        if !timers.is_empty() {
            self.db
                .exec(&format!(
                    "INSERT INTO {} (character_id, task_id, timer_type, timer_group, expire_time) VALUES {}",
                    self.db.t("character_task_timers"),
                    timers.join(", ")
                ))
                .await;
        }
        self.st_save_activity_state(&st).await;
        // only the requester gets the NPC context back (it triggers the task accept event)
        for m in &st.members {
            let ctx = if m.character_id == requested { npc } else { 0 };
            self.st_accept_new(m.character_id, task_id, ctx, now);
        }
        self.st_member_list_to_all(&st);
        let n = st.members.len();
        self.shared_tasks.tasks.push(st);
        let idx = self.shared_tasks.tasks.len() - 1;
        self.st_handle_completed_activities(idx).await;
        self.st_load_dz_template(id).await;
        eq_log::info!(
            "[tasks] shared_task_id [{id}] created successfully | task_id [{task_id}] member_count [{n}] current tasks in state [{}]",
            self.shared_tasks.tasks.len()
        );
    }

    // ---------------------------------------------------------------- dynamic zones

    /// `SharedTaskManager::CreateDynamicZone`: every member of the task is a member of the new dynamic zone.
    async fn st_create_dz(&mut self, shared_task_id: i64, mut dz: crate::dz_mgr::DzRequest) {
        let Some(idx) = self.st_find(shared_task_id) else {
            return;
        };
        let t = &self.shared_tasks.tasks[idx];
        let members: Vec<u32> = t.members.iter().map(|m| m.character_id).collect();
        if let Some(l) = t.leader() {
            dz.leader_id = l.character_id;
        }
        let dz_id = self.dz_create(&dz, &members).await;
        if dz_id == 0 {
            return;
        }
        self.db
            .exec(&format!(
                "INSERT INTO {} (shared_task_id, dynamic_zone_id) VALUES ({shared_task_id}, {dz_id})",
                self.db.t("shared_task_dynamic_zones")
            ))
            .await;
        if let Some(idx) = self.st_find(shared_task_id) {
            self.shared_tasks.tasks[idx].dynamic_zone_ids.push(dz_id);
        }
    }

    /// `SharedTaskManager::LoadDynamicZoneTemplate`
    async fn st_load_dz_template(&mut self, shared_task_id: i64) {
        let Some(idx) = self.st_find(shared_task_id) else {
            return;
        };
        let task = self.shared_tasks.tasks[idx].task.clone();
        if task.dz_template_id == 0 {
            return;
        }
        let Some(tpl) = self
            .db
            .get_where::<DynamicZoneTemplates>(&format!("id = {}", task.dz_template_id))
            .await
            .into_iter()
            .next()
        else {
            return;
        };
        let loc = |zone_id: i32, x, y, z, heading| crate::dz_mgr::DzLoc {
            zone_id: zone_id as u32,
            x,
            y,
            z,
            heading,
        };
        let mut dz = crate::dz_mgr::DzRequest {
            kind: crate::dz_mgr::DZ_TYPE_MISSION,
            zone_id: tpl.zone_id as u32,
            version: tpl.zone_version as u32,
            name: tpl.name.clone(),
            min_players: task.min_players,
            max_players: task.max_players,
            duration: tpl.duration_seconds as u32,
            switch_id: tpl.dz_switch_id,
            compass: loc(
                tpl.compass_zone_id,
                tpl.compass_x,
                tpl.compass_y,
                tpl.compass_z,
                0.0,
            ),
            safe_return: loc(
                tpl.return_zone_id,
                tpl.return_x,
                tpl.return_y,
                tpl.return_z,
                tpl.return_h,
            ),
            zone_in: loc(
                0,
                tpl.zone_in_x,
                tpl.zone_in_y,
                tpl.zone_in_z,
                tpl.zone_in_h,
            ),
            has_zone_in: tpl.override_zone_in != 0,
            ..Default::default()
        };
        if task.duration > dz.duration {
            dz.duration = task.duration;
        }
        self.st_create_dz(shared_task_id, dz).await;
    }

    /// `RemoveAllMembersFromDynamicZones`
    async fn st_dz_remove_all(&mut self, idx: usize) {
        for dz_id in self.shared_tasks.tasks[idx].dynamic_zone_ids.clone() {
            self.dz_remove_all_members(dz_id).await;
        }
    }

    // ---------------------------------------------------------------- activity and completion

    /// `HandleCompletedActivities`: lock at the lock activity; true when the task is complete
    async fn st_handle_completed_activities(&mut self, idx: usize) -> bool {
        let t = &self.shared_tasks.tasks[idx];
        let (complete, active) = active_elements(&t.state);
        let lock_id = t.task.lock_activity_id;
        let lock = !complete
            && active
                .iter()
                .any(|&i| t.state[i].activity_id as i32 == lock_id);
        if lock {
            self.st_lock(idx, true).await;
        }
        complete
    }

    /// `LockTask`
    async fn st_lock(&mut self, idx: usize, lock: bool) {
        if self.shared_tasks.tasks[idx].is_locked == lock {
            return;
        }
        let id = self.shared_tasks.tasks[idx].id;
        self.shared_tasks.tasks[idx].is_locked = lock;
        self.db
            .exec(&format!(
                "UPDATE {} SET is_locked = {} WHERE id = {id}",
                self.db.t("shared_tasks"),
                u8::from(lock)
            ))
            .await;
        if lock {
            let t = &self.shared_tasks.tasks[idx];
            self.st_leader_message_id(t, YELLOW, task_str::TASK_LOCKED, &[]);
        }
    }

    /// `HandleCompletedTask`
    async fn st_handle_completed_task(&mut self, idx: usize) {
        if self.shared_tasks.tasks[idx].completion_time > 0 {
            return;
        }
        let now = unix_now();
        {
            let t = &mut self.shared_tasks.tasks[idx];
            t.completion_time = now;
            t.is_locked = true;
        }
        let t = &self.shared_tasks.tasks[idx];
        self.db
            .exec(&format!(
                "UPDATE {} SET completion_time = FROM_UNIXTIME(NULLIF({now}, 0)), is_locked = 1 WHERE id = {}",
                self.db.t("shared_tasks"),
                t.id
            ))
            .await;
        self.st_record_completion(idx).await;
        self.st_add_replay_timers(idx).await;
    }

    /// `RecordSharedTaskCompletion`
    async fn st_record_completion(&self, idx: usize) {
        let t = &self.shared_tasks.tasks[idx];
        let tb = |n: &str| self.db.t(n);
        // one transaction: the record is whole or not there
        let mut sql = vec![format!(
            "INSERT INTO {} (id, task_id, accepted_time, expire_time, completion_time, is_locked) VALUES ({}, {}, FROM_UNIXTIME(NULLIF({}, 0)), FROM_UNIXTIME(NULLIF({}, 0)), FROM_UNIXTIME(NULLIF({}, 0)), {})",
            tb("completed_shared_tasks"),
            t.id,
            t.task_id,
            t.accepted_time,
            t.expire_time,
            t.completion_time,
            u8::from(t.is_locked)
        )];
        if !t.members.is_empty() {
            let rows: Vec<String> = t
                .members
                .iter()
                .map(|m| format!("({}, {}, {})", t.id, m.character_id, u8::from(m.is_leader)))
                .collect();
            sql.push(format!(
                "INSERT INTO {} (shared_task_id, character_id, is_leader) VALUES {}",
                tb("completed_shared_task_members"),
                rows.join(", ")
            ));
        }
        if !t.state.is_empty() {
            let rows: Vec<String> = t
                .state
                .iter()
                .map(|a| {
                    format!(
                        "({}, {}, {}, FROM_UNIXTIME(NULLIF({}, 0)), FROM_UNIXTIME(NULLIF({}, 0)))",
                        t.id, a.activity_id, a.done_count, a.updated_time, a.completed_time
                    )
                })
                .collect();
            sql.push(format!(
                "INSERT INTO {} (shared_task_id, activity_id, done_count, updated_time, completed_time) VALUES {}",
                tb("completed_shared_task_activity_state"),
                rows.join(", ")
            ));
        }
        self.db.all_or_nothing(&sql).await;
    }

    /// `AddReplayTimers`
    async fn st_add_replay_timers(&self, idx: usize) {
        let t = &self.shared_tasks.tasks[idx];
        let seconds = i64::from(t.task.replay_timer_seconds);
        if seconds <= 0 || t.member_history.is_empty() {
            return;
        }
        let expire = unix_now() + seconds;
        let [d, h, m] = dhm(seconds);
        let text = timer_text(
            task_str::RECEIVED_REPLAY_TIMER,
            &[&t.task.title, &d, &h, &m],
        );
        let mut rows = vec![];
        for &member in &t.member_history {
            rows.push(format!(
                "({member}, {}, {TIMER_REPLAY}, {}, FROM_UNIXTIME(NULLIF({expire}, 0)))",
                t.task.id, t.task.replay_timer_group
            ));
            self.st_message(member, YELLOW, &text);
        }
        let ids: Vec<String> = t.member_history.iter().map(u32::to_string).collect();
        let table = self.db.t("character_task_timers");
        // replay timers replace any existing timer
        self.db
            .exec(&format!(
                "DELETE FROM {table} WHERE (task_id = {} OR (timer_group > 0 AND timer_group = {})) AND timer_type = {TIMER_REPLAY} AND character_id IN ({})",
                t.task.id,
                t.task.replay_timer_group,
                ids.join(",")
            ))
            .await;
        self.db
            .exec(&format!(
                "INSERT INTO {table} (character_id, task_id, timer_type, timer_group, expire_time) VALUES {}",
                rows.join(", ")
            ))
            .await;
    }

    /// `SharedTaskActivityUpdate`
    pub async fn shared_task_activity_update(
        &mut self,
        source: u32,
        task_id: u32,
        activity_id: u32,
        done_count: u32,
        ignore_quest_update: bool,
    ) {
        let Some(idx) = self.st_find_by_character(task_id, source) else {
            return;
        };
        let now = unix_now();
        let mut propagate = false;
        {
            let t = &mut self.shared_tasks.tasks[idx];
            for a in t.state.iter_mut() {
                if a.activity_id != activity_id {
                    continue;
                }
                // out of bounds updates are discarded
                if a.done_count == a.max_done_count {
                    return;
                }
                if a.done_count < done_count {
                    a.done_count = done_count.min(a.max_done_count);
                    a.updated_time = now;
                    if a.done_count == a.max_done_count {
                        a.completed_time = now;
                        a.state = ActState::Completed;
                    }
                    propagate = true;
                    break;
                }
            }
        }
        if propagate {
            let t = &self.shared_tasks.tasks[idx];
            // what world holds, not what the zone asked for
            let sent_count = t
                .state
                .iter()
                .find(|a| a.activity_id == activity_id)
                .map_or(done_count, |a| a.done_count);
            self.st_save_activity_state(t).await;
            let t = &self.shared_tasks.tasks[idx];
            for m in &t.members {
                let mut p = vec![0u8; 20];
                put(&mut p, 0, m.character_id);
                put(&mut p, 4, task_id);
                put(&mut p, 8, activity_id);
                put(&mut p, 12, sent_count);
                p[16] = u8::from(ignore_quest_update);
                self.st_send(m.character_id, ops::SharedTaskUpdate, &p);
            }
        }
        if self.st_handle_completed_activities(idx).await {
            self.st_handle_completed_task(idx).await;
        }
    }

    // ---------------------------------------------------------------- members

    /// `RemovePlayerFromSharedTask` (the dynamic zone member removal is not ported)
    async fn st_remove_player(&mut self, idx: usize, character_id: u32) {
        let id = self.shared_tasks.tasks[idx].id;
        self.db
            .exec(&format!(
                "DELETE FROM {} WHERE shared_task_id = {id} AND character_id = {character_id}",
                self.db.t("shared_task_members")
            ))
            .await;
        self.shared_tasks.tasks[idx]
            .members
            .retain(|m| m.character_id != character_id);
        for dz_id in self.shared_tasks.tasks[idx].dynamic_zone_ids.clone() {
            self.dz_remove_member(dz_id, character_id).await;
        }
    }

    /// `RemoveMember`
    async fn st_remove_member(&mut self, idx: usize, member: Member, remove_from_db: bool) {
        self.st_remove_player(idx, member.character_id).await;
        let (task_id, title, id) = {
            let t = &self.shared_tasks.tasks[idx];
            (t.task_id as u32, t.task.title.clone(), t.id)
        };
        self.st_send_quit(member.character_id, task_id, remove_from_db);
        {
            let t = &self.shared_tasks.tasks[idx];
            self.st_member_change_to_all(t, &member.name, true);
        }
        self.st_message_id(
            member.character_id,
            YELLOW,
            task_str::PLAYER_REMOVED,
            &[&member.name, &title],
        );
        let _ = id;
        if member.is_leader {
            self.st_choose_new_leader(idx).await;
        }
        let t = &self.shared_tasks.tasks[idx];
        if (t.members.len() as u32) < t.task.min_players {
            self.st_members_message_id(t, RED, task_str::MIN_PLAYERS, &[]);
            self.st_start_terminate_timer(idx);
        }
    }

    fn st_start_terminate_timer(&mut self, idx: usize) {
        let ms = self
            .rules
            .i("TaskSystem:SharedTasksTerminateTimerMS")
            .max(1) as u32;
        self.shared_tasks.tasks[idx].terminate_timer.start(ms);
        let t = &self.shared_tasks.tasks[idx];
        self.st_members_message_id(t, RED, task_str::REQS_TWO_MIN, &[]);
    }

    /// `ChooseNewLeader`
    async fn st_choose_new_leader(&mut self, idx: usize) {
        let name = self.shared_tasks.tasks[idx]
            .members
            .iter()
            .find(|m| !m.is_leader)
            .map(|m| m.name.clone());
        if let Some(name) = name {
            self.st_make_leader(idx, &name).await;
        }
    }

    /// `MakeLeaderByPlayerName`
    async fn st_make_leader(&mut self, idx: usize, name: &str) {
        let Some(new_leader) = self.shared_tasks.tasks[idx].member_by_name(name).cloned() else {
            let t = &self.shared_tasks.tasks[idx];
            self.st_leader_message_id(t, RED, task_str::IS_NOT_MEMBER, &[name]);
            return;
        };
        for m in self.shared_tasks.tasks[idx].members.iter_mut() {
            m.is_leader = m.character_id == new_leader.character_id;
        }
        let t = &self.shared_tasks.tasks[idx];
        self.st_save_members(t).await;
        let t = &self.shared_tasks.tasks[idx];
        self.st_member_list_to_all(t);
        self.st_members_message_id(
            t,
            YELLOW,
            task_str::PLAYER_NOW_LEADER,
            &[&new_leader.name, &t.task.title],
        );
        for dz_id in self.shared_tasks.tasks[idx].dynamic_zone_ids.clone() {
            self.dz_set_new_leader(dz_id, new_leader.character_id).await;
        }
    }

    /// `CanAddPlayer`
    async fn st_can_add_player(
        &mut self,
        idx: usize,
        character_id: u32,
        player_name: &str,
        accepted: bool,
    ) -> bool {
        let mut allow = true;
        if self.shared_tasks.tasks[idx].is_locked {
            let t = &self.shared_tasks.tasks[idx];
            self.st_leader_message_id(t, RED, task_str::NOT_ALLOWING_PLAYERS, &[]);
            allow = false;
        }
        // the player must be online
        let Some((name, level)) = self
            .find_cle_by_character_id(character_id)
            .and_then(|c| self.cle(c))
            .filter(|c| c.server.is_some())
            .map(|c| (name_of(&c.name), u32::from(c.level)))
        else {
            let t = &self.shared_tasks.tasks[idx];
            self.st_leader_message_id(t, RED, task_str::PLAYER_NOT_ONLINE, &[player_name]);
            self.st_leader_message_id(t, RED, task_str::COULD_NOT_BE_INVITED, &[player_name]);
            return false;
        };
        let (shared_id, task) = {
            let t = &self.shared_tasks.tasks[idx];
            (t.id, t.task.clone())
        };
        // already in a shared task
        let other = self
            .shared_tasks
            .tasks
            .iter()
            .find(|s| s.members.iter().any(|m| m.character_id == character_id))
            .map(|s| s.id);
        if let Some(other) = other {
            let t = &self.shared_tasks.tasks[idx];
            if other == shared_id {
                self.st_leader_message_id(t, RED, task_str::PLAYER_ALREADY_MEMBER, &[&name]);
            } else {
                self.st_leader_message_id(t, RED, task_str::PLAYER_ALREADY_ASSIGNED, &[&name]);
            }
            allow = false;
        }
        // an outstanding invitation
        if let Some(inv) = self
            .shared_tasks
            .invitations
            .iter()
            .find(|i| i.character_id == character_id)
            .copied()
        {
            let t = &self.shared_tasks.tasks[idx];
            if inv.shared_task_id == shared_id {
                self.st_leader_message_id(t, RED, task_str::PLAYER_INVITED, &[&name]);
            } else {
                self.st_leader_message_id(t, RED, task_str::PLAYER_INVITED_OTHER, &[&name]);
            }
            allow = false;
        }
        // replay or request timer
        if let Some((_, ttype, expire)) =
            self.st_first_timer(&character_id.to_string(), &task).await
        {
            let [d, h, m] = dhm(expire - unix_now());
            let t = &self.shared_tasks.tasks[idx];
            if ttype == TIMER_REPLAY {
                self.st_leader_message_id(
                    t,
                    RED,
                    task_str::CANT_ADD_PLAYER_REPLAY_TIMER,
                    &[&name, &d, &h, &m],
                );
            } else {
                let text = timer_text(
                    task_str::CANT_ADD_PLAYER_REQUEST_TIMER,
                    &[&name, &d, &h, &m],
                );
                self.st_leader_message(t, RED, &text);
            }
            allow = false;
        }
        // the maximum number of players
        {
            let t = &self.shared_tasks.tasks[idx];
            if task.max_players > 0 && t.members.len() as u32 >= task.max_players {
                let max = task.max_players.to_string();
                self.st_leader_message_id(t, RED, task_str::CANT_ADD_MAX_PLAYERS, &[&max]);
                allow = false;
            }
        }
        // the level spread
        if task.level_spread > 0 {
            let ids: Vec<String> = self.shared_tasks.tasks[idx]
                .members
                .iter()
                .map(|m| m.character_id.to_string())
                .collect();
            let (mut low, mut high) = (level, level);
            if !ids.is_empty() {
                for r in self
                    .db
                    .rows(&format!(
                        "SELECT level FROM {} WHERE id IN ({})",
                        self.db.t("character_data"),
                        ids.join(",")
                    ))
                    .await
                {
                    let l = Cells(&r).u32(0, 0);
                    low = low.min(l);
                    high = high.max(l);
                }
            }
            if high - low > task.level_spread {
                let t = &self.shared_tasks.tasks[idx];
                let max = task.level_spread.to_string();
                self.st_leader_message_id(t, RED, task_str::CANT_ADD_LVL_SPREAD, &[&max]);
                allow = false;
            }
        }
        if task.min_level > 0 && level < u32::from(task.min_level) {
            let t = &self.shared_tasks.tasks[idx];
            self.st_leader_message(t, RED, task_str::CANT_ADD_MIN_LEVEL);
            allow = false;
        }
        if task.max_level > 0 && level > u32::from(task.max_level) {
            let t = &self.shared_tasks.tasks[idx];
            self.st_leader_message(t, RED, task_str::CANT_ADD_MAX_LEVEL);
            allow = false;
        }
        if !allow {
            let t = &self.shared_tasks.tasks[idx];
            if accepted {
                self.st_leader_message_id(t, RED, task_str::COULD_NOT_JOIN, &[&name]);
            } else {
                self.st_leader_message_id(t, RED, task_str::COULD_NOT_BE_INVITED, &[&name]);
            }
        }
        allow
    }

    /// `InvitePlayerByPlayerName`
    async fn st_invite(&mut self, idx: usize, player_name: &str) {
        let esc = eq_db_repos::escape(player_name);
        let character_id = self
            .db
            .rows(&format!(
                "SELECT id FROM {} WHERE `name` = '{esc}' LIMIT 1",
                self.db.t("character_data")
            ))
            .await
            .first()
            .map_or(0, |r| Cells(r).u32(0, 0));
        if !self
            .st_can_add_player(idx, character_id, player_name, false)
            .await
        {
            return;
        }
        let t = &self.shared_tasks.tasks[idx];
        let Some(leader) = t.leader().cloned() else {
            return;
        };
        // ServerSharedTaskInvitePlayer_Struct {requested_character_id, invite_shared_task_id, task_name[64], inviter_name[64]}
        let mut p = vec![0u8; 136];
        put(&mut p, 0, character_id);
        put(&mut p, 4, t.id as u32);
        put_name(&mut p, 8, &t.task.title);
        put_name(&mut p, 72, &leader.name);
        let online = self
            .find_cle_by_character_id(character_id)
            .and_then(|c| self.cle(c))
            .filter(|c| c.server.is_some())
            .map(|c| name_of(&c.name));
        if let Some(name) = online {
            self.st_leader_message_id(t, YELLOW, task_str::SEND_INVITE_TO, &[&name]);
            self.st_send(character_id, ops::SharedTaskInvitePlayer, &p);
        }
        let id = t.id;
        self.shared_tasks.queue_invitation(id, character_id);
    }

    /// `AddPlayerByCharacterIdAndName`
    async fn st_add_player(&mut self, idx: usize, character_id: u32, name: &str) {
        if self.shared_tasks.tasks[idx]
            .members
            .iter()
            .any(|m| m.character_id == character_id)
        {
            return;
        }
        if !self.st_can_add_player(idx, character_id, name, true).await {
            return;
        }
        let (task_id, shared_id, accepted, req_seconds, req_group, min_players) = {
            let t = &self.shared_tasks.tasks[idx];
            (
                t.task.id,
                t.id,
                t.accepted_time,
                i64::from(t.task.request_timer_seconds),
                t.task.request_timer_group,
                t.task.min_players,
            )
        };
        if req_seconds > 0 {
            let expire = accepted + req_seconds;
            if expire > unix_now() {
                self.db
                    .exec(&format!(
                        "INSERT INTO {} (character_id, task_id, timer_type, timer_group, expire_time) VALUES ({character_id}, {task_id}, {TIMER_REQUEST}, {req_group}, FROM_UNIXTIME(NULLIF({expire}, 0)))",
                        self.db.t("character_task_timers")
                    ))
                    .await;
            }
        }
        self.st_accept_new(character_id, task_id, 0, accepted);
        {
            let t = &self.shared_tasks.tasks[idx];
            self.st_member_change_to_all(t, name, false);
        }
        self.shared_tasks.tasks[idx].members.push(Member {
            character_id,
            name: name.to_string(),
            is_leader: false,
        });
        let t = &self.shared_tasks.tasks[idx];
        self.st_save_members(t).await;
        let t = &self.shared_tasks.tasks[idx];
        // the new member gets the whole member list
        self.st_send_member_list(character_id, &t.members);
        let _ = shared_id;
        let t = &mut self.shared_tasks.tasks[idx];
        t.add_history(character_id);
        if t.members.len() as u32 >= min_players {
            t.terminate_timer.disable();
        }
        // the dynamic zones tied to the shared task
        for dz_id in self.shared_tasks.tasks[idx].dynamic_zone_ids.clone() {
            self.dz_add_member(dz_id, character_id).await;
        }
    }

    // ---------------------------------------------------------------- ending

    /// `Terminate`: everybody leaves; the rows go with `erase`
    async fn st_terminate(&mut self, idx: usize, send_fail: bool, erase: bool) {
        let t = &self.shared_tasks.tasks[idx];
        for m in &t.members {
            if send_fail {
                self.st_send_failed(m.character_id, t.task.id);
            }
            self.st_send_quit(m.character_id, t.task.id, true);
            self.st_message_id(
                m.character_id,
                YELLOW,
                task_str::HAS_ENDED,
                &[&t.task.title],
            );
        }
        let id = t.id;
        self.st_dz_remove_all(idx).await;
        if erase {
            self.st_delete(id).await;
        }
    }

    /// `RemoveEveryoneFromSharedTask`
    async fn st_remove_everyone(&mut self, idx: usize, requested: u32) {
        let t = &self.shared_tasks.tasks[idx];
        for m in &t.members {
            self.st_send_quit(m.character_id, t.task.id, true);
            self.st_message_id(
                m.character_id,
                YELLOW,
                task_str::YOU_REMOVED,
                &[&t.task.title],
            );
        }
        self.st_message_id(
            requested,
            RED,
            task_str::PLAYER_REMOVED,
            &["Everyone", &t.task.title],
        );
        let id = t.id;
        self.st_dz_remove_all(idx).await;
        self.st_delete(id).await;
    }

    /// `SharedTaskManager::Process`
    pub async fn shared_tasks_process(&mut self) {
        if !self.shared_tasks.process_timer.check() {
            return;
        }
        if self.shared_tasks.unread {
            self.shared_tasks_load().await;
            if self.shared_tasks.unread {
                return;
            }
        }
        let mut delete = vec![];
        for idx in 0..self.shared_tasks.tasks.len() {
            let (empty, expired) = {
                let t = &self.shared_tasks.tasks[idx];
                (t.members.is_empty(), t.is_expired())
            };
            let timer = self.shared_tasks.tasks[idx].terminate_timer.check();
            if empty || timer || expired {
                self.st_terminate(idx, false, false).await;
                delete.push(self.shared_tasks.tasks[idx].id);
            }
        }
        for id in delete {
            self.st_delete(id).await;
        }
    }

    /// `PurgeAllSharedTasks`
    async fn st_purge_all(&mut self) {
        for idx in 0..self.shared_tasks.tasks.len() {
            self.st_dz_remove_all(idx).await;
        }
        for table in [
            "shared_tasks",
            "shared_task_members",
            "shared_task_activity_state",
            "shared_task_dynamic_zones",
            "completed_shared_tasks",
            "completed_shared_task_members",
            "completed_shared_task_activity_state",
        ] {
            self.db
                .exec(&format!("TRUNCATE TABLE {}", self.db.t(table)))
                .await;
        }
        self.shared_tasks_load().await;
    }

    // ---------------------------------------------------------------- zone messages

    /// `SharedTaskWorldMessaging::HandleZoneMessage`
    pub async fn shared_task_zone_message(&mut self, op: u16, p: &[u8]) {
        match op {
            ops::SharedTaskRequest => {
                self.shared_task_request(u32_at(p, 4), u32_at(p, 0), u32_at(p, 8))
                    .await;
            }
            ops::SharedTaskQuit => {
                let (character, task_id, remove) = (
                    u32_at(p, 0),
                    u32_at(p, 4),
                    p.get(8).copied().unwrap_or(0) != 0,
                );
                if let Some(idx) = self.st_find_by_character(task_id, character)
                    && let Some(m) = self.shared_tasks.tasks[idx]
                        .member_by_id(character)
                        .cloned()
                {
                    self.st_remove_member(idx, m, remove).await;
                }
            }
            ops::SharedTaskKickPlayers => {
                let (source, task_id) = (u32_at(p, 0), u32_at(p, 4));
                if let Some(idx) = self.st_find_by_character(task_id, source) {
                    let leader = self.shared_tasks.tasks[idx]
                        .leader()
                        .cloned()
                        .unwrap_or_default();
                    if leader.character_id != source {
                        self.st_message_id(source, RED, task_str::NOT_LEADER, &[&leader.name]);
                    } else {
                        self.st_remove_everyone(idx, source).await;
                    }
                }
            }
            ops::SharedTaskUpdate => {
                self.shared_task_activity_update(
                    u32_at(p, 0),
                    u32_at(p, 4),
                    u32_at(p, 8),
                    u32_at(p, 12),
                    p.get(16).copied().unwrap_or(0) != 0,
                )
                .await;
            }
            ops::SharedTaskRequestMemberlist => {
                let (source, task_id) = (u32_at(p, 0), u32_at(p, 4));
                if let Some(idx) = self.st_find_by_character(task_id, source) {
                    let members = self.shared_tasks.tasks[idx].members.clone();
                    self.st_send_member_list(source, &members);
                }
            }
            ops::SharedTaskRemovePlayer | ops::SharedTaskMakeLeader | ops::SharedTaskAddPlayer => {
                let (source, task_id) = (u32_at(p, 0), u32_at(p, 4));
                let name = name_of(p.get(8..72).unwrap_or_default());
                let Some(idx) = self.st_find_by_character(task_id, source) else {
                    return;
                };
                let leader = self.shared_tasks.tasks[idx]
                    .leader()
                    .cloned()
                    .unwrap_or_default();
                if leader.character_id != source {
                    self.st_message_id(source, RED, task_str::NOT_LEADER, &[&leader.name]);
                    return;
                }
                match op {
                    ops::SharedTaskRemovePlayer => {
                        let member = self.shared_tasks.tasks[idx].member_by_name(&name).cloned();
                        match member {
                            None => {
                                let t = &self.shared_tasks.tasks[idx];
                                self.st_leader_message_id(
                                    t,
                                    RED,
                                    task_str::IS_NOT_MEMBER,
                                    &[&name],
                                );
                            }
                            Some(m) => {
                                let title = self.shared_tasks.tasks[idx].task.title.clone();
                                self.st_remove_member(idx, m.clone(), true).await;
                                if let Some(idx) = self.st_find_by_character(task_id, source) {
                                    let t = &self.shared_tasks.tasks[idx];
                                    self.st_leader_message_id(
                                        t,
                                        YELLOW,
                                        task_str::PLAYER_REMOVED,
                                        &[&m.name, &title],
                                    );
                                }
                            }
                        }
                    }
                    ops::SharedTaskMakeLeader => {
                        if leader.name.eq_ignore_ascii_case(&name) {
                            self.st_message_id(source, RED, task_str::YOU_ALREADY_LEADER, &[]);
                        } else {
                            self.st_make_leader(idx, &name).await;
                        }
                    }
                    _ => self.st_invite(idx, &name).await,
                }
            }
            ops::SharedTaskInviteAcceptedPlayer => {
                let (source, shared_id) = (u32_at(p, 0), i64::from(u32_at(p, 4)));
                let accepted = p.get(8).copied().unwrap_or(0) != 0;
                // the name is the character's own as world knows it, not what the message says
                let Some(name) = self
                    .find_cle_by_character_id(source)
                    .and_then(|c| self.cle(c))
                    .map(|c| name_of(&c.name))
                else {
                    return;
                };
                let Some(idx) = self.st_find(shared_id) else {
                    return;
                };
                if !self
                    .shared_tasks
                    .invitations
                    .iter()
                    .any(|i| i.shared_task_id == shared_id && i.character_id == source)
                {
                    return;
                }
                self.shared_tasks
                    .invitations
                    .retain(|i| !(i.shared_task_id == shared_id && i.character_id == source));
                if accepted {
                    self.st_add_player(idx, source, &name).await;
                } else {
                    let t = &self.shared_tasks.tasks[idx];
                    self.st_leader_message_id(t, RED, task_str::PLAYER_DECLINED_OFFER, &[&name]);
                }
            }
            ops::SharedTaskCreateDynamicZone => {
                // ServerSharedTaskCreateDynamicZone_Struct: source_character_id, task_id, cereal_size, cereal_data
                let (source, task_id, size) = (u32_at(p, 0), u32_at(p, 4), u32_at(p, 8) as usize);
                if let Some(idx) = self.st_find_by_character(task_id, source)
                    && let Some(dz) = p
                        .get(12..12 + size)
                        .and_then(crate::dz_mgr::parse_dz_request)
                {
                    let id = self.shared_tasks.tasks[idx].id;
                    // SetMinPlayers / SetMaxPlayers of the task
                    let mut dz = dz;
                    dz.min_players = self.shared_tasks.tasks[idx].task.min_players;
                    dz.max_players = self.shared_tasks.tasks[idx].task.max_players;
                    self.st_create_dz(id, dz).await;
                }
            }
            ops::SharedTaskPurgeAllCommand => {
                self.st_purge_all().await;
                self.zones_send_booted(ops::SharedTaskPurgeAllCommand, &[]);
            }
            ops::SharedTaskPlayerList => {
                let (source, task_id) = (u32_at(p, 0), u32_at(p, 4));
                if let Some(idx) = self.st_find_by_character(task_id, source) {
                    let t = &self.shared_tasks.tasks[idx];
                    let mut names = vec![];
                    for m in &t.members {
                        names.push(m.name.clone());
                        if m.is_leader {
                            self.st_message_id(source, YELLOW, task_str::LEADER_PRINT, &[&m.name]);
                        }
                    }
                    self.st_message_id(
                        source,
                        YELLOW,
                        task_str::MEMBERS_PRINT,
                        &[&names.join(", ")],
                    );
                }
            }
            ops::SharedTaskLock => {
                let (source, task_id) = (u32_at(p, 0), u32_at(p, 4));
                let lock = p.get(8).copied().unwrap_or(0) != 0;
                if let Some(idx) = self.st_find_by_character(task_id, source) {
                    self.st_lock(idx, lock).await;
                }
            }
            ops::SharedTaskEndByDz => {
                let (dz_id, send_fail) = (u32_at(p, 8), p.get(12).copied().unwrap_or(0) != 0);
                if let Some(idx) = self
                    .shared_tasks
                    .tasks
                    .iter()
                    .position(|s| s.dynamic_zone_ids.contains(&dz_id))
                {
                    self.st_terminate(idx, send_fail, true).await;
                }
            }
            ops::SharedTaskEnd => {
                let (character, task_id) = (u32_at(p, 0), u32_at(p, 4));
                let send_fail = p.get(12).copied().unwrap_or(0) != 0;
                if let Some(idx) = self.st_find_by_character(task_id, character) {
                    self.st_terminate(idx, send_fail, true).await;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u32, step: i32, req: i32, optional: bool, done: bool) -> ActivityEntry {
        ActivityEntry {
            activity_id: id,
            done_count: 0,
            max_done_count: 1,
            updated_time: 0,
            completed_time: 0,
            req_activity_id: req,
            step,
            optional,
            state: if done {
                ActState::Completed
            } else {
                ActState::Hidden
            },
        }
    }

    /// Activities in sequence: one at a time; all done is a complete task; an optional one is not needed.
    #[test]
    fn the_active_elements_follow_the_sequence_and_completion() {
        let state = vec![entry(0, 0, -1, false, false), entry(1, 0, -1, false, false)];
        assert_eq!(active_elements(&state), (false, vec![0]));
        let state = vec![entry(0, 0, -1, false, true), entry(1, 0, -1, false, false)];
        assert_eq!(active_elements(&state), (false, vec![1]));
        let state = vec![entry(0, 0, -1, false, true), entry(1, 0, -1, true, false)];
        assert!(
            active_elements(&state).0,
            "an optional activity is not needed"
        );
        let state = vec![entry(0, 1, -1, false, false), entry(1, 1, -1, false, false)];
        assert_eq!(
            active_elements(&state),
            (false, vec![0, 1]),
            "one step: both"
        );
    }

    /// An unanswered invitation is replaced by the next one and goes with its task.
    #[test]
    fn invitations_do_not_pile_up() {
        let mut s = SharedTasks::default();
        for _ in 0..50 {
            s.queue_invitation(1, 7);
        }
        s.queue_invitation(2, 7);
        s.queue_invitation(2, 8);
        assert_eq!(s.invitations.len(), 2, "one per player");
        s.drop_invitations_of_task(2);
        assert!(s.invitations.is_empty(), "gone with the task");
    }

    /// A player who leaves the zone without answering is no longer invited: an invitation left
    /// behind refused every later one ("already invited") until its task ended.
    #[test]
    fn leaving_the_zone_withdraws_the_invitation() {
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut w = World::new(
            cfg,
            crate::rules::Rules::default(),
            crate::db::Db::offline(),
            tx,
        );
        w.shared_tasks.queue_invitation(1, 7);
        w.shared_tasks.queue_invitation(1, 8);
        w.shared_task_remove_invitation(7);
        let left: Vec<u32> = w
            .shared_tasks
            .invitations
            .iter()
            .map(|i| i.character_id)
            .collect();
        assert_eq!(left, [8]);
    }

    /// What world writes about a shared task is what a zone reads: CZMessage_Struct and
    /// CZClientMessageString_Struct, both packed. Before, the CZMessage was written with padding.
    #[test]
    fn a_zone_reads_the_texts_world_sends() {
        let cfg = crate::config::Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut w = World::new(
            cfg,
            crate::rules::Rules::default(),
            crate::db::Db::offline(),
            tx,
        );
        let mut rx = crate::adventure::tests::add_zone(&mut w, 1, 1, 0);
        let mut c = crate::cle::Cle::blank(1);
        (c.char_id, c.name, c.server) = (7, b"Alice".to_vec(), Some(1));
        w.cles.push(c);
        let mut sent = || {
            let f = rx.try_recv().unwrap();
            let (op, b) = eq_servertalk::parse_message(&f[5..]).unwrap();
            (op, b.to_vec())
        };

        w.st_message(7, 13, "Too low.");
        let (op, b) = sent();
        assert_eq!(
            rust_zone::czww::parse(op, &b),
            Some(rust_zone::czww::Msg {
                who: rust_zone::czww::Who::Name("Alice".into()),
                what: rust_zone::czww::What::Message {
                    typ: 13,
                    text: "Too low.".into()
                },
            })
        );

        w.st_message_id(7, 13, 8951, &["Bob", "Quest"]);
        let (op, b) = sent();
        assert_eq!(op, rust_zone::czww::OP_CZ_CLIENT_MESSAGE_STRING);
        assert_eq!(
            rust_zone::czww::client_message_string(&b),
            Some(("Alice".into(), 13, 8951, vec![&b"Bob"[..], &b"Quest"[..]]))
        );
    }

    #[test]
    fn the_member_list_is_a_cereal_binary_vector() {
        let b = World::st_serialize_members(&[Member {
            character_id: 7,
            name: "Ab".into(),
            is_leader: true,
        }]);
        let mut want = 1u64.to_le_bytes().to_vec();
        want.extend(7u32.to_le_bytes());
        want.extend(2u64.to_le_bytes());
        want.extend(b"Ab");
        want.push(1);
        assert_eq!(b, want);
    }

    #[test]
    fn timer_texts_fill_their_holes() {
        assert_eq!(
            timer_text(task_str::PLAYER_REQUEST_TIMER, &["Bob", "1", "2", "3"]),
            "You may not request this shared task because Bob must wait 1d:2h:3m before they can request another task of this type."
        );
        assert_eq!(dhm(90_061), ["1", "1", "1"].map(String::from));
    }

    /// The cereal archive a zone's `CreateTaskDynamicZone` sends.
    fn cereal_request() -> Vec<u8> {
        let mut b = vec![];
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
        };
        for v in [0u32, 2, 0, 1, 3, 6] {
            b.extend(v.to_le_bytes()); // id, zone, instance, version, min, max
        }
        b.extend(9i32.to_le_bytes()); // switch id
        b.extend([0u8, 1, 0, 0, 0]); // never expires, has zone in, statuses, locked, replay
        s(&mut b, "The Hall");
        s(&mut b, "");
        b.extend(0u32.to_le_bytes()); // leader id
        s(&mut b, "");
        b.extend(0u32.to_le_bytes()); // leader status
        b.extend(4u32.to_le_bytes()); // Mission
        for l in [
            [2.0f32, 1.0, 2.0, 3.0, 0.0],
            [3.0, 4.0, 5.0, 6.0, 7.0],
            [0.0, 8.0, 9.0, 10.0, 11.0],
        ] {
            b.extend((l[0] as u32).to_le_bytes());
            for f in &l[1..] {
                b.extend(f.to_le_bytes());
            }
        }
        b.extend(3600i64.to_le_bytes());
        b
    }

    #[test]
    fn a_task_dz_request_is_read_from_its_cereal_archive() {
        let blob = cereal_request();
        let r = crate::dz_mgr::parse_dz_request(&blob).unwrap();
        assert_eq!((r.kind, r.zone_id, r.version, r.switch_id), (4, 2, 1, 9));
        assert_eq!((r.min_players, r.max_players, r.duration), (3, 6, 3600));
        assert_eq!(r.name, "The Hall");
        assert!(r.has_zone_in);
        assert_eq!((r.safe_return.zone_id, r.safe_return.heading), (3, 7.0));
        assert_eq!(r.zone_in.z, 10.0);
        // a cut archive is refused, never a panic
        for n in 0..blob.len() {
            let _ = crate::dz_mgr::parse_dz_request(&blob[..n]);
        }
        assert!(crate::dz_mgr::parse_dz_request(&blob[..blob.len() - 1]).is_none());
    }

    const SCRATCH: &str = "zz_rustworld_";
    const DZ_TABLES: [&str; 6] = [
        "instance_list",
        "instance_list_player",
        "dynamic_zones",
        "dynamic_zone_members",
        "dynamic_zone_templates",
        "shared_task_dynamic_zones",
    ];

    async fn scalar(w: &World, sql: String) -> Vec<i64> {
        w.db.rows(&sql)
            .await
            .iter()
            .filter_map(|r| r.get::<Option<i64>, _>(0).flatten())
            .collect()
    }

    /// The members of the shared tasks cannot be read (here: a column is gone). The load takes nothing
    /// over and the process tick deletes nothing; before, the task was read without members and the
    /// first tick deleted its rows. When the read works again the tick loads the task with its member.
    #[test]
    fn a_failed_load_deletes_no_shared_task_and_is_tried_again() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eprintln!("EQEMU_SERVER_DIR not set, skipping the shared task load test");
            return;
        };
        crate::run_big_stack(async move {
            let Ok(opts) =
                eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
            else {
                eprintln!("no database config, skipping the shared task load test");
                return;
            };
            let pool = mysql_async::Pool::new(opts);
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the shared task load test");
            };
            use mysql_async::prelude::Queryable;
            let prefix = format!("{SCRATCH}load{}_", std::process::id());
            const TABLES: [&str; 7] = [
                "tasks",
                "task_activities",
                "shared_tasks",
                "shared_task_members",
                "shared_task_activity_state",
                "shared_task_dynamic_zones",
                "character_data",
            ];
            for t in TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                    .await
                    .unwrap();
                c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                    .await
                    .unwrap();
            }
            let cfg = crate::config::Config::parse(
                r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
                "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
                "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
            )
            .unwrap();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
            let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
            w.db.repo::<Tasks>()
                .insert_many(
                    &mut c,
                    &[Tasks {
                        id: 900,
                        r#type: TASK_TYPE_SHARED,
                        enabled: 1,
                        ..Default::default()
                    }],
                )
                .await
                .unwrap();
            w.db.repo::<TaskActivities>()
                .insert_many(
                    &mut c,
                    &[TaskActivities {
                        taskid: 900,
                        goalcount: 3,
                        ..Default::default()
                    }],
                )
                .await
                .unwrap();
            c.query_drop(format!(
                "INSERT INTO {prefix}shared_tasks (id, task_id, accepted_time, expire_time, is_locked) \
                 VALUES (55, 900, NOW(), NOW() + INTERVAL 1 HOUR, 0)"
            ))
            .await
            .unwrap();
            c.query_drop(format!(
                "INSERT INTO {prefix}shared_task_activity_state (shared_task_id, activity_id, done_count) VALUES (55, 0, 1)"
            ))
            .await
            .unwrap();
            let members = format!("{prefix}shared_task_members");
            let add_member = format!(
                "INSERT INTO {members} (shared_task_id, character_id, is_leader) VALUES (55, 11, 1)"
            );
            c.query_drop(&add_member).await.unwrap();
            let stored = || format!("SELECT COUNT(*) FROM {prefix}shared_tasks");

            // the members table loses a column: its read fails (not as a table that is missing)
            c.query_drop(format!("ALTER TABLE {members} DROP COLUMN is_leader"))
                .await
                .unwrap();
            w.shared_tasks_load().await;
            assert!(w.shared_tasks.unread && w.shared_tasks.tasks.is_empty());
            w.shared_tasks.process_timer.trigger();
            w.shared_tasks_process().await;
            assert!(w.shared_tasks.unread, "the retry failed as well");
            assert_eq!(scalar(&w, stored()).await, [1], "the task is still stored");

            // the read works again: the next tick loads the task, with its member and its state
            c.query_drop(format!(
                "ALTER TABLE {members} ADD COLUMN is_leader tinyint(4) NOT NULL DEFAULT 1"
            ))
            .await
            .unwrap();
            w.shared_tasks.process_timer.trigger();
            w.shared_tasks_process().await;
            assert!(!w.shared_tasks.unread);
            // a save whose insert fails keeps the stored members
            c.query_drop(format!(
                "ALTER TABLE {members} ADD CONSTRAINT zz_member CHECK (character_id <> 999)"
            ))
            .await
            .unwrap();
            w.shared_tasks.tasks[0].members.push(Member {
                character_id: 999,
                name: String::new(),
                is_leader: false,
            });
            w.st_save_members(&w.shared_tasks.tasks[0]).await;
            let kept = format!("SELECT COUNT(*) FROM {members}");
            assert_eq!(scalar(&w, kept).await, [1], "the stored member stays");
            w.shared_tasks.tasks[0].members.pop();
            let t = &w.shared_tasks.tasks[0];
            assert_eq!((t.id, t.members.len(), t.state.len()), (55, 1, 1));

            assert_eq!(t.members[0].character_id, 11);
            assert_eq!(t.state[0].done_count, 1);
            assert_eq!(scalar(&w, stored()).await, [1]);

            // a table that does not exist holds nothing: the load is done, with no shared task
            c.query_drop(format!("DROP TABLE {members}")).await.unwrap();
            w.shared_tasks_load().await;
            assert!(!w.shared_tasks.unread);

            for t in TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                    .await
                    .unwrap();
            }
            drop(c);
            let _ = pool.disconnect().await;
        });
    }

    /// A shared task with a dynamic zone template: the dynamic zone is made for its members, a new member is
    /// added, a removed member loses the instance, the leader follows the task and the end empties it.
    #[test]
    fn a_shared_task_dz_follows_the_task_members() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            eprintln!("EQEMU_SERVER_DIR not set, skipping the shared task dz test");
            return;
        };
        crate::run_big_stack(async move {
            let Ok(opts) =
                eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
            else {
                eprintln!("no database config, skipping the shared task dz test");
                return;
            };
            let pool = mysql_async::Pool::new(opts);
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the shared task dz test");
            };
            use mysql_async::prelude::Queryable;
            let prefix = format!("{SCRATCH}{}_", std::process::id());
            for t in DZ_TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                    .await
                    .unwrap();
                c.query_drop(format!("CREATE TABLE {prefix}{t} LIKE {t}"))
                    .await
                    .unwrap();
            }
            c.query_drop(format!(
                "INSERT INTO {prefix}dynamic_zone_templates (id, zone_id, zone_version, name, min_players, max_players, duration_seconds, dz_switch_id, compass_zone_id, return_zone_id, return_x, override_zone_in) VALUES (5, 2, 0, 'Test Mission', 1, 6, 1800, 77, 0, 3, 12.5, 0)"
            ))
            .await
            .unwrap();
            let cfg = crate::config::Config::parse(
                r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
                "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
                "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
            )
            .unwrap();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let db = crate::db::Db::with_scratch_prefix(pool.clone(), &prefix);
            let mut w = World::new(cfg, crate::rules::Rules::default(), db, tx);
            let task = Tasks {
                id: 900,
                min_players: 1,
                max_players: 6,
                duration: 3600,
                dz_template_id: 5,
                ..Default::default()
            };
            let member = |id, name: &str, leader| Member {
                character_id: id,
                name: name.into(),
                is_leader: leader,
            };
            w.shared_tasks.tasks.push(SharedTask {
                id: 55,
                task_id: 900,
                accepted_time: 0,
                expire_time: 0,
                completion_time: 0,
                is_locked: false,
                task,
                state: vec![],
                members: vec![member(11, "Aa", true), member(12, "Bb", false)],
                member_history: vec![],
                dynamic_zone_ids: vec![],
                terminate_timer: Timer::disabled(0),
            });

            // the template makes the dynamic zone, for both members, as a mission with the longer duration
            w.st_load_dz_template(55).await;
            let dz = w.shared_tasks.tasks[0].dynamic_zone_ids.clone();
            assert_eq!(dz.len(), 1);
            let dz = dz[0];
            let dzt = |t: &str| format!("{prefix}{t}");
            assert_eq!(
                scalar(
                    &w,
                    format!("SELECT type FROM {} WHERE id = {dz}", dzt("dynamic_zones"))
                )
                .await,
                [i64::from(crate::dz_mgr::DZ_TYPE_MISSION)]
            );
            assert_eq!(
                scalar(
                    &w,
                    format!(
                        "SELECT leader_id FROM {} WHERE id = {dz}",
                        dzt("dynamic_zones")
                    )
                )
                .await,
                [11]
            );
            let inst = scalar(
                &w,
                format!(
                    "SELECT instance_id FROM {} WHERE id = {dz}",
                    dzt("dynamic_zones")
                ),
            )
            .await[0];
            assert_eq!(
                scalar(
                    &w,
                    format!(
                        "SELECT duration FROM {} WHERE id = {inst}",
                        dzt("instance_list")
                    )
                )
                .await,
                [3600]
            );
            assert_eq!(
                scalar(
                    &w,
                    format!(
                        "SELECT zone FROM {} WHERE id = {inst}",
                        dzt("instance_list")
                    )
                )
                .await,
                [2]
            );
            let players = || {
                format!(
                    "SELECT charid FROM {prefix}instance_list_player WHERE id = {inst} ORDER BY charid"
                )
            };
            assert_eq!(scalar(&w, players()).await, [11, 12]);
            assert_eq!(
                scalar(
                    &w,
                    format!(
                        "SELECT dynamic_zone_id FROM {} WHERE shared_task_id = 55",
                        dzt("shared_task_dynamic_zones")
                    )
                )
                .await,
                [i64::from(dz)]
            );

            // a new member enters (once), a removed member loses the instance
            assert!(w.dz_add_member(dz, 13).await);
            assert!(!w.dz_add_member(dz, 13).await);
            assert_eq!(scalar(&w, players()).await, [11, 12, 13]);
            w.st_remove_player(0, 12).await;
            assert_eq!(scalar(&w, players()).await, [11, 13]);
            assert_eq!(
                scalar(&w, format!("SELECT character_id FROM {} WHERE dynamic_zone_id = {dz} ORDER BY character_id", dzt("dynamic_zone_members"))).await,
                [11, 13]
            );
            assert!(!w.dz_remove_member(dz, 12).await, "not a member any more");

            // the leader follows the task; a non member cannot lead
            w.shared_tasks.tasks[0]
                .members
                .push(member(13, "Cc", false));
            w.st_make_leader(0, "Cc").await;
            assert_eq!(
                scalar(
                    &w,
                    format!(
                        "SELECT leader_id FROM {} WHERE id = {dz}",
                        dzt("dynamic_zones")
                    )
                )
                .await,
                [13]
            );
            assert!(!w.dz_set_new_leader(dz, 99).await);

            // the end of the task empties the dynamic zone
            w.st_dz_remove_all(0).await;
            assert!(scalar(&w, players()).await.is_empty());
            assert!(
                scalar(
                    &w,
                    format!(
                        "SELECT character_id FROM {} WHERE dynamic_zone_id = {dz}",
                        dzt("dynamic_zone_members")
                    )
                )
                .await
                .is_empty()
            );

            for t in DZ_TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {prefix}{t}"))
                    .await
                    .unwrap();
            }
            drop(c);
            pool.disconnect().await.ok();
        });
    }
}
