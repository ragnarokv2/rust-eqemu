//! The task calls of the `eq` table that act on the quest's initiator (eq-quest-lua `task_api.rs`):
//! the reads (`QuestManager::istaskenabled`, `istaskappropriate`, `gettaskactivitydonecount`,
//! `gettaskname`) and the changes (`enabletask`, `disabletask`, `resettaskactivity`). All of them are
//! no-ops / defaults while `TaskSystem:EnableTaskSystem` is off, as in the C++.

use eq_quest_lua::{HostAction, MobOp};

use crate::Server;
use crate::quest::Action;
use crate::task_manager::unlock_activities_internal;
use crate::tasks::{ActivityState, ClientTaskInformation, ClientTaskState, TaskType};

impl Server {
    fn task_system_on(&self) -> bool {
        self.rules.b("TaskSystem:EnableTaskSystem")
    }

    /// `QuestHost::mob_get` keys `IsTaskEnabled`, `IsTaskAppropriate`, `TaskActivityDoneCount`
    pub(crate) fn quest_task_get(&self, id: u16, key: &str, args: [f64; 2]) -> Option<f64> {
        let c = self.entity.clients.get(&id)?;
        if !self.task_system_on() {
            return Some(0.0);
        }
        let task = args[0] as i64 as i32;
        Some(match key {
            "IsTaskEnabled" => f64::from(u8::from(c.tasks.is_task_enabled(task))),
            "IsTaskAppropriate" => f64::from(u8::from(
                self.tasks
                    .validate_level(task as u32, self.entity.mob_ref(id)?.level),
            )),
            // Client::GetTaskActivityDoneCountFromTaskID: 0 for a task the client does not have
            "TaskActivityDoneCount" => {
                let act = usize::try_from(args[1] as i64).ok()?;
                c.tasks
                    .get_task(task as u32)
                    .and_then(|t| t.activity.get(act))
                    .map_or(0.0, |a| f64::from(a.done_count))
            }
            _ => return None,
        })
    }

    /// `mob_get` keys of the task-set calls (`QuestManager::firsttaskinset` ... `completedtasksinset`):
    /// -1 without the task system or a client where one is needed
    pub(crate) fn quest_task_set_get(&self, id: u16, key: &str, args: [f64; 2]) -> f64 {
        use crate::task_manager::MAXTASKSETS;
        if !self.task_system_on() {
            return -1.0;
        }
        let set = args[0] as i64 as i32;
        let in_set = &|f: &dyn Fn(i32) -> bool| -> f64 {
            if set <= 0 || set >= MAXTASKSETS {
                return -1.0;
            }
            self.tasks.task_set(set).iter().filter(|&&t| f(t)).count() as f64
        };
        match key {
            "FirstTaskInSet" => f64::from(self.tasks.first_task_in_set(set)),
            "LastTaskInSet" => f64::from(self.tasks.last_task_in_set(set)),
            // ClientTaskState::TaskTimeLeft: -1 for a task the client is not on or one without a duration
            "TaskTimeLeft" => {
                let Some(c) = self.entity.clients.get(&id) else {
                    return -1.0;
                };
                let tid = args[0] as i64 as u32;
                let t = &c.tasks;
                let accepted = if t.active_task.task_id == tid {
                    t.active_task.accepted_time
                } else if t.active_shared_task.task_id == tid {
                    t.active_shared_task.accepted_time
                } else if let Some(q) = t.active_quests.iter().find(|q| q.task_id == tid) {
                    q.accepted_time
                } else {
                    return -1.0;
                };
                match self.tasks.get_task(tid) {
                    Some(k) if k.duration != 0 => (i64::from(accepted) + i64::from(k.duration)
                        - crate::unix_now())
                    .max(0) as f64,
                    _ => -1.0,
                }
            }
            "NextTaskInSet" => f64::from(self.tasks.next_task_in_set(set, args[1] as i64 as i32)),
            _ => {
                let Some(c) = self.entity.clients.get(&id) else {
                    return -1.0;
                };
                match key {
                    // ClientTaskState::EnabledTaskCount walks both sorted lists: the same as the
                    // count of set entries the client has enabled
                    "EnabledTaskCount" => {
                        in_set(&|t| c.tasks.enabled_tasks.binary_search(&t).is_ok())
                    }
                    "ActiveTasksInSet" => in_set(&|t| t > 0 && c.tasks.is_task_active(t as u32)),
                    _ => in_set(&|t| t >= 0 && c.tasks.is_task_completed(t as u32)),
                }
            }
        }
    }

