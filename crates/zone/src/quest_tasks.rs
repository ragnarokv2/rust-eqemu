//! The task calls of the `eq` table that act on the quest's initiator (eq-quest-lua `task_api.rs`):
//! the reads (`QuestManager::istaskenabled`, `istaskappropriate`, `gettaskactivitydonecount`,
//! `gettaskname`) and the changes (`enabletask`, `disabletask`, `resettaskactivity`). All of them are
//! no-ops / defaults while `TaskSystem:EnableTaskSystem` is off, as in the C++.

use crate::Server;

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
                    let _ = eq_db_repos::repo::query_affected(
                        &mut conn,
                        &format!("DELETE FROM {tbl} WHERE charid = {cid} AND taskid = {task}"),
                    )
                    .await;
                }
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.tasks.completed_tasks.retain(|t| t.task_id != task);
                }
            }
            "TaskSetSelector" => {
                self.prefetch_shared_task_levels(id).await;
                self.task_set_selector(id, a[1] as u16, a[0] as i64 as i32, a[2] != 0.0)
            }
            _ => {}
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
        self.handle_task_quest_set_selector(id, mob_id, &offers, ignore_cooldown);
    }
}
