//! Shared tasks, the zone side: zone/shared_task_zone_messaging.cpp (`SharedTaskZoneMessaging::HandleWorldMessage`),
//! the shared task parts of `ClientTaskState` (`AcceptNewTask`, `SharedTaskIncrementDoneCount`, `CancelTask`,
//! `KickPlayersSharedTask`), `TaskManager::SharedTaskSelector` / `SendSharedTaskSelector`, the shared task opcodes of
//! client_packet.cpp - upstream 1d9cb5c. World owns the shared task (`crates/world/src/shared_tasks.rs`); what it
//! says to a player arrives through `czww.rs`.
//!
//! A shared task has its `character_tasks` / `character_activities` rows like any task; at zone-in they are synced
//! with world's `shared_task_members`, `shared_tasks` and `shared_task_activity_state` (written from them when
//! missing, `SyncClientSharedTaskStateToLocal`). The selector's levels are the group's or raid's from the database
//! (`prefetch_shared_task_levels`).

use eq_rof2::ops::*;

use crate::task_manager::unlock_activities_internal;
use crate::tasks::{ActivityState, TASKSLOTEMPTY, TASKSLOTSHAREDTASK, TaskInformation, TaskType};
use crate::{Server, log};

/// `ServerOP_SharedTask*` (common/shared_tasks.h)
pub const OP_SHARED_TASK_REQUEST: u16 = 0x0300;
pub const OP_SHARED_TASK_ADD_PLAYER: u16 = 0x0301;
pub const OP_SHARED_TASK_MAKE_LEADER: u16 = 0x0302;
pub const OP_SHARED_TASK_REMOVE_PLAYER: u16 = 0x0303;
pub const OP_SHARED_TASK_QUIT: u16 = 0x0304;
pub const OP_SHARED_TASK_UPDATE: u16 = 0x0305;
pub const OP_SHARED_TASK_MEMBERLIST: u16 = 0x0306;
pub const OP_SHARED_TASK_REQUEST_MEMBERLIST: u16 = 0x0307;
pub const OP_SHARED_TASK_ACCEPT_NEW_TASK: u16 = 0x0308;
pub const OP_SHARED_TASK_INVITE_PLAYER: u16 = 0x0309;
pub const OP_SHARED_TASK_INVITE_ACCEPTED_PLAYER: u16 = 0x0310;
pub const OP_SHARED_TASK_PURGE_ALL_COMMAND: u16 = 0x0312;
pub const OP_SHARED_TASK_PLAYER_LIST: u16 = 0x0313;
pub const OP_SHARED_TASK_MEMBER_CHANGE: u16 = 0x0314;
pub const OP_SHARED_TASK_KICK_PLAYERS: u16 = 0x0315;
pub const OP_SHARED_TASK_FAILED: u16 = 0x0319;
/// `TaskStr::REQUEST_HAVE`, `NOT_MEET_REQ`
const STR_REQUEST_HAVE: u32 = 8935;
/// `TaskStr::REQUEST_RAID_HAS`
const STR_REQUEST_RAID_HAS: u32 = 8936;
/// `TaskStr::REQUEST_GROUP_HAS`
const STR_REQUEST_GROUP_HAS: u32 = 8937;
const STR_NOT_MEET_REQ: u32 = 8938;
/// `Chat::Red`
const RED: u32 = 13;