    /// `TaskManager::GetTaskName`
    pub(crate) fn quest_task_name(&self, task_id: u32) -> String {
        if self.task_system_on() {
            self.tasks.get_task_name(task_id)
        } else {
            String::new()
        }
    }

    /// `MobOp::Set` keys `EnableTask`, `DisableTask`, `ResetTaskActivity`
    pub(crate) async fn quest_task_set(&mut self, id: u16, key: &str, a: [f64; 4]) {
        if !self.task_system_on() || !self.entity.clients.contains_key(&id) {
            return;
        }
        let task = a[0] as i64 as u32;
        match key {
            "EnableTask" => self.enable_task(id, task).await,
            "DisableTask" => self.disable_task(id, task).await,
            "ResetTaskActivity" => self.reset_task_activity(id, task, a[1] as i64 as i32).await,
            // a = [set, the NPC's entity id, ignore_cooldown]
            "UncompleteTask" => {
                let cid = self.entity.clients[&id].character_id;
                let tbl = self.db.t("completed_tasks");
                if let Ok(mut conn) = self.db.conn().await {
                    crate::db::ok(
                        eq_db_repos::repo::query_affected(
                            &mut conn,
                            &format!("DELETE FROM {tbl} WHERE charid = {cid} AND taskid = {task}"),
                        )
                        .await,
                        "uncomplete task",
                    );
                }
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.tasks.completed_tasks.retain(|t| t.task_id != task);
                }
            }
            "TaskSetSelector" => {
                self.task_set_selector(id, a[1] as u16, a[0] as i64 as i32, a[2] != 0.0)
            }
            _ => {}
        }
    }

    /// Runs a quest read with `view`, the client's task state as the script's queued changes will
    /// leave it, in place of the live one.
    pub(crate) fn with_task_view<T>(
        &mut self,
        id: u16,
        view: &mut ClientTaskState,
        f: impl FnOnce(&mut Server) -> T,
    ) -> T {
        let swap = |s: &mut Server, view: &mut ClientTaskState| {
            if let Some(c) = s.entity.clients.get_mut(&id) {
                std::mem::swap(&mut c.tasks, view);
            }
        };
        swap(self, view);
        let r = f(self);
        swap(self, view);
        r
    }

    /// Upstream changes the task state inside the script's call. Here the change is queued (it saves,
    /// rewards and raises events), so its effect on the state is worked out now, on `view`, for the
    /// script's later reads. World makes a shared task's changes, there and here.
    ///
    /// shortcut: a task with a replay or request timer is not predicted as assigned (the lockout is a
    /// database read); predict it once the timers are held in memory.
    pub(crate) fn quest_task_predict(&mut self, a: &Action) {
        if !self.task_system_on() {
            return;
        }
        match a {
            Action::AssignTask {
                client_id,
                task_id,
                enforce_level_requirement,
                ..
            } => {
                let record = self.rules.b("TaskSystem:RecordCompletedTasks");
                let Some(c) = self.entity.clients.get_mut(&(*client_id as u16)) else {
                    return;
                };
                let Some(task) = self.tasks.get_task(*task_id) else {
                    return;
                };
                let timed = task.replay_timer_seconds > 0
                    || task.request_timer_seconds > 0
                    || task.replay_timer_group > 0
                    || task.request_timer_group > 0;
                if task.type_ == TaskType::Shared
                    || timed
                    || !c.tasks.has_slot_for_task(task)
                    || (task.type_ == TaskType::Quest && c.tasks.is_task_active(*task_id))
                    || (*enforce_level_requirement && !self.tasks.validate_level(*task_id, c.level))
                    || (!task.repeatable && c.tasks.is_task_completed_client(*task_id, record))
                {
                    return;
                }
                if let Some(t) = c.tasks.accept_task_slot(task, crate::unix_now() as u32) {
                    unlock_activities_internal(task, t);
                }
            }
            Action::Do(HostAction::TaskActivity {
                client,
                task_id,
                activity_id,
                count,
            }) => self.predict_activity(*client as u16, *task_id, *activity_id as usize, *count),
            Action::Do(HostAction::MobOp {
                id,
                op: MobOp::Set { key, args },
            }) => {
                let (id, task_id) = (*id as u16, args[0] as i64 as u32);
                match *key {
                    "CompleteTask" => {
                        let goals: Vec<i32> = self.tasks.get_task(task_id).map_or(vec![], |t| {
                            t.activities.iter().map(|a| a.goal_count).collect()
                        });
                        for (activity, goal) in goals.into_iter().enumerate() {
                            self.predict_activity(id, task_id, activity, goal);
                        }
                    }
                    "ResetTaskActivity" => {
                        let activity = args[1] as i64 as usize;
                        let done = self
                            .entity
                            .clients
                            .get(&id)
                            .and_then(|c| c.tasks.get_task(task_id))
                            .and_then(|t| t.activity.get(activity))
                            .map(|a| a.done_count);
                        if let Some(done) = done {
                            self.predict_activity(id, task_id, activity, -done);
                        }
                    }
                    "FailTask" => {
                        let Some(c) = self.entity.clients.get_mut(&id) else {
                            return;
                        };
                        if task_id == 0 || c.tasks.active_shared_task.task_id == task_id {
                            return;
                        }
                        let quest = c.tasks.active_task.task_id != task_id;
                        if let Some(t) = c.tasks.get_task_mut(task_id) {
                            *t = ClientTaskInformation {
                                slot: t.slot,
                                ..Default::default()
                            };
                            c.tasks.active_task_count -= usize::from(quest);
                        }
                    }
                    "UncompleteTask" => {
                        if let Some(c) = self.entity.clients.get_mut(&id) {
                            c.tasks.completed_tasks.retain(|t| t.task_id != task_id);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// The state part of `ClientTaskState::IncrementDoneCount`, behind `UpdateTaskActivity`'s checks
    fn predict_activity(&mut self, id: u16, task_id: u32, activity: usize, count: i32) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some(task) = self.tasks.get_task(task_id) else {
            return;
        };
        let Some(goal) = task.activities.get(activity).map(|a| a.goal_count) else {
            return;
        };
        let Some(t) = c.tasks.get_task_mut(task_id) else {
            return;
        };
        let Some(a) = t.activity.get_mut(activity) else {
            return;
        };
        if a.activity_state == ActivityState::Hidden {
            return;
        }
        a.done_count = a.done_count.saturating_add(count).min(goal);
        // a shared task's count is taken here at once, its state when world answers
        if task.type_ == TaskType::Shared {
            return;
        }
        if a.done_count < goal {
            return;
        }
        a.activity_state = ActivityState::Completed;
        if unlock_activities_internal(task, t) {
            c.tasks.complete_task(task_id, 0, task);
        }
    }

    /// `TaskManager::TaskSetSelector`; the offer rules of the quest selector apply to the set's entries
    /// (the request cooldown timer is not kept: shortcut as `handle_task_quest_set_selector`)
    pub(crate) fn task_set_selector(
        &mut self,
        id: u16,
        mob_id: u16,
        set: i32,
        ignore_cooldown: bool,
    ) {
        use crate::task_manager::MAXTASKSETS;
        if set <= 0 || set >= MAXTASKSETS {
            return;
        }
        let list = self.tasks.task_set(set).to_vec();
        // a set with a shared task goes whole to the shared selector (the quest selector checks that)
        let shared = list.iter().any(|&t| {
            self.tasks
                .get_task(t as u32)
                .is_some_and(|k| k.type_ == crate::tasks::TaskType::Shared)
        });
        // a task id 0 first in the set: every task of the set is enabled for everyone
        let all = list.first() == Some(&0);
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let offers: Vec<u32> = list
            .iter()
            .skip(usize::from(all))
            .filter(|&&t| shared || all || c.tasks.is_task_enabled(t))
            .map(|&t| t as u32)
            .collect();
        if shared {
            // as the quest selector: the request's members are read from the database first (quest_process)
            self.pending_task_selectors
                .push((id, mob_id, offers, ignore_cooldown));
        } else {
            self.handle_task_quest_set_selector(id, mob_id, &offers, ignore_cooldown);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::client::Client;
    use crate::tasks::{ActivityInformation, TaskActivityType, TaskInformation, TaskType};

    /// UpdateTaskActivity, AssignTask, ResetTaskActivity, CompleteTask, UncompleteTask and FailTask act
    /// inside the call upstream, so the script's next line reads the new state. Before, every read
    /// answered with the state from before the event.
    #[tokio::test]
    async fn a_script_reads_its_own_task_changes() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        s.rules.set("TaskSystem:RecordCompletedTasks", "true");
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 21;
        c.name = b"Alice".to_vec();
        let id = s.entity.add_client(c);
        let act = |step| ActivityInformation {
            activity_type: TaskActivityType::Kill,
            goal_count: 2,
            req_activity_id: -1,
            step,
            ..Default::default()
        };
        for task_id in [8, 9] {
            s.tasks.tasks.insert(
                task_id,
                TaskInformation {
                    id: task_id,
                    type_: TaskType::Task,
                    title: "A task".into(),
                    repeatable: true,
                    duration: 600,
                    activity_count: 2,
                    activities: vec![act(1), act(2)],
                    ..Default::default()
                },
            );
        }
        let dir = std::env::temp_dir().join(format!("zz_task_view_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            r#"function event_say(e)
              local out = {}
              local function see(...) for _, v in ipairs({...}) do out[#out + 1] = tostring(v) end end
              see(eq.is_task_active(8))
              eq.assign_task(8)
              see(eq.is_task_active(8), eq.is_task_activity_active(8, 0), eq.is_task_activity_active(8, 1))
              eq.update_task_activity(8, 0, 1)
              see(eq.get_task_activity_done_count(8, 0))
              eq.reset_task_activity(8, 0)
              see(eq.get_task_activity_done_count(8, 0))
              eq.update_task_activity(8, 0, 2)
              see(eq.is_task_activity_active(8, 0), eq.is_task_activity_active(8, 1))
              e.self:CompleteTask(8)
              see(eq.is_task_active(8), eq.is_task_completed(8))
              eq.uncomplete_task(8)
              see(eq.is_task_completed(8))
              eq.assign_task(9)
              see(eq.task_time_left(9) > 590)
              eq.fail_task(9)
              eq.fail_task(0)
              see(eq.is_task_active(9))
              e.self:Message(15, "seen " .. table.concat(out, " "))
            end"#,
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
        s.quest_event_player(crate::quest::Event::Say, id, "go");
        s.quest_flush().await;
        let said = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
            .find_map(|t| {
                t.find("seen ")
                    .map(|at| t[at..].trim_end_matches('\0').to_string())
            });
        assert_eq!(
            said.as_deref(),
            Some("seen false true true false 1 0 false true false 1 0 true false")
        );
        // the queued changes then apply once: 8 done and uncompleted, 9 failed
        let t = &s.entity.clients[&id].tasks;
        assert!(!t.is_task_active(8) && !t.is_task_active(9) && !t.is_task_completed(8));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
