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
            _ => {}
        }
    }
}