fn u32_at(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn put(p: &mut [u8], at: usize, v: u32) {
    p[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn name_at(d: &[u8], at: usize) -> String {
    let b = d.get(at..at + 64).unwrap_or_default();
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).to_string()
}

fn put_name(p: &mut [u8], at: usize, name: &str) {
    let b = name.as_bytes();
    let n = b.len().min(63);
    p[at..at + n].copy_from_slice(&b[..n]);
}

/// TaskManager::IsActiveTaskComplete: every activity that is not optional is completed.
fn is_active_task_complete(
    task: &TaskInformation,
    ct: &crate::tasks::ClientTaskInformation,
) -> bool {
    (0..task.activity_count).all(|i| {
        task.activities.get(i).is_some_and(|a| a.optional)
            || ct
                .activity
                .get(i)
                .is_some_and(|a| a.activity_state == ActivityState::Completed)
    })
}

impl Server {
    // ---------------------------------------------------------------- zone -> world

    /// `AcceptNewTask`'s shared branch: ask world for the task
    pub fn request_shared_task(&mut self, id: u16, task_id: u32, npc_entity_id: u16) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let mut p = vec![0u8; 16];
        put(&mut p, 0, cid);
        put(&mut p, 4, task_id);
        put(&mut p, 8, u32::from(npc_entity_id));
        self.world.send(OP_SHARED_TASK_REQUEST, &p);
    }

    /// `IncrementDoneCount`'s shared branch: the new count goes to world, which tells every member
    pub fn send_shared_task_update(
        &mut self,
        id: u16,
        task: &TaskInformation,
        activity_id: usize,
        count: i32,
    ) {
        let Some(c) = self.cl(id) else { return };
        let Some(done) = c
            .tasks
            .active_shared_task
            .activity
            .get(activity_id)
            .map(|a| a.done_count)
        else {
            return;
        };
        let Some(act) = task.activities.get(activity_id) else {
            return;
        };
        let count = count.min(act.goal_count - done);
        let new_count = (done + count).max(0);
        let shared_id = c.shared_task_id;
        let mut p = vec![0u8; 20];
        put(&mut p, 0, c.character_id);
        put(&mut p, 4, task.id);
        put(&mut p, 8, activity_id as u32);
        put(&mut p, 12, new_count as u32);
        // ClientTaskState::SyncSharedTaskZoneClientDoneCountState: the members here take the
        // count at once (before world's update comes back)
        if shared_id != 0 {
            for m in self.entity.clients.values_mut() {
                if m.shared_task_id == shared_id
                    && let Some(a) = m.tasks.active_shared_task.activity.get_mut(activity_id)
                {
                    a.done_count = new_count;
                }
            }
        }
        self.world.send(OP_SHARED_TASK_UPDATE, &p);
    }

    /// `CancelTask`'s shared branch: leave through world
    pub fn quit_shared_task(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        if c.tasks.active_shared_task.task_id == TASKSLOTEMPTY {
            return;
        }
        let mut p = vec![0u8; 12];
        put(&mut p, 0, c.character_id);
        put(&mut p, 4, c.tasks.active_shared_task.task_id);
        p[8] = 1;
        self.world.send(OP_SHARED_TASK_QUIT, &p);
    }

    /// `ClientTaskState::KickPlayersSharedTask` (/kickplayers task)
    pub fn kick_players_shared_task(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![0u8; 8];
        put(&mut p, 0, c.character_id);
        put(&mut p, 4, c.tasks.active_shared_task.task_id);
        self.world.send(OP_SHARED_TASK_KICK_PLAYERS, &p);
    }

    /// TaskManager::SyncClientSharedTaskWithPersistedState (TaskManager::SyncClientSharedTaskState
    /// at zone-in): a local shared task that fell behind the shared state takes its done counts;
    /// a member who was away when it was completed is given the completion (replay timer, event,
    /// rewards: TaskManager::IsActiveTaskComplete and not yet rewarded), then the state is saved.
    async fn sync_shared_task_with_persisted(
        &mut self,
        id: u16,
        shared_id: i64,
        acts: &[Vec<Option<Vec<u8>>>],
    ) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let st = &mut c.tasks.active_shared_task;
        let mut behind = false;
        for a in acts {
            let n = |i: usize| -> i64 {
                a.get(i)
                    .and_then(|c| c.as_ref())
                    .and_then(|b| String::from_utf8_lossy(b).trim().parse().ok())
                    .unwrap_or(0)
            };
            let Some(info) = st.activity.get_mut(n(0) as usize) else {
                continue;
            };
            if i64::from(info.done_count) < n(1) {
                info.done_count = n(1) as i32;
                info.activity_state = if n(2) > 0 {
                    ActivityState::Completed
                } else {
                    ActivityState::Hidden
                };
                info.updated = true;
                behind = true;
            }
        }
        let task_id = st.task_id;
        let rewarded = st.was_rewarded;
        c.shared_task_id = shared_id;
        if !behind {
            return;
        }
        let task = self.tasks.get_task(task_id).cloned();
        if let Some(task) = task
            && !rewarded
            && let Some(c) = self.entity.clients.get(&id)
            && is_active_task_complete(&task, &c.tasks.active_shared_task)
        {
            let last = task.activity_count.saturating_sub(1);
            let done = c.tasks.active_shared_task.activity[last].done_count;
            // AddReplayTimer (live updates a fresh timer), DispatchEventTaskComplete, RewardTask: what
            // the script returns is not read here
            self.restart_replay_timer(id, &task).await;
            let export = format!("{done} {last} {task_id}");
            self.quest_event_player(crate::quest::Event::TaskComplete, id, &export);
            self.reward_task(id, &task).await;
        }
        self.queue_task_state(id).await;
    }

    /// TaskManager::SyncClientSharedTaskRemoveLocalIfNotExists: a local shared task whose
    /// membership is gone is deleted here, with NO_LONGER_MEMBER_TITLE.
    async fn sync_shared_task_remove_local(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let task_id = c.tasks.active_shared_task.task_id;
        if task_id == TASKSLOTEMPTY {
            return;
        }
        let cid = c.character_id;
        c.tasks.active_shared_task = Default::default();
        c.tasks.active_shared_task.task_id = TASKSLOTEMPTY;
        let title = self
            .tasks
            .get_task(task_id)
            .map(|t| t.title.clone())
            .unwrap_or_default();
        if let Some(c) = self.cl(id) {
            // TaskStr::NO_LONGER_MEMBER_TITLE
            c.message_string_args(crate::worldserver::chat::YELLOW, 8960, &[title.as_bytes()]);
        }
        // behind the character's queued saves, which would otherwise bring the rows back
        for t in ["character_tasks", "character_activities"] {
            let t = self.db.t(t);
            self.queue_sql(
                cid,
                format!("DELETE FROM {t} WHERE charid = {cid} AND taskid = {task_id}"),
            )
            .await;
        }
    }

    /// Client::LoadClientSharedCompletedTasks: the task ids of the character's completed shared
    /// tasks (a failed read keeps the list).
    pub(crate) async fn load_client_shared_completed_tasks(&mut self, id: u16) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let Some(rows) = self
            .db
            .raw_ok(&format!(
                "SELECT cst.task_id FROM {} cstm JOIN {} cst ON cstm.shared_task_id = cst.id WHERE cstm.character_id = {cid} GROUP BY cst.task_id",
                self.db.t("completed_shared_task_members"),
                self.db.t("completed_shared_tasks")
            ))
            .await
        else {
            return;
        };
        let ids: Vec<u32> = rows
            .iter()
            .filter_map(|r| r.first()?.as_ref())
            .filter_map(|b| String::from_utf8_lossy(b).trim().parse().ok())
            .collect();
        if let Some(c) = self.cl(id) {
            c.tasks.completed_shared_tasks = ids;
        }
    }

    fn request_shared_task_members(&mut self, cid: u32, task_id: u32) {
        let mut p = vec![0u8; 8];
        put(&mut p, 0, cid);
        put(&mut p, 4, task_id);
        self.world.send(OP_SHARED_TASK_REQUEST_MEMBERLIST, &p);
    }

    /// The zone-in part (`CompleteConnect`): the shared task from world's rows, then
    /// `ClientTaskState::UnlockActivities` on it, as TaskManager::LoadClientState does after
    /// SyncClientSharedTaskState
    pub async fn load_shared_task_state(&mut self, id: u16) {
        self.sync_shared_task_state(id).await;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let st = &mut c.tasks.active_shared_task;
        if let Some(task) = self.tasks.get_task(st.task_id) {
            let _ = unlock_activities_internal(task, st);
            c.tasks.has_explore_task =
                crate::task_manager::has_explore_task_check(&c.tasks, &self.tasks);
        }
    }

    /// The shared task from world's rows, then the member list
    async fn sync_shared_task_state(&mut self, id: u16) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        // read at zone entry on a task (zone_entry.rs) when nothing about shared tasks changed since
        let pre = self.fresh_connect(id).and_then(|c| {
            c.shared_task
                .as_ref()
                .map(|s| (s.task.clone(), s.activities.clone()))
        });
        let (rows, pre_acts) = match pre {
            Some((task, acts)) => (task, Some(acts)),
            None => {
                let t = |n: &str| self.db.t(n);
                // a failed read is not "no membership": nothing is removed then
                let Some(rows) = self
                    .db
                    .raw_ok(&format!(
                        "SELECT st.id, st.task_id, UNIX_TIMESTAMP(st.accepted_time) FROM {} m JOIN {} st ON st.id = m.shared_task_id                          WHERE m.character_id = {cid} LIMIT 1",
                        t("shared_task_members"),
                        t("shared_tasks")
                    ))
                    .await
                else {
                    return;
                };
                (rows, None)
            }
        };
        let Some(r) = rows.first() else {
            self.sync_shared_task_remove_local(id).await;
            return;
        };
        let num = |i: usize| -> i64 {
            r.get(i)
                .and_then(|c| c.as_ref())
                .and_then(|b| String::from_utf8_lossy(b).trim().parse().ok())
                .unwrap_or(0)
        };
        let (shared_id, task_id, accepted) = (num(0), num(1) as u32, num(2) as u32);
        if self
            .cl(id)
            .is_some_and(|c| c.tasks.active_shared_task.task_id != TASKSLOTEMPTY)
        {
            let acts = match pre_acts {
                Some(a) => a,
                None => {
                    self.db
                        .raw(&format!(
                            "SELECT activity_id, done_count, UNIX_TIMESTAMP(completed_time) FROM {} WHERE shared_task_id = {shared_id}",
                            self.db.t("shared_task_activity_state")
                        ))
                        .await
                }
            };
            self.sync_shared_task_with_persisted(id, shared_id, &acts)
                .await;
            self.request_shared_task_members(cid, task_id);
            return;
        }
        let Some(task) = self.tasks.get_task(task_id).cloned() else {
            return;
        };
        let acts = match pre_acts {
            Some(a) => a,
            None => {
                self.db
                    .raw(&format!(
                        "SELECT activity_id, done_count, UNIX_TIMESTAMP(completed_time) FROM {} WHERE shared_task_id = {shared_id}",
                        self.db.t("shared_task_activity_state")
                    ))
                    .await
            }
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.tasks.active_shared_task.task_id != TASKSLOTEMPTY {
            return;
        }
        if c.tasks.accept_task_slot(&task, accepted).is_none() {
            return;
        }
        // TaskManager::SyncClientSharedTaskStateToLocal: no local row of the shared task, so its
        // character_tasks and character_activities rows are written from world's (saved below)
        let st = &mut c.tasks.active_shared_task;
        st.updated = true;
        for a in acts {
            let n = |i: usize| -> i64 {
                a.get(i)
                    .and_then(|c| c.as_ref())
                    .and_then(|b| String::from_utf8_lossy(b).trim().parse().ok())
                    .unwrap_or(0)
            };
            let Some(info) = st.activity.get_mut(n(0) as usize) else {
                continue;
            };
            info.done_count = n(1) as i32;
            info.activity_state = if n(2) > 0 {
                ActivityState::Completed
            } else {
                ActivityState::Hidden
            };
            info.updated = true;
        }
        c.shared_task_id = shared_id;
        self.request_shared_task_members(cid, task_id);
        self.queue_task_state(id).await;
    }

    // ---------------------------------------------------------------- client opcodes

    /// `Handle_OP_SharedTaskRemovePlayer` / `AddPlayer` / `MakeLeader`: {field1, field2, player_name[64]}
    pub fn handle_shared_task_member_command(&mut self, id: u16, op: u16, d: &[u8]) {
        if d.len() != 72 {
            log!(
                Error,
                "Wrong size on shared task member command | got [{}] expected [72]",
                d.len()
            );
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if c.tasks.active_shared_task.task_id == TASKSLOTEMPTY {
            // Handle_OP_SharedTaskAddPlayer (client_packet.cpp:16572) says so (Message(Chat::System,
            // COULD_NOT_USE_COMMAND)); the other two live no-op without a shared task (16520, 16612)
            if op == OP_SHARED_TASK_ADD_PLAYER {
                c.message(
                    crate::worldserver::chat::SYSTEM,
                    "You could not use this command because you are not currently assigned to a shared task.",
                );
            }
            return;
        }
        let mut p = vec![0u8; 72];
        put(&mut p, 0, c.character_id);
        put(&mut p, 4, c.tasks.active_shared_task.task_id);
        p[8..72].copy_from_slice(&d[8..72]);
        self.world.send(op, &p);
    }

    /// `Handle_OP_SharedTaskInviteResponse`: {unknown00, invite_id, accepted}
    pub fn handle_shared_task_invite_response(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(
                Error,
                "Wrong size on SharedTaskInviteResponse | got [{}] expected [12]",
                d.len()
            );
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let mut p = vec![0u8; 76];
        put(&mut p, 0, c.character_id);
        put(&mut p, 4, u32_at(d, 4));
        p[8] = d[8];
        put_name(&mut p, 9, &String::from_utf8_lossy(&c.name));
        self.world.send(OP_SHARED_TASK_INVITE_ACCEPTED_PLAYER, &p);
    }

    /// `Handle_OP_SharedTaskAccept`: {unknown00, unknown04, npc_entity_id, task_id, reward_multiplier}
    pub async fn handle_shared_task_accept(&mut self, id: u16, d: &[u8]) {
        if d.len() < 16 || !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let (npc, task_id) = (u32_at(d, 8), u32_at(d, 12));
        if task_id == 0 {
            return;
        }
        let offered = u16::try_from(npc).ok().is_some_and(|m| {
            self.cl(id)
                .is_some_and(|c| c.tasks.can_accept_new_task(task_id, m))
        }) && self.task_giver_near(id, u16::try_from(npc).ok());
        if offered && let Ok(npc) = u16::try_from(npc) {
            self.accept_task(id, task_id, npc, false).await;
        }
        if let Some(c) = self.cl(id) {
            c.tasks.clear_last_offers();
        }
    }

    /// `Handle_OP_SharedTaskQuit`
    pub fn handle_shared_task_quit(&mut self, id: u16) {
        self.quit_shared_task(id);
    }

    /// `Handle_OP_SharedTaskPlayerList`
    pub fn handle_shared_task_player_list(&mut self, id: u16) {
        let Some(c) = self.cl(id) else { return };
        if c.tasks.active_shared_task.task_id == TASKSLOTEMPTY {
            return;
        }
        let mut p = vec![0u8; 8];
        put(&mut p, 0, c.character_id);
        put(&mut p, 4, c.tasks.active_shared_task.task_id);
        self.world.send(OP_SHARED_TASK_PLAYER_LIST, &p);
    }

    /// `SharedTask::GetRequestCharacters`' levels from `character_data`: the group's, else the raid's (members in
    /// other zones too), kept for the next selector of this client. Nothing is kept when the database has no
    /// rows (the selector then counts the members in this zone).
    pub(crate) async fn prefetch_shared_task_levels(&mut self, id: u16) {
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let cd = self.db.t("character_data");
        let mut levels = vec![];
        for sql in [
            format!(
                "SELECT level FROM {cd} WHERE id IN (SELECT character_id FROM {g} WHERE group_id = \
                 (SELECT group_id FROM {g} WHERE character_id = {cid} LIMIT 1))",
                g = self.db.t("group_id")
            ),
            format!(
                "SELECT level FROM {cd} WHERE id IN (SELECT charid FROM {r} WHERE raidid = \
                 (SELECT raidid FROM {r} WHERE charid = {cid} LIMIT 1))",
                r = self.db.t("raid_members")
            ),
        ] {
            levels = self
                .db
                .raw(&sql)
                .await
                .iter()
                .filter_map(|r| r.first().cloned().flatten())
                .filter_map(|b| String::from_utf8_lossy(&b).parse::<u8>().ok())
                .collect();
            if !levels.is_empty() {
                break;
            }
        }
        if let (Some(lo), Some(hi)) = (levels.iter().min(), levels.iter().max())
            && let Some(c) = self.cl(id)
        {
            c.tasks.shared_request_levels = Some((*lo, *hi));
        }
    }

    /// `TaskManager::SharedTaskSelector`'s member check: when a character of the request (the group's, else the
    /// raid's, from the database) already has a shared task (`shared_task_members`), the client is told who
    /// (REQUEST_GROUP_HAS / REQUEST_RAID_HAS) and no selector opens (true).
    pub(crate) async fn shared_task_member_has_task(&mut self, id: u16) -> bool {
        // the requester's own shared task is the selector's REQUEST_HAVE
        let Some(cid) = self
            .cl(id)
            .filter(|c| c.tasks.active_shared_task.task_id == TASKSLOTEMPTY)
            .map(|c| c.character_id)
        else {
            return false;
        };
        let (g, r) = (self.db.t("group_id"), self.db.t("raid_members"));
        let (cd, stm) = (
            self.db.t("character_data"),
            self.db.t("shared_task_members"),
        );
        for (string_id, members) in [
            (
                STR_REQUEST_GROUP_HAS,
                format!(
                    "SELECT character_id FROM {g} WHERE group_id = (SELECT group_id FROM {g} WHERE character_id = {cid} LIMIT 1)"
                ),
            ),
            (
                STR_REQUEST_RAID_HAS,
                format!(
                    "SELECT charid FROM {r} WHERE raidid = (SELECT raidid FROM {r} WHERE charid = {cid} LIMIT 1)"
                ),
            ),
        ] {
            let ids: Vec<u32> = self
                .db
                .raw(&members)
                .await
                .iter()
                .filter_map(|r| r.first().cloned().flatten())
                .filter_map(|b| String::from_utf8_lossy(&b).parse().ok())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let list = ids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            let name = self
                .db
                .raw(&format!(
                    "SELECT name FROM {cd} WHERE id = (SELECT character_id FROM {stm} WHERE character_id IN ({list}) LIMIT 1)"
                ))
                .await
                .into_iter()
                .next()
                .and_then(|r| r.into_iter().next().flatten());
            let Some(name) = name else {
                return false;
            };
            if let Some(c) = self.cl(id) {
                c.message_string_args(RED, string_id, &[&name]);
            }
            return true;
        }
        false
    }

    /// `TaskManager::SharedTaskSelector`: the shared tasks of the list the client may ask for
    /// SharedTask::GetRequestCharacters' lowest and highest level: what `prefetch_shared_task_levels` read, else
    /// the group's members in this zone, else the raid's, else the client's
    fn shared_task_request_levels(&mut self, id: u16) -> (u8, u8) {
        if let Some(l) = self
            .cl(id)
            .and_then(|c| c.tasks.shared_request_levels.take())
        {
            return l;
        }
        let own = self.entity.clients.get(&id).map_or(0, |c| c.level);
        let name = self.name_of(id);
        let mut levels: Vec<u8> = vec![];
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            levels = g
                .members
                .iter()
                .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                .filter_map(|m| self.entity.clients.get(&m).map(|c| c.level))
                .collect();
        }
        if levels.is_empty()
            && let Some(r) = self.raids.by_member(&name)
        {
            levels = r.members.iter().map(|m| m.level).collect();
        }
        if levels.is_empty() {
            levels.push(own);
        }
        (
            levels.iter().copied().min().unwrap_or(own),
            levels.iter().copied().max().unwrap_or(own),
        )
    }

    pub fn shared_task_selector(&mut self, id: u16, mob_id: u16, tasks: &[u32]) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.tasks.active_shared_task.task_id != TASKSLOTEMPTY {
            c.message_string(RED, STR_REQUEST_HAVE);
            return;
        }
        let (lowest, highest) = self.shared_task_request_levels(id);
        // TaskManager::CanOfferSharedTask: a shared task, the request's lowest level at or above its minimum and
        // its highest at or below its maximum
        let list: Vec<u32> = tasks
            .iter()
            .copied()
            .filter(|&t| {
                self.tasks.get_task(t).is_some_and(|task| {
                    task.type_ == TaskType::Shared
                        && (task.min_level == 0 || lowest >= task.min_level)
                        && (task.max_level == 0 || highest <= task.max_level)
                })
            })
            .take(crate::tasks::MAXCHOOSERENTRIES)
            .collect();
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if list.is_empty() {
            c.message_string(RED, STR_NOT_MEET_REQ);
            return;
        }
        c.tasks.clear_last_offers();
        for &t in &list {
            c.tasks.add_offer(t, mob_id);
        }
        let pkt = self
            .tasks
            .build_task_select_window_type(mob_id, &list, TaskType::Shared);
        c.queue(OP_SharedTaskSelectWindow, pkt);
        // the request timer is only set when the selection is shown (not for failed validations)
        self.start_task_request_cooldown(id);
    }

    // ---------------------------------------------------------------- world -> zone

    /// `SharedTaskZoneMessaging::HandleWorldMessage`
    pub async fn world_shared_task_message(&mut self, op: u16, d: &[u8]) {
        match op {
            OP_SHARED_TASK_ACCEPT_NEW_TASK => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                let (task_id, npc, time) = (u32_at(d, 4), u32_at(d, 8), u32_at(d, 12));
                if let Some(c) = self.cl(id) {
                    c.requesting_shared_task = true;
                }
                self.accept_task_at(
                    id,
                    task_id,
                    u16::try_from(npc).unwrap_or(0),
                    false,
                    Some(time),
                )
                .await;
                // Client::LoadClientTaskState: a member added to a running task takes the steps done
                self.load_client_shared_completed_tasks(id).await;
                crate::client_packet::heap(|| self.load_shared_task_state(id)).await;
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.requesting_shared_task = false;
                    self.tasks.send_active_tasks_to_client(c);
                    self.tasks.send_completed_tasks_to_client(c);
                }
            }
            OP_SHARED_TASK_UPDATE => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                let (task_id, activity, done) =
                    (u32_at(d, 4), u32_at(d, 8) as usize, u32_at(d, 12));
                if let Some(c) = self.cl(id) {
                    c.shared_task_update = true;
                    // SharedTaskIncrementDoneCount: the count is absolute
                    if let Some(a) = c.tasks.active_shared_task.activity.get_mut(activity)
                        && c.tasks.active_shared_task.task_id == task_id
                    {
                        a.done_count = done as i32;
                    } else {
                        c.shared_task_update = false;
                        return;
                    }
                }
                self.update_task_activity(id, task_id, activity, 0).await;
                if let Some(c) = self.cl(id) {
                    c.shared_task_update = false;
                }
            }
            OP_SHARED_TASK_QUIT => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                if let Some(c) = self.cl(id) {
                    c.requested_shared_task_removal = true;
                }
                self.cancel_task(id, TASKSLOTSHAREDTASK, TaskType::Shared)
                    .await;
                if let Some(c) = self.cl(id) {
                    c.requested_shared_task_removal = false;
                    c.shared_task_id = 0;
                }
            }
            OP_SHARED_TASK_MEMBERLIST => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                let size = u32_at(d, 4) as usize;
                let Some(list) = d.get(8..8 + size).and_then(parse_members) else {
                    return;
                };
                // SharedTaskMemberList_Struct: two unknown ids, the count, then name, monster mission, leader
                let mut p = vec![0u8; 8];
                p.extend((list.len() as u32).to_le_bytes());
                for (name, leader) in &list {
                    p.extend(name.as_bytes());
                    p.push(0);
                    p.extend(0u32.to_le_bytes());
                    p.push(u8::from(*leader));
                }
                if let Some(c) = self.cl(id) {
                    c.queue(OP_SharedTaskMemberList, p);
                }
            }
            OP_SHARED_TASK_MEMBER_CHANGE => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                let removed = d.get(8).copied().unwrap_or(0) != 0;
                let name = name_at(d, 9);
                let mut p = vec![0u8; 8];
                p.push(u8::from(!removed));
                p.extend(name.as_bytes());
                p.push(0);
                if let Some(c) = self.cl(id) {
                    c.queue(OP_SharedTaskMemberChange, p);
                }
            }
            OP_SHARED_TASK_INVITE_PLAYER => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                // SharedTaskInvite_Struct {unknown00, invite_id, task_name[64], inviter_name[64]}
                let mut p = vec![0u8; 136];
                put(&mut p, 4, u32_at(d, 4));
                put_name(&mut p, 8, &name_at(d, 8));
                put_name(&mut p, 72, &name_at(d, 72));
                if let Some(c) = self.cl(id) {
                    c.queue(OP_SharedTaskInvite, p);
                }
            }
            OP_SHARED_TASK_PURGE_ALL_COMMAND => {
                let ids: Vec<u16> = self.entity.clients.keys().copied().collect();
                let cancel = self
                    .tasks
                    .build_cancel_task(TASKSLOTSHAREDTASK, TaskType::Shared);
                for id in ids {
                    // SyncClientSharedTaskRemoveLocalIfNotExists: world purged every shared task, so the
                    // character's rows of its shared task go
                    if let Some((cid, tid)) = self
                        .cl(id)
                        .map(|c| (c.character_id, c.tasks.active_shared_task.task_id))
                        .filter(|&(_, t)| t != TASKSLOTEMPTY)
                    {
                        // behind the character's queued saves, which would otherwise bring the rows back
                        for t in ["character_tasks", "character_activities"] {
                            let t = self.db.t(t);
                            self.queue_sql(
                                cid,
                                format!("DELETE FROM {t} WHERE charid = {cid} AND taskid = {tid}"),
                            )
                            .await;
                        }
                    }
                    if let Some(c) = self.cl(id) {
                        c.tasks.active_shared_task = crate::tasks::ClientTaskInformation {
                            slot: TASKSLOTSHAREDTASK,
                            ..Default::default()
                        };
                        c.shared_task_id = 0;
                        c.queue(OP_CancelTask, cancel.clone());
                    }
                    // LoadClientTaskState reads the completed ones again: world emptied them
                    self.load_client_shared_completed_tasks(id).await;
                    self.load_shared_task_state(id).await;
                }
            }
            OP_SHARED_TASK_FAILED => {
                let Some(id) = self.entity.by_char_id(u32_at(d, 0)) else {
                    return;
                };
                let task_id = u32_at(d, 4);
                // SendTaskFailed: OP_TaskActivityComplete with task_completed 0
                let pkt = self.tasks.build_task_activity_complete(
                    TASKSLOTSHAREDTASK,
                    TaskType::Shared,
                    task_id,
                    0,
                    false,
                    false,
                );
                self.quest_event_player(crate::quest::Event::TaskFail, id, &task_id.to_string());
                if let Some(c) = self.cl(id) {
                    c.queue(OP_TaskActivityComplete, pkt);
                }
            }
            _ => {}
        }
    }
}

/// cereal `BinaryInputArchive` of a `vector<SharedTaskMember>`: (name, is leader)
fn parse_members(b: &[u8]) -> Option<Vec<(String, bool)>> {
    let count = u64::from_le_bytes(b.get(0..8)?.try_into().ok()?) as usize;
    let mut at = 8;
    let mut out = vec![];
    for _ in 0..count.min(64) {
        at += 4;
        let len = u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?) as usize;
        at += 8;
        let name = String::from_utf8_lossy(b.get(at..at + len)?).to_string();
        at += len;
        let leader = *b.get(at)? != 0;
        at += 1;
        out.push((name, leader));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Client;
    use crate::tasks::{ActivityInformation, TaskActivityType};

    type Rx = tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>;

    /// A client and a shared task (id 7, one activity of 2 kills) in the task table, a fake world link.
    fn world() -> (Server, u16, Rx) {
        world_with(crate::itest::dead_db())
    }

    fn world_with(db: crate::db::Db) -> (Server, u16, Rx) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, db, vec![]);
        let (link, rx) = crate::servertalk::test_link();
        s.world = link;
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 21;
        c.level = 30;
        c.name = b"Alice".to_vec();
        let id = s.entity.add_client(c);
        s.tasks.tasks.insert(
            7,
            TaskInformation {
                id: 7,
                type_: TaskType::Shared,
                title: "A shared task".into(),
                activity_count: 1,
                activities: vec![ActivityInformation {
                    activity_type: TaskActivityType::Kill,
                    goal_count: 2,
                    req_activity_id: -1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        (s, id, rx)
    }

    /// ClientTaskState::ActiveSpeakTask / ActiveSpeakActivity: the active SpeakWith activity whose match list
    /// names the NPC (by type id); another NPC, a done activity or task id 0 find nothing. Before,
    /// eq.active_speak_task and eq.active_speak_activity did not exist.
    #[tokio::test]
    async fn active_speak_finds_the_speak_with_activity_of_the_npc() {
        use crate::tasks::{ActivityState, ClientTaskInformation, TaskInformation};
        let (mut s, id, _rx) = world();
        let speak = |npc: &str| ActivityInformation {
            activity_type: TaskActivityType::SpeakWith,
            npc_match_list: npc.into(),
            goal_count: 1,
            req_activity_id: -1,
            ..Default::default()
        };
        s.tasks.tasks.insert(
            8,
            TaskInformation {
                id: 8,
                activity_count: 2,
                activities: vec![speak("555"), speak("1234")],
                ..Default::default()
            },
        );
        let mut t = ClientTaskInformation {
            task_id: 8,
            ..Default::default()
        };
        for a in &mut t.activity[..2] {
            a.activity_state = ActivityState::Active;
        }
        s.entity.clients.get_mut(&id).unwrap().tasks.active_task = t;
        let mk = |s: &mut Server, type_id: u32| {
            s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(crate::npc_types::NpcType {
                    npc_id: type_id,
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            ))
        };
        let (a, b) = (mk(&mut s, 1234), mk(&mut s, 999));
        let get =
            |s: &Server, key, npc: u16, task: f64| s.quest_mob_get(id, key, [f64::from(npc), task]);
        assert_eq!(get(&s, "ActiveSpeakTask", a, 0.0), Some(8.0));
        assert_eq!(get(&s, "ActiveSpeakActivity", a, 8.0), Some(1.0));
        assert_eq!(get(&s, "ActiveSpeakActivity", a, 0.0), Some(-1.0));
        assert_eq!(get(&s, "ActiveSpeakActivity", a, 7.0), Some(-1.0));
        assert_eq!(get(&s, "ActiveSpeakTask", b, 0.0), Some(0.0));
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .tasks
            .active_task
            .activity[1]
            .activity_state = ActivityState::Completed;
        assert_eq!(get(&s, "ActiveSpeakTask", a, 0.0), Some(0.0));
    }

    /// TaskManager::HandleUpdateTasksOnKill / UpdateTasksOnKill: a kill credits every group member here whose
    /// activity's match list names the NPC (by part of its name too), and a shared task only through the
    /// client with the experience. Before, only the killer was credited and only by NPC type id.
    #[tokio::test]
    async fn a_kill_credits_the_party_by_npc_name() {
        use crate::tasks::{ActivityState, ClientTaskInformation, TaskInformation};
        let (mut s, a, _rx) = world();
        let mut c = Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
        c.character_id = 22;
        c.name = b"Bob".to_vec();
        let b = s.entity.add_client(c);
        let mut g = crate::groups::Group::new(3, "Alice".into());
        g.add_member("Alice".into(), 21, false);
        g.add_member("Bob".into(), 22, false);
        s.groups.groups.insert(3, g);
        s.tasks.tasks.insert(
            8,
            TaskInformation {
                id: 8,
                activity_count: 1,
                activities: vec![ActivityInformation {
                    activity_type: TaskActivityType::Kill,
                    npc_match_list: "orc".into(),
                    goal_count: 5,
                    req_activity_id: -1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let active = |task_id| {
            let mut t = ClientTaskInformation {
                task_id,
                ..Default::default()
            };
            t.activity[0].activity_state = ActivityState::Active;
            t
        };
        for id in [a, b] {
            s.entity.clients.get_mut(&id).unwrap().tasks.active_task = active(8);
        }
        s.entity
            .clients
            .get_mut(&b)
            .unwrap()
            .tasks
            .active_shared_task = active(7);
        let npc = crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                npc_id: 4321,
                name: "a_orc_pawn".into(),
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        s.handle_task_kill(a, &npc).await;
        let done = |s: &Server, id: u16, shared: bool| {
            let t = &s.entity.clients[&id].tasks;
            if shared {
                t.active_shared_task.activity[0].done_count
            } else {
                t.active_task.activity[0].done_count
            }
        };
        assert_eq!((done(&s, a, false), done(&s, b, false)), (1, 1));
        assert_eq!(
            done(&s, b, true),
            0,
            "a shared task goes through the client with the experience"
        );
    }

    /// ClientTaskState::UpdateTasksOnLoot: a Loot activity whose match list names the NPC counts the item looted
    /// from that NPC's corpse (by part of the corpse's name), with the stack's count, and not from another
    /// NPC's. Before, the match list was ignored for loot.
    #[tokio::test]
    async fn loot_counts_from_the_named_npc_corpse() {
        use crate::tasks::{ActivityState, ClientTaskInformation, TaskInformation};
        let (mut s, a, _rx) = world();
        s.tasks.tasks.insert(
            9,
            TaskInformation {
                id: 9,
                activity_count: 1,
                activities: vec![ActivityInformation {
                    activity_type: TaskActivityType::Loot,
                    npc_match_list: "orc".into(),
                    item_id_list: "1001".into(),
                    goal_count: 10,
                    req_activity_id: -1,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let mut t = ClientTaskInformation {
            task_id: 9,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&a).unwrap().tasks.active_task = t;
        for (id, name) in [
            (900u16, &b"a_orc_pawn`s_corpse900"[..]),
            (901, b"a_bat`s_corpse901"),
        ] {
            let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
            crate::pod::strcpy(&mut spawn.spawn.name, name);
            s.entity.corpses.insert(
                id,
                crate::death::Corpse {
                    position: [0.0; 4],
                    spawn,
                    decay: crate::timer::Timer::new(1000),
                    loot: crate::corpse::CorpseLoot::empty(1, 1000),
                    player: None,
                },
            );
        }
        let done = |s: &Server| s.entity.clients[&a].tasks.active_task.activity[0].done_count;
        s.handle_task_loot(a, 901, 1001, 3).await;
        assert_eq!(done(&s), 0, "another NPC's corpse");
        s.handle_task_loot(a, 900, 1001, 3).await;
        assert_eq!(done(&s), 3);
    }

    /// ClientTaskState::UpdateTasksOnExplore: an Explore activity without an area counts anywhere in its zone, one
    /// with an area only inside the box. Before, one without an area counted within 50 units of its min corner.
    #[tokio::test]
    async fn explore_counts_anywhere_without_an_area_and_inside_one() {
        use crate::tasks::{ActivityState, ClientTaskInformation, TaskInformation};
        let (mut s, a, _rx) = world();
        let explore = |area: bool| ActivityInformation {
            activity_type: TaskActivityType::Explore,
            has_area: area,
            min_x: 0.0,
            max_x: 10.0,
            min_y: 0.0,
            max_y: 10.0,
            min_z: 0.0,
            max_z: 10.0,
            goal_count: 1,
            req_activity_id: -1,
            ..Default::default()
        };
        s.tasks.tasks.insert(
            10,
            TaskInformation {
                id: 10,
                activity_count: 2,
                activities: vec![explore(false), explore(true)],
                ..Default::default()
            },
        );
        let mut t = ClientTaskInformation {
            task_id: 10,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        t.activity[1].activity_state = ActivityState::Active;
        s.rules.set("TaskSystem:UpdateOneElementPerTask", "false");
        let c = s.entity.clients.get_mut(&a).unwrap();
        c.tasks.active_task = t;
        c.tasks.has_explore_task = true;
        s.handle_task_explore(a, [500.0, 500.0, 5.0]).await;
        let done =
            |s: &Server, i: usize| s.entity.clients[&a].tasks.active_task.activity[i].done_count;
        assert_eq!((done(&s, 0), done(&s, 1)), (1, 0));
        s.handle_task_explore(a, [5.0, 5.0, 5.0]).await;
        // the second activity done completes the task
        let c = &s.entity.clients[&a];
        assert!(c.tasks.completed_tasks.iter().any(|t| t.task_id == 10));
    }

    /// ClientTaskState::LockSharedTask / EndSharedTask and FailTask of the shared task: ServerOP_SharedTaskLock
    /// (0x0316) and ServerOP_SharedTaskEnd (0x0317, the fail flag at 12) for the client's shared task. Before,
    /// there were no Client:LockSharedTask / EndSharedTask and a failed shared task was only failed locally.
    #[tokio::test]
    async fn shared_task_lock_end_and_fail_go_to_world() {
        let (mut s, a, mut rx) = world();
        s.entity
            .clients
            .get_mut(&a)
            .unwrap()
            .tasks
            .active_shared_task
            .task_id = 7;
        s.quest_mob_set_async(a, "LockSharedTask", [1.0, 0.0, 0.0, 0.0])
            .await;
        s.quest_mob_set_async(a, "EndSharedTask", [0.0; 4]).await;
        s.fail_task(a, 7).await;
        let w: Vec<(u16, Vec<u8>)> = to_world(&mut rx)
            .into_iter()
            .filter(|(op, _)| *op == 0x0316 || *op == 0x0317)
            .collect();
        assert_eq!(w.len(), 3, "{w:?}");
        assert_eq!(
            (w[0].0, u32_at(&w[0].1, 0), u32_at(&w[0].1, 4), w[0].1[8]),
            (0x0316, 21, 7, 1)
        );
        assert_eq!((w[1].0, u32_at(&w[1].1, 4), w[1].1[12]), (0x0317, 7, 0));
        assert_eq!((w[2].0, u32_at(&w[2].1, 4), w[2].1[12]), (0x0317, 7, 1));
    }

    /// TaskManager::SyncClientSharedTaskWithPersistedState: a member away while the shared task
    /// was completed takes the shared done counts and is given the completion once; and
    /// SyncClientSharedTaskRemoveLocalIfNotExists: without a membership the local task goes.
    /// Before, the local state stayed behind (and unrewarded) or stayed after the task ended.
    #[tokio::test]
    async fn a_shared_task_syncs_with_world_at_zone_in() {
        let (mut s, a, _rx) = world();
        let task = s.tasks.get_task(7).cloned().unwrap();
        s.entity
            .clients
            .get_mut(&a)
            .unwrap()
            .tasks
            .accept_task_slot(&task, 1)
            .unwrap();
        let row = |v: &[&str]| -> Vec<Option<Vec<u8>>> {
            v.iter().map(|x| Some(x.as_bytes().to_vec())).collect()
        };
        s.sync_shared_task_with_persisted(a, 99, &[row(&["0", "2", "500"])])
            .await;
        let c = &s.entity.clients[&a];
        let st = &c.tasks.active_shared_task;
        assert_eq!(st.activity[0].done_count, 2);
        assert_eq!(st.activity[0].activity_state, ActivityState::Completed);
        assert!(st.was_rewarded, "the completion was given");
        assert_eq!(c.shared_task_id, 99);
        // no membership: the local task is removed and the member is told
        s.cl(a).unwrap().outbox.clear();
        s.sync_shared_task_remove_local(a).await;
        let c = &s.entity.clients[&a];
        assert_eq!(c.tasks.active_shared_task.task_id, TASKSLOTEMPTY);
        assert!(
            c.outbox
                .iter()
                .any(|(_, d)| d.len() > 8 && d[4..8] == 8960u32.to_le_bytes())
        );
    }

    /// TaskManager::LoadClientState: after the sync with world the shared task's activities are unlocked
    /// again, so the step after a done one is open. Before, every unfinished activity stayed hidden after a
    /// zone-in and no update reached it.
    #[tokio::test]
    async fn a_shared_task_is_unlocked_again_at_zone_in() {
        let (mut s, a, _rx) = world();
        let task = s.tasks.tasks.get_mut(&7).unwrap();
        task.activity_count = 2;
        let mut second = task.activities[0].clone();
        (task.activities[0].step, second.step) = (1, 2);
        task.activities.push(second);
        let task = task.clone();
        let row = |v: &[&str]| -> Vec<Option<Vec<u8>>> {
            v.iter().map(|x| Some(x.as_bytes().to_vec())).collect()
        };
        // the rows read ahead at zone entry: world has the first step done
        let zone_in = |s: &mut Server| {
            s.zone_in_connect.insert(
                a,
                crate::zone_entry::ConnectReads::shared_task_for_test(
                    s.connect_seq.load(std::sync::atomic::Ordering::Relaxed),
                    vec![row(&["99", "7", "1"])],
                    vec![row(&["0", "2", "500"]), row(&["1", "0", "0"])],
                ),
            );
        };
        // a member whose rows say the same (relog), then one with no rows of the task (joined late)
        for local in [true, false] {
            s.cl(a).unwrap().tasks = crate::tasks::ClientTaskState::new();
            if local {
                let c = s.cl(a).unwrap();
                let st = c.tasks.accept_task_slot(&task, 1).unwrap();
                st.activity[0].done_count = 2;
                st.activity[0].activity_state = ActivityState::Completed;
            }
            zone_in(&mut s);
            s.load_shared_task_state(a).await;
            let st = &s.entity.clients[&a].tasks.active_shared_task;
            assert_eq!(
                st.activity[1].activity_state,
                ActivityState::Active,
                "local {local}"
            );
        }
    }

    /// SharedTaskZoneMessaging::HandleWorldMessage, accept: the client's task state is loaded again, so a
    /// member added to a task in progress has the steps already done. Before, the member who joined saw
    /// every step undone and nothing counted.
    #[tokio::test]
    async fn a_member_who_joins_late_has_the_steps_already_done() {
        let (mut s, a, _rx) = world();
        let task = s.tasks.tasks.get_mut(&7).unwrap();
        task.activity_count = 2;
        let mut second = task.activities[0].clone();
        (task.activities[0].step, second.step) = (1, 2);
        task.activities.push(second);
        let row = |v: &[&str]| -> Vec<Option<Vec<u8>>> {
            v.iter().map(|x| Some(x.as_bytes().to_vec())).collect()
        };
        s.zone_in_connect.insert(
            a,
            crate::zone_entry::ConnectReads::shared_task_for_test(
                s.connect_seq.load(std::sync::atomic::Ordering::Relaxed),
                vec![row(&["99", "7", "1"])],
                vec![row(&["0", "2", "500"]), row(&["1", "0", "0"])],
            ),
        );
        s.world_shared_task_message(OP_SHARED_TASK_ACCEPT_NEW_TASK, &accept(1234, 0))
            .await;
        let c = &s.entity.clients[&a];
        assert_eq!(c.shared_task_id, 99);
        let st = &c.tasks.active_shared_task;
        assert_eq!(st.activity[0].done_count, 2);
        assert_eq!(st.activity[1].activity_state, ActivityState::Active);
    }

    /// ClientTaskState::RewardTask: a shared task stays in its slot after completion, and an optional
    /// activity done later completes it again, without a second reward. Before, the coin was paid twice.
    #[tokio::test]
    async fn a_completed_shared_task_is_rewarded_once() {
        let (mut s, id, _rx) = world();
        let task = s.tasks.tasks.get_mut(&7).unwrap();
        task.cash_reward = 5;
        task.activity_count = 2;
        let mut extra = task.activities[0].clone();
        extra.optional = true;
        task.activities.push(extra);
        let task = task.clone();
        let c = s.cl(id).unwrap();
        c.tasks.accept_task_slot(&task, 1).unwrap();
        let mut u = vec![0u8; 20];
        // (activity, its count, OP_TaskActivityComplete packets so far): one for the activity, one for the task; the optional
        // activity's first kill is neither
        for (activity, count, complete) in [(0, 2, 2), (1, 1, 2), (1, 2, 4)] {
            for (at, v) in [(0, 21), (4, 7), (8, activity), (12, count)] {
                put(&mut u, at, v);
            }
            s.world_shared_task_message(OP_SHARED_TASK_UPDATE, &u).await;
            assert_eq!(sent(&mut s, id, OP_TaskActivityComplete), complete);
            // IsTaskCompleted is true from the completion on, without a zone-in between
            assert_eq!(s.entity.clients[&id].tasks.completed_shared_tasks, [7]);
        }
        assert_eq!(sent(&mut s, id, OP_CashReward), 1);
        // Taking a task asks IsTaskCompleted without the client (task_client_state.cpp:2081): a completed shared task that is not
        // repeatable is still taken when world gives it. Before, world had the member and the zone no task.
        s.tasks.tasks.get_mut(&7).unwrap().repeatable = false;
        s.cl(id).unwrap().tasks.active_shared_task = crate::tasks::ClientTaskInformation {
            slot: TASKSLOTSHAREDTASK,
            ..Default::default()
        };
        s.world_shared_task_message(OP_SHARED_TASK_ACCEPT_NEW_TASK, &accept(1234, 0))
            .await;
        assert_eq!(s.entity.clients[&id].tasks.active_shared_task.task_id, 7);
    }

    /// SyncClientSharedTaskWithPersistedState: the member who was away is rewarded whatever
    /// EVENT_TASK_COMPLETE returns, gets a fresh replay timer, and `was_rewarded` is saved, so that
    /// a later zone-in that is behind again (an optional activity) pays nothing. Before, a script
    /// returning 1 lost the reward, no timer was set and the row kept was_rewarded 0.
    #[tokio::test]
    async fn a_completion_synced_at_zone_in_is_rewarded_once_and_saved() {
        use mysql_async::prelude::Queryable;
        crate::itest::with_scratch(
            &[
                ("character_tasks", ""),
                ("character_activities", ""),
                ("character_task_timers", ""),
                ("character_data", "id = 0"),
            ],
            |db| async move {
                let (mut s, id, _rx) = world_with(db.clone());
                let c = s.cl(id).unwrap();
                (c.data_loaded, c.account_id) = (true, 1);
                let mut conn = db.conn().await.unwrap();
                let characters = db.t("character_data");
                conn.query_drop(format!(
                    "INSERT INTO {characters} (id, account_id, name) VALUES (21, 1, 'Alice')"
                ))
                .await
                .unwrap();
                let dir = std::env::temp_dir().join(format!("zz_st_sync_{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(dir.join("global")).unwrap();
                std::fs::write(
                    dir.join("global/global_player.lua"),
                    "function event_task_complete(e) return 1 end",
                )
                .unwrap();
                s.zone = Some(crate::zone::Zone::new(
                    &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
                ));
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
                let task = s.tasks.tasks.get_mut(&7).unwrap();
                task.cash_reward = 5;
                // 10 percent of level 30
                task.experience_reward = -3010;
                task.replay_timer_seconds = 60;
                let task = task.clone();
                let c = s.cl(id).unwrap();
                c.tasks.accept_task_slot(&task, 1).unwrap();
                let row = |v: &[&str]| -> Vec<Option<Vec<u8>>> {
                    v.iter().map(|x| Some(x.as_bytes().to_vec())).collect()
                };
                s.sync_shared_task_with_persisted(id, 99, &[row(&["0", "2", "500"])])
                    .await;
                assert_eq!(sent(&mut s, id, OP_CashReward), 1);
                s.writer.flush(21).await.unwrap();
                let mut c = db.conn().await.unwrap();
                for (t, filter) in [
                    ("character_tasks", "charid = 21 AND was_rewarded = 1"),
                    ("character_task_timers", "character_id = 21"),
                    // the experience is saved with the mark
                    ("character_data", "id = 21 AND exp > 0"),
                ] {
                    let n: Option<u32> = c
                        .query_first(format!("SELECT COUNT(*) FROM {} WHERE {filter}", db.t(t)))
                        .await
                        .unwrap();
                    assert_eq!(n, Some(1), "{t}");
                }
                let _ = std::fs::remove_dir_all(&dir);
            },
        )
        .await;
    }

    /// TaskManager::CanOfferSharedTask: the group's lowest level must meet the task's minimum. Before, only the
    /// requester's own level was checked.
    #[tokio::test]
    async fn a_shared_task_is_offered_by_the_groups_levels() {
        let (mut s, a, _rx) = world();
        s.tasks.tasks.get_mut(&7).unwrap().min_level = 25;
        let mut c = Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
        c.character_id = 22;
        c.name = b"Bob".to_vec();
        c.level = 20;
        let b = s.entity.add_client(c);
        let mut g = crate::groups::Group::new(3, "Alice".into());
        g.add_member("Alice".into(), 21, false);
        g.add_member("Bob".into(), 22, false);
        s.groups.groups.insert(3, g);
        let offered = |s: &mut Server| {
            s.entity.clients.get_mut(&a).unwrap().outbox.clear();
            s.entity
                .clients
                .get_mut(&a)
                .unwrap()
                .task_request_timer
                .disable();
            s.shared_task_selector(a, 0, &[7]);
            sent(s, a, OP_SharedTaskSelectWindow)
        };
        assert_eq!(offered(&mut s), 0, "Bob is 20");
        s.entity.clients.get_mut(&b).unwrap().level = 26;
        assert_eq!(offered(&mut s), 1);
    }

    /// TaskManager::SharedTaskSelector: a group member that already has a shared task (in the database, in no
    /// zone here) refuses a script's shared selector with REQUEST_GROUP_HAS and the member's name. Before, the
    /// selector opened.
    #[tokio::test]
    async fn a_group_member_with_a_shared_task_refuses_the_selector() {
        let tables = [
            ("character_data", "id = 0"),
            ("group_id", "group_id = 0"),
            ("raid_members", "raidid = 0"),
            ("shared_task_members", "shared_task_id = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            use mysql_async::prelude::Queryable;
            let mut conn = db.conn().await.unwrap();
            for q in [
                format!(
                    "INSERT INTO {} (id, account_id, name, level) VALUES (21, 1, 'Alice', 30), (22, 2, 'Bob', 30)",
                    db.t("character_data")
                ),
                format!(
                    "INSERT INTO {} (group_id, name, character_id) VALUES (3, 'Alice', 21), (3, 'Bob', 22)",
                    db.t("group_id")
                ),
                format!(
                    "INSERT INTO {} (shared_task_id, character_id, is_leader) VALUES (9, 22, 1)",
                    db.t("shared_task_members")
                ),
            ] {
                conn.query_drop(q).await.unwrap();
            }
            let (mut s, a, _rx) = world();
            s.db = db.clone();
            s.quest_apply(vec![crate::quest::Action::TaskSelector {
                client_id: u32::from(a),
                mob_id: 0,
                tasks: vec![7],
                ignore_cooldown: true,
            }]);
            s.quest_process().await;
            assert_eq!(sent(&mut s, a, OP_SharedTaskSelectWindow), 0);
            let said = s.cl(a).unwrap().outbox.iter().any(|(op, b)| {
                *op == OP_FormattedMessage && String::from_utf8_lossy(b).contains("Bob")
            });
            assert!(said, "REQUEST_GROUP_HAS names Bob");
            // without the row the selector opens
            conn.query_drop(format!("DELETE FROM {}", db.t("shared_task_members")))
                .await
                .unwrap();
            s.quest_apply(vec![crate::quest::Action::TaskSelector {
                client_id: u32::from(a),
                mob_id: 0,
                tasks: vec![7],
                ignore_cooldown: true,
            }]);
            s.quest_process().await;
            assert_eq!(sent(&mut s, a, OP_SharedTaskSelectWindow), 1);
        })
        .await;
    }

    /// `SharedTask::GetRequestCharacters` counts members in other zones: the levels read from the database
    /// before the selector (`shared_request_levels`) decide, once; a script's shared selector waits for them
    /// (quest_process).
    #[tokio::test]
    async fn the_offer_counts_members_in_other_zones() {
        let (mut s, a, _rx) = world();
        s.tasks.tasks.get_mut(&7).unwrap().min_level = 25;
        let offered = |s: &mut Server, levels: Option<(u8, u8)>| {
            let c = s.entity.clients.get_mut(&a).unwrap();
            c.outbox.clear();
            c.task_request_timer.disable();
            c.level = 30;
            c.tasks.shared_request_levels = levels;
            s.shared_task_selector(a, 0, &[7]);
            sent(s, a, OP_SharedTaskSelectWindow)
        };
        // a member elsewhere is level 20
        assert_eq!(offered(&mut s, Some((20, 30))), 0);
        assert!(
            s.cl(a).unwrap().tasks.shared_request_levels.is_none(),
            "used once"
        );
        assert_eq!(offered(&mut s, None), 1, "alone: the client's own level");
        // the script's selector opens on the next quest pass
        let c = s.entity.clients.get_mut(&a).unwrap();
        c.outbox.clear();
        c.task_request_timer.disable();
        s.quest_apply(vec![crate::quest::Action::TaskSelector {
            client_id: u32::from(a),
            mob_id: 0,
            tasks: vec![7],
            ignore_cooldown: true,
        }]);
        assert_eq!(sent(&mut s, a, OP_SharedTaskSelectWindow), 0);
        assert_eq!(s.pending_task_selectors.len(), 1);
        s.quest_process().await;
        assert_eq!(sent(&mut s, a, OP_SharedTaskSelectWindow), 1);
    }

    /// `TaskManager::TaskSetSelector` sends a set with a shared task through `SharedTaskSelector`, members and
    /// all. Before, it opened at once, without asking whether a member already had a shared task.
    #[tokio::test]
    async fn a_shared_task_set_waits_for_the_member_check() {
        let (mut s, a, _rx) = world();
        s.tasks.task_sets.insert(1, vec![7]);
        s.entity.clients.get_mut(&a).unwrap().level = 30;
        s.task_set_selector(a, 0, 1, true);
        assert_eq!(sent(&mut s, a, OP_SharedTaskSelectWindow), 0);
        s.quest_process().await;
        assert_eq!(sent(&mut s, a, OP_SharedTaskSelectWindow), 1);
    }

    /// `TaskManager::TaskQuestSetSelector` returns for no tasks. Before, the script's empty list said there was
    /// nothing to offer.
    #[tokio::test]
    async fn an_empty_script_selector_says_nothing() {
        let (mut s, a, _rx) = world();
        s.entity.clients.get_mut(&a).unwrap().outbox.clear();
        s.quest_apply(vec![crate::quest::Action::TaskSelector {
            client_id: u32::from(a),
            mob_id: 0,
            tasks: vec![],
            ignore_cooldown: true,
        }]);
        assert!(s.entity.clients[&a].outbox.is_empty());
    }

    fn to_world(rx: &mut Rx) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        while let Ok(m) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&m[5..]) {
                out.push((op, d.to_vec()));
            }
        }
        out
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    fn accept(time: u32, npc: u32) -> Vec<u8> {
        let mut p = vec![0u8; 16];
        put(&mut p, 0, 21);
        put(&mut p, 4, 7);
        put(&mut p, 8, npc);
        put(&mut p, 12, time);
        p
    }

    /// Asking for a shared task goes to world and takes no slot; world's accept takes it with its time.
    #[tokio::test]
    async fn a_shared_task_is_requested_from_world_and_accepted_when_it_answers() {
        let (mut s, id, mut rx) = world();
        s.accept_task(id, 7, 99, true).await;
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_SHARED_TASK_REQUEST);
        assert_eq!(
            (u32_at(&w[0].1, 0), u32_at(&w[0].1, 4), u32_at(&w[0].1, 8)),
            (21, 7, 99)
        );
        assert_eq!(s.entity.clients[&id].tasks.active_shared_task.task_id, 0);
        s.world_shared_task_message(OP_SHARED_TASK_ACCEPT_NEW_TASK, &accept(1234, 0))
            .await;
        let st = &s.entity.clients[&id].tasks.active_shared_task;
        assert_eq!((st.task_id, st.accepted_time), (7, 1234));
        assert!(sent(&mut s, id, OP_TaskDescription) >= 1);
        // a second request is refused locally (the slot is taken) and world is not asked again
        s.accept_task(id, 7, 99, true).await;
        assert!(
            to_world(&mut rx)
                .iter()
                .all(|(op, _)| *op == OP_SHARED_TASK_REQUEST)
        );
    }

    /// SharedTaskZoneMessaging::HandleWorldMessage (ServerOP_SharedTaskAcceptNewTask) ends with
    /// Client::LoadClientTaskState: a member added to a shared task in progress has the steps
    /// already done at once. Before, they stayed at zero until the member zoned.
    #[tokio::test]
    async fn a_member_added_to_a_running_shared_task_has_the_steps_done() {
        let (mut s, id, _rx) = world();
        let row = |c: &[&str]| c.iter().map(|v| Some(v.as_bytes().to_vec())).collect();
        s.zone_in_connect.insert(
            id,
            crate::zone_entry::ConnectReads::shared_task_for_test(
                s.connect_seq.load(std::sync::atomic::Ordering::Relaxed),
                vec![row(&["99", "7", "1234"])],
                vec![row(&["0", "1", "0"])],
            ),
        );
        s.world_shared_task_message(OP_SHARED_TASK_ACCEPT_NEW_TASK, &accept(1234, 0))
            .await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.shared_task_id, 99);
        assert_eq!(c.tasks.active_shared_task.activity[0].done_count, 1);
    }

    /// ClientTaskState::SyncSharedTaskZoneClientDoneCountState: a shared task update sets the
    /// count of every member of the same shared task in this zone at once. Before, they waited
    /// for world's update.
    #[tokio::test]
    async fn shared_members_here_take_the_count_at_once() {
        let (mut s, id, mut rx) = world();
        s.cl(id).unwrap().requesting_shared_task = true;
        s.accept_task_at(id, 7, 0, false, Some(5)).await;
        s.cl(id).unwrap().requesting_shared_task = false;
        let _ = to_world(&mut rx);
        let task = s.tasks.get_task(7).cloned().unwrap();
        let mut c = Client::new("127.0.0.1:2".parse().unwrap(), 0, &s.rules);
        c.character_id = 22;
        c.tasks.accept_task_slot(&task, 5).unwrap();
        c.shared_task_id = 4;
        let b = s.entity.add_client(c);
        s.cl(id).unwrap().shared_task_id = 4;
        s.send_shared_task_update(id, &task, 0, 1);
        for m in [id, b] {
            assert_eq!(
                s.entity.clients[&m].tasks.active_shared_task.activity[0].done_count,
                1
            );
        }
    }

    /// A kill goes to world as an absolute count; the count only changes when world sends it back to everybody,
    /// and the last one completes the task, which lingers.
    #[tokio::test]
    async fn updates_go_through_world_and_come_back_absolute() {
        let (mut s, id, mut rx) = world();
        s.cl(id).unwrap().requesting_shared_task = true;
        s.accept_task_at(id, 7, 0, false, Some(5)).await;
        s.cl(id).unwrap().requesting_shared_task = false;
        let _ = to_world(&mut rx);
        s.update_task_activity(id, 7, 0, 1).await;
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_SHARED_TASK_UPDATE);
        assert_eq!(
            (u32_at(&w[0].1, 4), u32_at(&w[0].1, 8), u32_at(&w[0].1, 12)),
            (7, 0, 1)
        );
        assert_eq!(
            s.entity.clients[&id].tasks.active_shared_task.activity[0].done_count, 0,
            "not before world says so"
        );
        // world: the first kill
        let mut u = vec![0u8; 20];
        for (at, v) in [(0, 21), (4, 7), (8, 0), (12, 1)] {
            put(&mut u, at, v);
        }
        s.world_shared_task_message(OP_SHARED_TASK_UPDATE, &u).await;
        assert_eq!(
            s.entity.clients[&id].tasks.active_shared_task.activity[0].done_count,
            1
        );
        assert!(!s.entity.clients[&id].shared_task_update);
        // the second one finishes the task: it stays in the slot
        put(&mut u, 12, 2);
        s.world_shared_task_message(OP_SHARED_TASK_UPDATE, &u).await;
        let st = &s.entity.clients[&id].tasks.active_shared_task;
        assert_eq!((st.task_id, st.was_rewarded), (7, true));
        // IncrementDoneCount (task_client_state.cpp:904-907): a shared task says "updated" once, when the
        // activity completes. Before, it never did.
        let told = s.entity.clients[&id].outbox.iter().filter(|(op, b)| {
            *op == OP_FormattedMessage && u32_at(b, 4) == u32::from(crate::tasks::TASK_UPDATED)
        });
        assert_eq!(told.count(), 1);
        assert!(sent(&mut s, id, OP_TaskActivityComplete) >= 2);
    }

    /// The rows of a shared task that ends here are deleted through the character's write queue. Before,
    /// they were deleted past it and a save still queued wrote them again.
    #[tokio::test]
    async fn a_left_shared_task_is_deleted_behind_the_queued_saves() {
        let (mut s, id, _rx) = world();
        for purge in [false, true] {
            s.cl(id).unwrap().requesting_shared_task = true;
            s.accept_task_at(id, 7, 0, false, Some(5)).await;
            let before = s.writer.submitted(21);
            if purge {
                s.world_shared_task_message(OP_SHARED_TASK_PURGE_ALL_COMMAND, &[])
                    .await;
            } else {
                s.sync_shared_task_remove_local(id).await;
            }
            assert_eq!(s.writer.submitted(21), before + 2, "{purge}");
        }
    }

    /// A script counting an activity down stops at 0: `donecount` is unsigned. Before, -5 was kept and the
    /// save of the whole set was refused.
    #[tokio::test]
    async fn a_negative_count_stops_at_zero() {
        let (mut s, id, _rx) = world();
        let mut task = s.tasks.tasks[&7].clone();
        (task.id, task.type_) = (9, TaskType::Quest);
        s.tasks.tasks.insert(9, task);
        s.accept_task_at(id, 9, 0, false, Some(5)).await;
        s.update_task_activity(id, 9, 0, -5).await;
        let t = s.cl(id).unwrap().tasks.get_task_mut(9).unwrap();
        assert_eq!(t.activity[0].done_count, 0);
    }

    /// Leaving asks world, world's quit removes the task and tells the client.
    #[tokio::test]
    async fn quitting_goes_through_world() {
        let (mut s, id, mut rx) = world();
        s.cl(id).unwrap().requesting_shared_task = true;
        s.accept_task_at(id, 7, 0, false, Some(5)).await;
        s.cl(id).unwrap().requesting_shared_task = false;
        let _ = to_world(&mut rx);
        s.handle_shared_task_quit(id);
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_SHARED_TASK_QUIT);
        assert_eq!(s.entity.clients[&id].tasks.active_shared_task.task_id, 7);
        let mut q = vec![0u8; 12];
        put(&mut q, 0, 21);
        put(&mut q, 4, 7);
        q[8] = 1;
        s.world_shared_task_message(OP_SHARED_TASK_QUIT, &q).await;
        assert_eq!(s.entity.clients[&id].tasks.active_shared_task.task_id, 0);
        assert!(sent(&mut s, id, OP_CancelTask) >= 1);
    }

    /// The member commands carry the character and the task; the invite answer carries the name; a client
    /// without a shared task is ignored.
    #[tokio::test]
    async fn member_commands_are_relayed_to_world() {
        let (mut s, id, mut rx) = world();
        let mut cmd = vec![0u8; 72];
        put_name(&mut cmd, 8, "Bob");
        s.handle_shared_task_member_command(id, OP_SHARED_TASK_ADD_PLAYER, &cmd);
        assert!(to_world(&mut rx).is_empty(), "no shared task: nothing");
        // client_packet.cpp:16572: adding a player without a shared task is answered with the system line; the
        // other two commands (16520, 16612) are silent. Before, all three were silent.
        let said = |s: &mut Server| {
            let c = s.cl(id).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_SpecialMesg)
                .count();
            c.outbox.clear();
            n
        };
        assert_eq!(said(&mut s), 1);
        s.handle_shared_task_member_command(id, OP_SHARED_TASK_REMOVE_PLAYER, &cmd);
        s.handle_shared_task_member_command(id, OP_SHARED_TASK_MAKE_LEADER, &cmd);
        assert_eq!(said(&mut s), 0);
        s.cl(id).unwrap().requesting_shared_task = true;
        s.accept_task_at(id, 7, 0, false, Some(5)).await;
        let _ = to_world(&mut rx);
        s.handle_shared_task_member_command(id, OP_SHARED_TASK_ADD_PLAYER, &cmd);
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_SHARED_TASK_ADD_PLAYER);
        assert_eq!(
            (u32_at(&w[0].1, 0), u32_at(&w[0].1, 4), name_at(&w[0].1, 8)),
            (21, 7, "Bob".into())
        );
        let mut resp = vec![0u8; 12];
        put(&mut resp, 4, 88);
        resp[8] = 1;
        s.handle_shared_task_invite_response(id, &resp);
        let w = to_world(&mut rx);
        assert_eq!(w[0].0, OP_SHARED_TASK_INVITE_ACCEPTED_PLAYER);
        assert_eq!((u32_at(&w[0].1, 4), w[0].1[8]), (88, 1));
        assert_eq!(&w[0].1[9..14], b"Alice");
    }

    /// World's member list (cereal binary), member change and invite become the client packets.
    #[tokio::test]
    async fn world_lists_changes_and_invites_reach_the_client() {
        let (mut s, id, _rx) = world();
        let mut m = 2u64.to_le_bytes().to_vec();
        for (cid, name, lead) in [(21u32, "Alice", true), (22, "Bob", false)] {
            m.extend(cid.to_le_bytes());
            m.extend((name.len() as u64).to_le_bytes());
            m.extend(name.as_bytes());
            m.push(u8::from(lead));
        }
        let mut p = vec![0u8; 8];
        put(&mut p, 0, 21);
        put(&mut p, 4, m.len() as u32);
        p.extend(&m);
        s.world_shared_task_message(OP_SHARED_TASK_MEMBERLIST, &p)
            .await;
        let pkt = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_SharedTaskMemberList)
            .map(|(_, b)| b.clone())
            .unwrap();
        assert_eq!(u32_at(&pkt, 8), 2);
        assert_eq!(&pkt[12..18], b"Alice\0");
        assert_eq!(*pkt.last().unwrap(), 0, "Bob is no leader");
        // a member change: removed 0 in the packet means removed
        let mut c = vec![0u8; 76];
        put(&mut c, 0, 21);
        c[8] = 1;
        put_name(&mut c, 9, "Bob");
        s.world_shared_task_message(OP_SHARED_TASK_MEMBER_CHANGE, &c)
            .await;
        let pkt = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_SharedTaskMemberChange)
            .map(|(_, b)| b.clone())
            .unwrap();
        assert_eq!((pkt[8], &pkt[9..13]), (0, &b"Bob\0"[..]));
        // an invite
        let mut i = vec![0u8; 136];
        put(&mut i, 0, 21);
        put(&mut i, 4, 88);
        put_name(&mut i, 8, "A shared task");
        put_name(&mut i, 72, "Bob");
        s.world_shared_task_message(OP_SHARED_TASK_INVITE_PLAYER, &i)
            .await;
        let pkt = s
            .cl(id)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_SharedTaskInvite)
            .map(|(_, b)| b.clone())
            .unwrap();
        assert_eq!(u32_at(&pkt, 4), 88);
        assert_eq!(name_at(&pkt, 72), "Bob");
    }

    /// The shared selector: a task the level allows, a client that has one already is refused.
    #[tokio::test]
    async fn the_selector_offers_shared_tasks_and_remembers_the_offer() {
        let (mut s, id, _rx) = world();
        s.handle_task_quest_set_selector(id, 40, &[7], false);
        assert_eq!(sent(&mut s, id, OP_SharedTaskSelectWindow), 1);
        assert!(s.entity.clients[&id].tasks.can_accept_new_task(7, 40));
        // the accept opcode: {unknown, unknown, npc, task, multiplier}
        let mut a = vec![0u8; 20];
        put(&mut a, 8, 40);
        put(&mut a, 12, 7);
        s.handle_shared_task_accept(id, &a).await;
        assert!(!s.entity.clients[&id].tasks.can_accept_new_task(7, 40));
    }

    /// `Handle_OP_SharedTaskAccept` -> `CanAcceptNewTask`: the offering NPC has to be in the zone (and within 60 of the
    /// client); an offer of an NPC that is gone is dropped and world is not asked.
    #[tokio::test]
    async fn a_shared_task_offered_by_a_missing_npc_is_not_requested() {
        let (mut s, id, mut rx) = world();
        s.handle_task_quest_set_selector(id, 40, &[7], false);
        let mut a = vec![0u8; 20];
        put(&mut a, 8, 40);
        put(&mut a, 12, 7);
        s.handle_shared_task_accept(id, &a).await;
        assert!(to_world(&mut rx).is_empty(), "no NPC 40 in the zone");
        assert!(!s.entity.clients[&id].tasks.can_accept_new_task(7, 40));
    }

    /// World's text messages reach the client by name.
    #[tokio::test]
    async fn cross_zone_messages_reach_the_named_client() {
        let (mut s, id, _rx) = world();
        // CZMessage_Struct, packed
        let mut p = vec![0u8; 9 + 512 + 64];
        p[0] = 5;
        put(&mut p, 5, 15);
        p[9..14].copy_from_slice(b"Hello");
        p[521..526].copy_from_slice(b"Alice");
        s.world_cz_ww(crate::czww::OP_CZ_MESSAGE, &p).await;
        assert!(
            s.cl(id)
                .unwrap()
                .outbox
                .iter()
                .any(|(_, b)| String::from_utf8_lossy(b).contains("Hello"))
        );
        // by string id: id 8951 with one argument
        let mut q = vec![0u8; 74];
        put(&mut q, 0, 8951);
        q[4..6].copy_from_slice(&15u16.to_le_bytes());
        q[6..11].copy_from_slice(b"Alice");
        q.extend(b"Quest\0");
        put(&mut q, 70, 6);
        let before = s.cl(id).unwrap().outbox.len();
        s.world_cz_ww(crate::czww::OP_CZ_CLIENT_MESSAGE_STRING, &q)
            .await;
        assert!(s.cl(id).unwrap().outbox.len() > before);
    }
}
