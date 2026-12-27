//! Task manager and client task state handling.
//! Ported from upstream zone/task_manager.cpp and zone/task_client_state.cpp.

use std::collections::HashMap;

use eq_db_repos::repo::query_affected;
use eq_db_repos::tables::character_activities::CharacterActivities;
use eq_db_repos::tables::character_tasks::CharacterTasks;
use eq_db_repos::tables::completed_tasks::CompletedTasks;
use eq_db_repos::tables::task_activities::TaskActivities;
use eq_db_repos::tables::tasks::Tasks;
use eq_db_repos::tables::tasksets::Tasksets;
use eq_db_repos::{Cells, Entity};
use eq_rof2::ops::*;
use mysql_async::prelude::Queryable;

use crate::Server;
use crate::client::Client;
use crate::tasks::*;

#[derive(Clone, Debug, Default)]

pub struct TaskManager {
    pub tasks: HashMap<u32, TaskInformation>,
    /// The last load of the task definitions failed and none are held from an earlier one: which
    /// tasks exist is not known. A character's task is then not taken for one that "no longer
    /// exists" (whose rows are deleted at zone-in), and the load is tried again at the next zone-in.
    pub unread: bool,
    /// TaskManager::m_task_sets (set id 1..MAXTASKSETS, task ids ascending)
    pub task_sets: HashMap<u32, Vec<i32>>,
}

/// MAXTASKSETS
pub const MAXTASKSETS: i32 = 1000;

/// What LoadClientState reads, before any task data is looked at.
pub struct TaskRaw {
    pub tasks: Vec<CharacterTasks>,
    pub enabled: Vec<i32>,
    pub activities: Vec<CharacterActivities>,
    pub completed: Option<Vec<CompletedTasks>>,
}

impl TaskManager {
    pub fn new() -> Self {
        Self {
            tasks: HashMap::new(),
            unread: false,
            task_sets: HashMap::new(),
        }
    }

    /// `TaskManager::LoadTaskSets`
    pub async fn load_task_sets(&mut self, conn: &mut impl Queryable, db: &crate::db::Db) {
        self.task_sets.clear();
        let rows = db
            .repo::<Tasksets>()
            .get_where(
                conn,
                &format!("`id` > 0 AND `id` < {MAXTASKSETS} AND `taskid` >= 0 ORDER BY `id`, `taskid` ASC"),
            )
            .await
            .unwrap_or_default();
        for r in rows {
            self.task_sets
                .entry(r.id)
                .or_default()
                .push(r.taskid as i32);
        }
    }

    /// The set as `m_task_sets[set]` (empty for an id outside 1..MAXTASKSETS: the callers check the range)
    pub fn task_set(&self, set: i32) -> &[i32] {
        self.task_sets.get(&(set as u32)).map_or(&[], Vec::as_slice)
    }

    /// `TaskManager::FirstTaskInSet`
    pub fn first_task_in_set(&self, set: i32) -> i32 {
        if set <= 0 || set >= MAXTASKSETS {
            return 0;
        }
        self.task_set(set)
            .iter()
            .copied()
            .find(|&t| t > 0)
            .unwrap_or(0)
    }

    /// `TaskManager::LastTaskInSet`
    pub fn last_task_in_set(&self, set: i32) -> i32 {
        if set <= 0 || set >= MAXTASKSETS {
            return 0;
        }
        self.task_set(set).last().copied().unwrap_or(0)
    }

    /// `TaskManager::NextTaskInSet`
    pub fn next_task_in_set(&self, set: i32, task_id: i32) -> i32 {
        if set <= 0 || set >= MAXTASKSETS {
            return 0;
        }
        self.task_set(set)
            .iter()
            .copied()
            .find(|&t| t > task_id)
            .unwrap_or(0)
    }

    pub fn get_task(&self, task_id: u32) -> Option<&TaskInformation> {
        self.tasks.get(&task_id)
    }

    pub fn get_task_name(&self, task_id: u32) -> String {
        self.tasks
            .get(&task_id)
            .map(|t| t.title.clone())
            .unwrap_or_default()
    }

    pub fn is_task_repeatable(&self, task_id: u32) -> bool {
        self.tasks.get(&task_id).is_some_and(|t| t.repeatable)
    }

    pub fn validate_level(&self, task_id: u32, player_level: u8) -> bool {
        let Some(t) = self.tasks.get(&task_id) else {
            return false;
        };
        if t.min_level > 0 && player_level < t.min_level {
            return false;
        }
        if t.max_level > 0 && player_level > t.max_level {
            return false;
        }
        true
    }

    pub async fn load_tasks(&mut self, db: &crate::db::Db) -> Result<(), String> {
        let r = async {
            let mut conn = db.conn().await.map_err(|e| e.to_string())?;
            self.load_tasks_conn(&mut conn, db).await
        }
        .await;
        // a failed load leaves the definitions of the load before it in place (`load_tasks_conn`)
        self.unread = r.is_err() && self.tasks.is_empty();
        if let Err(e) = &r {
            crate::log!(Error, "The task definitions could not be loaded: {e}");
        }
        r
    }

    pub async fn load_tasks_conn(
        &mut self,
        conn: &mut impl Queryable,
        db: &crate::db::Db,
    ) -> Result<(), String> {
        let tasks_repo = db.repo::<Tasks>();
        let act_repo = db.repo::<TaskActivities>();

        let db_tasks = tasks_repo
            .get_enabled_tasks(conn)
            .await
            .map_err(|e| format!("get_enabled_tasks: {e}"))?;

        let task_ids: Vec<u32> = db_tasks.iter().map(|t| t.id).collect();
        let db_activities = act_repo
            .get_activities_by_task_ids(conn, &task_ids)
            .await
            .map_err(|e| format!("get_activities_by_task_ids: {e}"))?;

        let mut acts_by_task: HashMap<u32, Vec<TaskActivities>> = HashMap::new();
        for a in db_activities {
            acts_by_task.entry(a.taskid).or_default().push(a);
        }

        self.tasks.clear();

        for dt in db_tasks {
            let mut info = TaskInformation {
                id: dt.id,
                type_: TaskType::from_u32(dt.r#type as u32),
                duration: dt.duration,
                duration_code: DurationCode::from_u32(dt.duration_code as u32),
                title: dt.title,
                description: dt.description,
                reward: dt.reward_text,
                item_link: String::new(),
                reward_shown: String::new(),
                completion_emote: dt.completion_emote,
                reward_id_list: dt.reward_id_list,
                cash_reward: dt.cash_reward,
                experience_reward: dt.exp_reward,
                faction_reward: dt.faction_reward,
                faction_amount: dt.faction_amount,
                reward_method: TaskMethodType::from_u32(dt.reward_method as u32),
                reward_points: dt.reward_points,
                reward_point_type: dt.reward_point_type,
                activity_count: 0,
                min_level: dt.min_level,
                max_level: dt.max_level,
                repeatable: dt.repeatable != 0,
                replay_timer_group: dt.replay_timer_group,
                replay_timer_seconds: dt.replay_timer_seconds,
                request_timer_group: dt.request_timer_group,
                request_timer_seconds: dt.request_timer_seconds,
                activities: Vec::new(),
                selector_ids: Vec::new(),
                selector_step: i32::MAX,
            };

            if let Some(acts) = acts_by_task.remove(&dt.id) {
                for a in acts {
                    if info.activities.len() >= MAXACTIVITIESPERTASK {
                        break;
                    }
                    let activity_id = info.activities.len();
                    let mut act_info = ActivityInformation {
                        req_activity_id: a.req_activity_id,
                        step: a.step,
                        activity_type: TaskActivityType::from_i32(a.activitytype.into()),
                        target_name: a.target_name,
                        item_list: a.item_list,
                        skill_list: a.skill_list,
                        spell_list: a.spell_list,
                        description_override: a.description_override,
                        skill_id: -1,
                        spell_id: 0,
                        goal_method: TaskMethodType::from_u32(a.goalmethod),
                        goal_count: a.goalcount,
                        npc_match_list: a.npc_match_list,
                        item_id_list: a.item_id_list,
                        dz_switch_id: a.dz_switch_id,
                        min_x: a.min_x,
                        min_y: a.min_y,
                        min_z: a.min_z,
                        max_x: a.max_x,
                        max_y: a.max_y,
                        max_z: a.max_z,
                        zone_ids: Vec::new(),
                        zones: a.zones.clone(),
                        zone_version: a.zone_version.max(-1),
                        optional: a.optional != 0,
                        list_group: a.list_group,
                        has_area: false,
                    };

                    if (act_info.max_x - act_info.min_x).abs() > 0.0
                        && (act_info.max_y - act_info.min_y).abs() > 0.0
                        && (act_info.max_z - act_info.min_z).abs() > 0.0
                    {
                        act_info.has_area = true;
                    }

                    for part in a.zones.split(';') {
                        if let Ok(zid) = part.trim().parse::<i32>() {
                            act_info.zone_ids.push(zid);
                        }
                    }

                    if act_info.req_activity_id < 0 && act_info.step <= info.selector_step {
                        if act_info.step < info.selector_step {
                            info.selector_step = act_info.step;
                            info.selector_ids.clear();
                        }
                        info.selector_ids.push(activity_id);
                    }

                    info.activities.push(act_info);
                }
            }

            info.activity_count = info.activities.len();
            self.tasks.insert(dt.id, info);
        }

        self.load_task_sets(conn, db).await;
        Ok(())
    }

    pub async fn load_client_state(
        &self,
        db: &crate::db::Db,
        character_id: u32,
        cts: &mut ClientTaskState,
        record_completed: bool,
    ) -> Result<(), String> {
        let mut conn = db.conn().await.map_err(|e| e.to_string())?;
        self.load_client_state_conn(&mut conn, db, character_id, cts, record_completed)
            .await
    }

    /// The reads of LoadClientState (they need no task data): they can run on a task of their own.
    pub async fn read_client_state_raw(
        conn: &mut impl Queryable,
        db: &crate::db::Db,
        character_id: u32,
        record_completed: bool,
    ) -> Result<TaskRaw, String> {
        let ct_repo = db.repo::<CharacterTasks>();
        let ca_repo = db.repo::<CharacterActivities>();
        let comp_repo = db.repo::<CompletedTasks>();
        let tasks = ct_repo
            .get_character_tasks(conn, character_id)
            .await
            .map_err(|e| format!("get_character_tasks: {e}"))?;
        // character_enabledtasks (the C++ reads it at the end of LoadClientState)
        let mut enabled = vec![];
        {
            let sql = format!(
                "SELECT `taskid` FROM {} WHERE `charid` = {character_id} AND `taskid` > 0 ORDER BY `taskid` ASC",
                db.t("character_enabledtasks")
            );
            // read wide: an out-of-range value in the column made the i32 conversion panic (found by the
            // database fuzz); such a row is skipped
            if let Ok(rows) = conn.query::<i64, _>(sql).await {
                enabled = rows
                    .into_iter()
                    .filter_map(|v| i32::try_from(v).ok())
                    .collect();
            }
        }
        let sql = format!(
            "SELECT {} FROM {} WHERE `charid` = {character_id} ORDER BY `taskid` ASC, `activityid` ASC",
            ca_repo.columns_raw(),
            ca_repo.table_name()
        );
        let rows = eq_db_repos::repo::query_raw(conn, &sql)
            .await
            .map_err(|e| format!("character_activities query: {e}"))?;
        let activities: Vec<CharacterActivities> = rows
            .iter()
            .map(|r| CharacterActivities::from_row(&Cells(r)))
            .collect();
        let mut completed = None;
        if record_completed {
            let sql = format!(
                "SELECT {} FROM {} WHERE `charid` = {character_id} ORDER BY `completedtime` ASC, `taskid` ASC, `activityid` ASC",
                comp_repo.columns_raw(),
                comp_repo.table_name()
            );
            if let Ok(rows) = eq_db_repos::repo::query_raw(conn, &sql).await {
                completed = Some(
                    rows.iter()
                        .map(|r| CompletedTasks::from_row(&Cells(r)))
                        .collect::<Vec<CompletedTasks>>(),
                );
            }
        }
        Ok(TaskRaw {
            tasks,
            enabled,
            activities,
            completed,
        })
    }

    /// The build half of LoadClientState, no database. Returns the ids of the tasks the character
    /// has that no longer exist or sit in a slot that is taken: their rows are to be deleted.
    pub fn build_client_state(&self, raw: TaskRaw, cts: &mut ClientTaskState) -> Vec<u32> {
        *cts = ClientTaskState::new();
        let TaskRaw {
            tasks: character_tasks,
            enabled,
            activities: character_activities,
            completed,
        } = raw;
        let mut remove = Vec::new();

        for ct in character_tasks {
            let task_id = ct.taskid;
            let slot = ct.slot as usize;
            let Some(task) = self.tasks.get(&task_id) else {
                remove.push(task_id);
                continue;
            };

            let type_ = task.type_;
            let Some(task_info) = cts.get_client_task_info_mut(type_, slot) else {
                continue;
            };

            if task_info.task_id != TASKSLOTEMPTY {
                remove.push(task_id);
                continue;
            }

            task_info.task_id = task_id;
            task_info.accepted_time = ct.acceptedtime;
            task_info.updated = false;
            task_info.was_rewarded = ct.was_rewarded != 0;

            for (i, act) in task_info.activity.iter_mut().enumerate() {
                act.activity_id = if i < task.activity_count {
                    i as i32
                } else {
                    -1
                };
            }

            if type_ == TaskType::Quest {
                cts.active_task_count += 1;
            }
        }

        cts.enabled_tasks = enabled;

        for ca in character_activities {
            let task_id = ca.taskid;
            let act_id = ca.activityid as usize;
            if act_id >= MAXACTIVITIESPERTASK {
                continue;
            }

            let task_info = if cts.active_task.task_id == task_id {
                Some(&mut cts.active_task)
            } else if cts.active_shared_task.task_id == task_id {
                Some(&mut cts.active_shared_task)
            } else {
                cts.active_quests.iter_mut().find(|q| q.task_id == task_id)
            };

            let Some(task_info) = task_info else {
                continue;
            };

            task_info.activity[act_id].activity_id = act_id as i32;
            task_info.activity[act_id].done_count = ca.donecount as i32;
            task_info.activity[act_id].activity_state = if ca.completed != 0 {
                ActivityState::Completed
            } else {
                ActivityState::Hidden
            };
            task_info.activity[act_id].updated = false;
        }

        if let Some(comp_rows) = completed {
            let mut cur_cti: Option<CompletedTaskInformation> = None;
            for row in comp_rows {
                let task_id = row.taskid;
                let completed_time = row.completedtime;
                let activity_id = row.activityid;

                if let Some(ref mut cur) = cur_cti
                    && (cur.task_id != task_id || cur.completed_time != completed_time)
                {
                    cts.completed_tasks.push(cur_cti.take().unwrap());
                }

                if cur_cti.is_none() {
                    cur_cti = Some(CompletedTaskInformation {
                        task_id,
                        completed_time,
                        activity_done: [false; MAXACTIVITIESPERTASK],
                    });
                }

                if let Some(ref mut cur) = cur_cti {
                    if activity_id < 0 {
                        if let Some(t) = self.tasks.get(&task_id) {
                            for i in 0..t.activity_count {
                                if !t.activities[i].optional {
                                    cur.activity_done[i] = true;
                                }
                            }
                        }
                    } else if (activity_id as usize) < MAXACTIVITIESPERTASK {
                        cur.activity_done[activity_id as usize] = true;
                    }
                }
            }

            if let Some(cur) = cur_cti {
                cts.completed_tasks.push(cur);
            }
            cts.last_completed_task_loaded = cts.completed_tasks.len();
        }

        // Unlock active elements
        if cts.active_task.task_id != TASKSLOTEMPTY
            && let Some(task) = self.tasks.get(&cts.active_task.task_id)
        {
            let _ = unlock_activities_internal(task, &mut cts.active_task);
        }
        for q in cts.active_quests.iter_mut() {
            if q.task_id != TASKSLOTEMPTY
                && let Some(task) = self.tasks.get(&q.task_id)
            {
                let _ = unlock_activities_internal(task, q);
            }
        }

        cts.has_explore_task = has_explore_task_check(cts, self);

        // Fixed vs C++: when the definitions could not be loaded, which tasks exist is not known and
        // no row is deleted for a task that "no longer exists"
        if self.unread {
            remove.clear();
        }
        remove
    }

    /// The rows of tasks `build_client_state` refused.
    pub async fn delete_client_tasks(
        conn: &mut impl Queryable,
        db: &crate::db::Db,
        character_id: u32,
        remove: &[u32],
    ) -> crate::db::R<()> {
        if remove.is_empty() {
            return Ok(());
        }
        let ids_str = remove
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let ct_table = db.t("character_tasks");
        let ca_table = db.t("character_activities");
        query_affected(
            conn,
            &format!(
                "DELETE FROM {ct_table} WHERE charid = {character_id} AND taskid IN ({ids_str})"
            ),
        )
        .await?;
        query_affected(
            conn,
            &format!(
                "DELETE FROM {ca_table} WHERE charid = {character_id} AND taskid IN ({ids_str})"
            ),
        )
        .await?;
        Ok(())
    }

    /// [`Self::delete_client_tasks`] as a job of the save queue: both deletes or neither, and a failure is
    /// counted so the job runs again.
    pub async fn queued_delete_client_tasks(db: &crate::db::Db, character_id: u32, remove: &[u32]) {
        let r: crate::db::R<()> = async {
            let mut c = db.conn().await?;
            let mut opts = mysql_async::TxOpts::default();
            opts.with_isolation_level(mysql_async::IsolationLevel::ReadCommitted);
            let mut tx = c.start_transaction(opts).await?;
            Self::delete_client_tasks(&mut tx, db, character_id, remove).await?;
            tx.commit().await
        }
        .await;
        crate::db::ok(r, "DeleteClientTasks");
    }

    pub async fn load_client_state_conn(
        &self,
        conn: &mut impl Queryable,
        db: &crate::db::Db,
        character_id: u32,
        cts: &mut ClientTaskState,
        record_completed: bool,
    ) -> Result<(), String> {
        let raw = Self::read_client_state_raw(conn, db, character_id, record_completed).await?;
        let remove = self.build_client_state(raw, cts);
        let deleted = Self::delete_client_tasks(conn, db, character_id, &remove).await;
        crate::db::ok(deleted, "DeleteClientTasks");
        Ok(())
    }

    /// The statements of ClientTaskState::SaveClientState, in order; the updated flags are cleared
    /// as the C++ clears them after each write (the caller runs the statements).
    pub fn client_state_sql(
        &self,
        db: &crate::db::Db,
        character_id: u32,
        cts: &mut ClientTaskState,
        record_completed: bool,
        record_optional: bool,
    ) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let ct_table = db.t("character_tasks");
        let ca_table = db.t("character_activities");
        let comp_table = db.t("completed_tasks");

        let mut all_tasks = Vec::new();
        if cts.active_task.task_id != TASKSLOTEMPTY {
            all_tasks.push(&mut cts.active_task);
        }
        // the shared task has its rows too (type 1, slot 0), kept in step with world's at zone-in
        if cts.active_shared_task.task_id != TASKSLOTEMPTY {
            all_tasks.push(&mut cts.active_shared_task);
        }
        for q in cts.active_quests.iter_mut() {
            if q.task_id != TASKSLOTEMPTY {
                all_tasks.push(q);
            }
        }

        for task_info in all_tasks {
            let task_id = task_info.task_id;
            let Some(task_data) = self.tasks.get(&task_id) else {
                continue;
            };

            if task_info.updated {
                let sql = format!(
                    "REPLACE INTO {ct_table} (charid, taskid, slot, type, acceptedtime, was_rewarded) VALUES ({}, {}, {}, {}, {}, {})",
                    character_id,
                    task_id,
                    task_info.slot,
                    task_data.type_ as u32,
                    task_info.accepted_time,
                    if task_info.was_rewarded { 1 } else { 0 }
                );
                out.push(sql);
                task_info.updated = false;
            }

            let mut values = Vec::new();
            for (act_idx, ca) in task_info
                .activity
                .iter_mut()
                .enumerate()
                .take(task_data.activity_count)
            {
                if ca.updated {
                    let completed = if ca.activity_state == ActivityState::Completed {
                        1
                    } else {
                        0
                    };
                    values.push(format!(
                        "({}, {}, {}, {}, {})",
                        character_id, task_id, act_idx, ca.done_count, completed
                    ));
                    ca.updated = false;
                }
            }

            if !values.is_empty() {
                let joined = values.join(", ");
                let sql = format!(
                    "REPLACE INTO {ca_table} (charid, taskid, activityid, donecount, completed) VALUES {joined}"
                );
                out.push(sql);
            }
        }

        if record_completed && cts.last_completed_task_loaded < cts.completed_tasks.len() {
            for comp in &cts.completed_tasks[cts.last_completed_task_loaded..] {
                let task_id = comp.task_id;
                let Some(task_data) = self.tasks.get(&task_id) else {
                    continue;
                };

                let sql = format!(
                    "REPLACE INTO {comp_table} (charid, completedtime, taskid, activityid) VALUES ({}, {}, {}, -1)",
                    character_id, comp.completed_time, task_id
                );
                out.push(sql);

                if record_optional {
                    for act_id in 0..task_data.activity_count {
                        if task_data.activities[act_id].optional && comp.activity_done[act_id] {
                            let sql = format!(
                                "REPLACE INTO {comp_table} (charid, completedtime, taskid, activityid) VALUES ({}, {}, {}, {})",
                                character_id, comp.completed_time, task_id, act_id
                            );
                            out.push(sql);
                        }
                    }
                }
            }
            cts.last_completed_task_loaded = cts.completed_tasks.len();
        }

        out
    }

    pub fn build_task_description(
        &self,
        task: &TaskInformation,
        slot: usize,
        start_time: u32,
        bring_up_task_journal: bool,
    ) -> Vec<u8> {
        let mut buf = TaskBuffer::with_capacity(256);

        // Header: 17 bytes
        buf.write_u32(slot as u32);
        buf.write_u32(task.id);
        buf.write_u8(if bring_up_task_journal { 1 } else { 0 });
        buf.write_u32(task.type_ as u32);
        // the radiant (4) and ebon (5) crystals are DoN rewards: their type in the header, their points in the
        // trailer (ALT_CURRENCY_ID_RADIANT / ALT_CURRENCY_ID_EBON)
        let is_don = matches!(task.reward_point_type, 4 | 5);
        buf.write_u32(if is_don {
            task.reward_point_type as u32
        } else {
            0
        });

        // title
        buf.write_string(&task.title);

        // Data1: 12 bytes
        buf.write_u32(task.duration);
        buf.write_u32(task.duration_code as u32);
        buf.write_u32(start_time);

        // description
        buf.write_string(&task.description);

        // Data2: 13 bytes
        buf.write_u8(1); // has_rewards
        buf.write_u32(task.cash_reward);
        buf.write_u32(if task.experience_reward != 0 { 1 } else { 0 });
        buf.write_u32(if task.faction_reward != 0 { 1 } else { 0 });

        // reward string
        buf.write_string(if task.reward_shown.is_empty() {
            &task.reward
        } else {
            &task.reward_shown
        });

        // item_link string
        buf.write_string(&task.item_link);

        // Trailer: 5 bytes
        buf.write_u32(if is_don { task.reward_points as u32 } else { 0 });
        buf.write_u8(0); // has_reward_selection

        buf.into_vec()
    }

    pub fn build_task_activity_short(
        &self,
        task: &TaskInformation,
        task_id: u32,
        activity_id: usize,
        slot: usize,
    ) -> Vec<u8> {
        let mut buf = TaskBuffer::with_capacity(25);
        buf.write_u32(slot as u32);
        buf.write_u32(task.type_ as u32);
        buf.write_u32(task_id);
        buf.write_u32(activity_id as u32);
        let list_group = task.activities.get(activity_id).map_or(0, |a| a.list_group);
        buf.write_u32(list_group as u32);
        buf.write_u32(0xFFFFFFFF);
        let optional = task.activities.get(activity_id).is_some_and(|a| a.optional);
        buf.write_u8(if optional { 1 } else { 0 });
        buf.into_vec()
    }

    pub fn build_task_activity_long(
        &self,
        task: &TaskInformation,
        task_id: u32,
        activity_id: usize,
        slot: usize,
        done_count: i32,
    ) -> Vec<u8> {
        let mut buf = TaskBuffer::with_capacity(128);
        buf.write_u32(slot as u32);
        buf.write_u32(task.type_ as u32);
        buf.write_u32(task_id);
        buf.write_u32(activity_id as u32);
        let list_group = task.activities.get(activity_id).map_or(0, |a| a.list_group);
        buf.write_u32(list_group as u32);

        if let Some(act) = task.activities.get(activity_id) {
            act.serialize_objective(&mut buf, done_count);
        }

        buf.into_vec()
    }

    pub fn build_completed_tasks(&self, cts: &ClientTaskState) -> Vec<u8> {
        let mut count = cts.completed_tasks.len();
        let mut first = 0;
        if count > 50 {
            first = count - 50;
            count = 50;
        }

        let mut buf = TaskBuffer::with_capacity(4 + count * 64);
        buf.write_u32(count as u32);

        for comp in &cts.completed_tasks[first..] {
            let task_id = comp.task_id;
            buf.write_u32(task_id);
            let title = self.get_task_name(task_id);
            buf.write_string(&title);
            buf.write_u32(comp.completed_time);
        }

        buf.into_vec()
    }

    pub fn build_task_activity_complete(
        &self,
        task_index: usize,
        task_type: TaskType,
        task_id: u32,
        activity_id: u32,
        task_completed: bool,
        stage_complete: bool,
    ) -> Vec<u8> {
        let mut buf = TaskBuffer::with_capacity(24);
        buf.write_u32(task_index as u32);
        buf.write_u32(task_type as u32);
        buf.write_u32(task_id);
        buf.write_u32(activity_id);
        buf.write_u32(if task_completed { 1 } else { 0 });
        buf.write_u32(if stage_complete { 1 } else { 0 });
        buf.into_vec()
    }

    pub fn build_cancel_task(&self, sequence_number: usize, task_type: TaskType) -> Vec<u8> {
        let mut buf = TaskBuffer::with_capacity(8);
        buf.write_u32(sequence_number as u32);
        buf.write_u32(task_type as u32);
        buf.into_vec()
    }

    pub fn build_task_select_window(&self, mob_entity_id: u16, task_ids: &[u32]) -> Vec<u8> {
        self.build_task_select_window_type(mob_entity_id, task_ids, TaskType::Quest)
    }

    pub fn build_task_select_window_type(
        &self,
        mob_entity_id: u16,
        task_ids: &[u32],
        task_type: TaskType,
    ) -> Vec<u8> {
        let mut buf = TaskBuffer::with_capacity(512);
        buf.write_u32(task_ids.len() as u32);
        buf.write_u32(task_type as u32);
        buf.write_u32(mob_entity_id as u32);

        for &id in task_ids {
            buf.write_u32(id);
            if let Some(task) = self.tasks.get(&id) {
                task.serialize_selector(&mut buf);
            }
        }

        buf.into_vec()
    }

    pub fn send_active_tasks_to_client(&self, client: &mut Client) {
        let mut to_send = Vec::new();
        if client.tasks.active_task.task_id != TASKSLOTEMPTY {
            to_send.push(client.tasks.active_task.clone());
        }
        if client.tasks.active_shared_task.task_id != TASKSLOTEMPTY {
            to_send.push(client.tasks.active_shared_task.clone());
        }
        for q in &client.tasks.active_quests {
            if q.task_id != TASKSLOTEMPTY {
                to_send.push(q.clone());
            }
        }
        for task_info in to_send {
            self.send_active_task_to_client(client, &task_info);
        }
    }

    pub fn send_active_task_to_client(
        &self,
        client: &mut Client,
        task_info: &ClientTaskInformation,
    ) {
        let task_id = task_info.task_id;
        let Some(task) = self.tasks.get(&task_id) else {
            return;
        };

        let desc_bytes =
            self.build_task_description(task, task_info.slot, task_info.accepted_time, false);
        client.queue(OP_TaskDescription, desc_bytes);

        for (act_id, act_state) in task_info
            .activity
            .iter()
            .enumerate()
            .take(task.activity_count)
        {
            if act_state.activity_state != ActivityState::Hidden {
                let act_bytes = self.build_task_activity_long(
                    task,
                    task_id,
                    act_id,
                    task_info.slot,
                    act_state.done_count,
                );
                client.queue(OP_TaskActivity, act_bytes);
            } else {
                let act_bytes =
                    self.build_task_activity_short(task, task_id, act_id, task_info.slot);
                client.queue(OP_TaskActivity, act_bytes);
            }
        }
    }

    pub fn send_single_active_task_to_client(
        &self,
        client: &mut Client,
        task_info: &ClientTaskInformation,
        bring_up_journal: bool,
    ) {
        let task_id = task_info.task_id;
        let Some(task) = self.tasks.get(&task_id) else {
            return;
        };

        let desc_bytes = self.build_task_description(
            task,
            task_info.slot,
            task_info.accepted_time,
            bring_up_journal,
        );
        client.queue(OP_TaskDescription, desc_bytes);

        for (act_id, act_state) in task_info
            .activity
            .iter()
            .enumerate()
            .take(task.activity_count)
        {
            if act_state.activity_state != ActivityState::Hidden {
                let act_bytes = self.build_task_activity_long(
                    task,
                    task_id,
                    act_id,
                    task_info.slot,
                    act_state.done_count,
                );
                client.queue(OP_TaskActivity, act_bytes);
            } else {
                let act_bytes =
                    self.build_task_activity_short(task, task_id, act_id, task_info.slot);
                client.queue(OP_TaskActivity, act_bytes);
            }
        }
    }

    pub fn send_completed_tasks_to_client(&self, client: &mut Client) {
        let bytes = self.build_completed_tasks(&client.tasks);
        client.queue(OP_CompletedTasks, bytes);
    }
}

pub fn unlock_activities_internal(
    task: &TaskInformation,
    client_task: &mut ClientTaskInformation,
) -> bool {
    let res = get_active_elements(&task.activities, &client_task.activity);
    for act_id in res.active {
        let ca = &mut client_task.activity[act_id];
        if ca.activity_state == ActivityState::Hidden {
            ca.activity_state = ActivityState::Active;
            ca.updated = true;
        }
    }
    res.is_task_complete
}

pub fn has_explore_task_check(cts: &ClientTaskState, tm: &TaskManager) -> bool {
    let check_task = |t_info: &ClientTaskInformation| -> bool {
        if t_info.task_id == TASKSLOTEMPTY {
            return false;
        }
        let Some(task) = tm.get_task(t_info.task_id) else {
            return false;
        };
        for (i, act) in task.activities.iter().enumerate() {
            if act.activity_type == TaskActivityType::Explore
                && t_info.activity[i].activity_state == ActivityState::Active
            {
                return true;
            }
        }
        false
    };

    if check_task(&cts.active_task) {
        return true;
    }
    if check_task(&cts.active_shared_task) {
        return true;
    }
    for q in &cts.active_quests {
        if check_task(q) {
            return true;
        }
    }
    false
}

/// The mob of a `TaskUpdateFilter` (`filter.mob`, and `filter.pos` when `use_pos`): the NPC type id, the name
/// and clean name the match lists are read against, and the place an area is checked at (None: the client's)
pub(crate) struct TaskMob {
    pub type_id: u32,
    pub name: String,
    pub clean: String,
    pub pos: Option<[f32; 3]>,
}

impl Server {
    /// The end of `ClientTaskState::UpdateTasks`: each activity `CanUpdate` let through raises
    /// EVENT_TASK_BEFORE_UPDATE, which vetoes it by returning non-zero, then counts; with
    /// `TaskSystem:UpdateOneElementPerTask` only one counts per task. Returns the largest count taken.
    pub(crate) async fn apply_task_updates(
        &mut self,
        client_id: u16,
        updates: &[(u32, usize, i32)],
        count: i32,
    ) -> i32 {
        let one = self.rules.b("TaskSystem:UpdateOneElementPerTask");
        let mut updated = std::collections::HashSet::new();
        let mut max_taken = 0;
        for &(task_id, act_id, take) in updates {
            if one && updated.contains(&task_id) {
                continue;
            }
            let data = format!("{count} {act_id} {task_id}");
            if self.quest_event_player(crate::quest::Event::TaskBeforeUpdate, client_id, &data) != 0
            {
                continue;
            }
            updated.insert(task_id);
            max_taken = max_taken.max(take);
            self.update_task_activity(client_id, task_id, act_id, count)
                .await;
        }
        max_taken
    }

    pub async fn load_tasks(&mut self) -> Result<(), String> {
        let r = self.tasks.load_tasks(&self.db).await;
        self.task_reward_links().await;
        r
    }

    /// The reward links of TaskManager::SendActiveTaskDescription, made once as the C++ caches `item_link`: the
    /// first reward item's task-use link; for a reward in an alternate currency (not the DoN crystals) the
    /// currency item's link and the text "Name (points)"
    pub(crate) async fn task_reward_links(&mut self) {
        let first_item = |t: &TaskInformation| -> u32 {
            t.reward_id_list
                .split('|')
                .next()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(0)
        };
        let ids: Vec<u32> = self
            .tasks
            .tasks
            .values()
            .filter(|t| t.item_link.is_empty())
            .map(first_item)
            .filter(|&i| i != 0)
            .collect();
        let currency = self.tasks.tasks.values().any(|t| {
            t.reward_point_type > 0 && t.reward_points > 0 && !matches!(t.reward_point_type, 4 | 5)
        });
        let currencies = if currency {
            self.alt_currencies().await
        } else {
            vec![]
        };
        let mut all = ids;
        all.extend(currencies.iter().map(|&(_, item)| item));
        if all.is_empty() {
            return;
        }
        self.load_items(all).await;
        let task_ids: Vec<u32> = self.tasks.tasks.keys().copied().collect();
        for id in task_ids {
            let Some(t) = self.tasks.tasks.get(&id) else {
                continue;
            };
            let (item, ty, points) = (first_item(t), t.reward_point_type, t.reward_points);
            let link = (t.item_link.is_empty() && item != 0)
                .then(|| self.get_item(item))
                .flatten()
                .map(|d| crate::inventory::item_link_task(&d, None));
            let shown = (ty > 0 && points > 0 && !matches!(ty, 4 | 5))
                .then(|| currencies.iter().find(|(c, _)| *c as i32 == ty))
                .flatten()
                .and_then(|&(_, ci)| self.get_item(ci))
                .map(|d| {
                    use crate::item_data::ItemDataExt;
                    let text = format!("{} ({points})", d.name());
                    (crate::inventory::item_link_task(&d, Some(&text)), text)
                });
            let Some(t) = self.tasks.tasks.get_mut(&id) else {
                continue;
            };
            if let Some(l) = link {
                t.item_link = l;
            }
            if let Some((l, text)) = shown {
                t.item_link = l;
                t.reward_shown = text;
            }
        }
    }

    /// `Client::HasTaskRequestCooldownTimer`: a GM never has one (and is told so).
    pub(crate) fn has_task_request_cooldown(&mut self, id: u16) -> bool {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        if c.task_request_timer.check() {
            c.task_request_timer.disable();
        }
        if c.get_gm() {
            c.message(
                crate::worldserver::chat::WHITE,
                "Your GM flag prevents you from having a task request cooldown.",
            );
        }
        !c.get_gm() && c.task_request_timer.enabled()
    }

    /// `Client::SendTaskRequestCooldownTimerMessage`: "you can't request another task for N minutes and
    /// S seconds".
    pub(crate) fn send_task_request_cooldown_message(&mut self, id: u16) {
        const TASK_REQUEST_COOLDOWN_TIMER: u32 = 6011;
        if !self.has_task_request_cooldown(id) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let seconds = c.task_request_timer.remaining() / 1000;
        let name = c.name.clone();
        c.message_string_args(
            crate::worldserver::chat::YELLOW,
            TASK_REQUEST_COOLDOWN_TIMER,
            &[
                b".",
                b".",
                &name,
                (seconds / 60).to_string().as_bytes(),
                (seconds % 60).to_string().as_bytes(),
            ],
        );
    }

    /// `Client::StartTaskRequestCooldownTimer`: `TaskSystem:RequestCooldownTimerSeconds`, and the client is told
    /// (`OP_TaskRequestTimer`, milliseconds).
    pub(crate) fn start_task_request_cooldown(&mut self, id: u16) {
        let ms = (self
            .rules
            .i("TaskSystem:RequestCooldownTimerSeconds")
            .max(0) as u32)
            .saturating_mul(1000);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.task_request_timer.start(ms.max(1));
        c.queue(OP_TaskRequestTimer, ms.to_le_bytes().to_vec());
    }

    pub fn handle_task_quest_set_selector(
        &mut self,
        client_id: u16,
        mob_id: u16,
        tasks: &[u32],
        ignore_cooldown: bool,
    ) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        if !ignore_cooldown && self.has_task_request_cooldown(client_id) {
            self.send_task_request_cooldown_message(client_id);
            return;
        }
        // any shared task in the list sends the whole list to the shared task selector
        if tasks.iter().any(|&t| {
            self.tasks
                .get_task(t)
                .is_some_and(|k| k.type_ == TaskType::Shared)
        }) {
            self.shared_task_selector(client_id, mob_id, tasks);
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&client_id) else {
            return;
        };
        let level = c.level;
        let mut available = Vec::new();
        for &tid in tasks {
            if available.len() >= 40 {
                break;
            }
            if let Some(task) = self.tasks.get_task(tid)
                && self.tasks.validate_level(tid, level)
                && !c.tasks.is_task_active(tid)
                && c.tasks.has_slot_for_task(task)
                && (task.repeatable
                    || !c.tasks.is_task_completed_client(
                        tid,
                        self.rules.b("TaskSystem:RecordCompletedTasks"),
                    ))
            {
                available.push(tid);
            }
        }
        if available.is_empty() {
            // MessageString(Chat::Yellow, NO_TASK_OFFERS, ".", ".", the character's name)
            let name = crate::pod::cstr_u8(&c.name);
            c.message_string_args(
                crate::worldserver::chat::YELLOW,
                u32::from(crate::tasks::NO_TASK_OFFERS),
                &[b".", b".", &name],
            );
            return;
        }
        c.tasks.last_offers.clear();
        for &tid in &available {
            c.tasks.last_offers.push(TaskOffer {
                task_id: tid,
                npc_entity_id: mob_id,
            });
        }
        let pkt = self.tasks.build_task_select_window(mob_id, &available);
        c.queue(OP_TaskSelectWindow, pkt);
    }

    pub async fn handle_assign_task(
        &mut self,
        client_id: u16,
        mob_id: u16,
        task_id: u32,
        enforce_level_requirement: bool,
    ) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        self.accept_task(client_id, task_id, mob_id, enforce_level_requirement)
            .await;
    }

    pub async fn handle_accept_new_task(&mut self, client_id: u16, d: &[u8]) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") || d.len() < 12 {
            return;
        }
        let _task_type = u32::from_le_bytes(d[0..4].try_into().unwrap());
        let task_id = u32::from_le_bytes(d[4..8].try_into().unwrap());
        let mob_id = u32::from_le_bytes(d[8..12].try_into().unwrap());

        let Some(c) = self.entity.clients.get_mut(&client_id) else {
            return;
        };
        if task_id == 0 {
            return;
        }
        // CanAcceptNewTask: offered by this NPC, the NPC still there and within
        // MAX_TASK_SELECT_DISTANCE (60)
        let mob = u16::try_from(mob_id).ok();
        let offered = mob.is_some_and(|m| c.tasks.can_accept_new_task(task_id, m));
        c.tasks.clear_last_offers();
        let near = self.task_giver_near(client_id, mob);
        let Some(mob) = mob.filter(|_| offered && near) else {
            return;
        };
        self.accept_task(client_id, task_id, mob, false).await;
    }

    /// The giver part of `ClientTaskState::CanAcceptNewTask`: the offering mob is still there and within
    /// MAX_TASK_SELECT_DISTANCE (60) of the client. Any mob: a script's `Client:TaskSelector` offers with the
    /// client as its own giver.
    pub(crate) fn task_giver_near(&self, client_id: u16, mob: Option<u16>) -> bool {
        let Some(pos) = self.entity.clients.get(&client_id).map(|c| c.position) else {
            return false;
        };
        let giver = mob.and_then(|m| {
            (self.entity.npcs.get(&m).map(|n| n.position))
                .or_else(|| self.entity.clients.get(&m).map(|c| c.position))
        });
        giver.is_some_and(|g| {
            let (dx, dy, dz) = (pos[0] - g[0], pos[1] - g[1], pos[2] - g[2]);
            (dx * dx + dy * dy + dz * dz).sqrt() <= 60.0
        })
    }

    pub async fn accept_task(
        &mut self,
        client_id: u16,
        task_id: u32,
        mob_id: u16,
        enforce_level_requirement: bool,
    ) {
        self.accept_task_at(client_id, task_id, mob_id, enforce_level_requirement, None)
            .await;
    }

    /// `ClientTaskState::AcceptNewTask`; `accept_time` is the time world gave a shared task
    pub async fn accept_task_at(
        &mut self,
        client_id: u16,
        task_id: u32,
        mob_id: u16,
        enforce_level_requirement: bool,
        accept_time: Option<u32>,
    ) {
        let Some(task) = self.tasks.get_task(task_id).cloned() else {
            if let Some(c) = self.entity.clients.get_mut(&client_id) {
                c.message(
                    crate::worldserver::chat::RED,
                    &format!("Invalid task_id {task_id}"),
                );
            }
            return;
        };
        // a shared task is requested from world first; its answer comes back here
        if task.type_ == TaskType::Shared
            && !self.cl(client_id).is_some_and(|c| c.requesting_shared_task)
        {
            self.request_shared_task(client_id, task_id, mob_id);
            return;
        }
        let now = accept_time.unwrap_or(crate::unix_now() as u32);

        {
            let Some(c) = self.entity.clients.get_mut(&client_id) else {
                return;
            };
            if !c.tasks.has_slot_for_task(&task) {
                let name = c.name.clone();
                c.message_string_args(
                    crate::worldserver::chat::YELLOW,
                    u32::from(crate::tasks::MAX_ACTIVE_TASKS),
                    &[b".", b".", &name],
                );
                return;
            }
            // AcceptNewTask: only one of a quest task, the level, one-time tasks once
            if task.type_ == TaskType::Quest && c.tasks.is_task_active(task_id) {
                c.message(
                    crate::worldserver::chat::YELLOW,
                    "You are already working on a task for this person, you must finish it before asking for another.",
                );
                return;
            }
            if enforce_level_requirement && !self.tasks.validate_level(task_id, c.level) {
                c.message_string(
                    crate::worldserver::chat::YELLOW,
                    u32::from(crate::tasks::TASK_NOT_RIGHT_LEVEL),
                );
                return;
            }
            // C++ asks without the client (task_client_state.cpp:2081): completed shared tasks do not count here
            if !task.repeatable
                && self.rules.b("TaskSystem:RecordCompletedTasks")
                && c.tasks.is_task_completed(task_id)
            {
                return;
            }
        }
        // the solo task replay and request timers (task_timers.rs)
        if self.task_timer_lockout(client_id, &task).await {
            return;
        }
        let Some(task_snapshot) = ({
            let Some(c) = self.entity.clients.get_mut(&client_id) else {
                return;
            };
            let task_info = c.tasks.accept_task_slot(&task, now);
            let Some(task_info) = task_info else {
                return;
            };
            unlock_activities_internal(&task, task_info);
            let snapshot = task_info.clone();
            c.tasks.has_explore_task = has_explore_task_check(&c.tasks, &self.tasks);
            Some(snapshot)
        }) else {
            return;
        };

        self.add_request_timer(client_id, &task, now).await;
        if let Some(c) = self.entity.clients.get_mut(&client_id) {
            self.tasks
                // (task_client_state.cpp:2212: bring_up_task_journal is true)
                .send_single_active_task_to_client(c, &task_snapshot, true);
        }
        self.start_task_request_cooldown(client_id);
        if let Some(c) = self.entity.clients.get_mut(&client_id) {
            // MessageString(DefaultText, YOU_ASSIGNED_TASK, title) (task_client_state.cpp:2214)
            c.message_string_args(
                crate::worldserver::chat::DEFAULT_TEXT,
                crate::tasks::YOU_ASSIGNED_TASK as u32,
                &[task.title.as_bytes()],
            );
        }

        // Save state to DB (a shared task too: character_tasks follows world's tables)
        self.queue_task_state(client_id).await;

        self.pe_task_accept(client_id, mob_id, task_id, &task.title);

        // Fire events
        let tid_str = task_id.to_string();
        if mob_id != 0 {
            self.quest_event_npc(
                crate::quest::Event::TaskAccepted,
                mob_id,
                Some(crate::quest::EntRef::client(client_id as u32)),
                &tid_str,
                0,
                &[],
            );
        }
        self.quest_event_player(crate::quest::Event::TaskAccepted, client_id, &tid_str);
    }

    pub async fn handle_cancel_task(&mut self, client_id: u16, d: &[u8]) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") || d.len() < 8 {
            return;
        }
        let seq = u32::from_le_bytes(d[0..4].try_into().unwrap());
        let type_ = u32::from_le_bytes(d[4..8].try_into().unwrap());
        self.cancel_task(client_id, seq as usize, TaskType::from_u32(type_))
            .await;
    }

    pub async fn cancel_task(&mut self, client_id: u16, slot: usize, task_type: TaskType) {
        let cid = self.cl(client_id).map_or(0, |c| c.character_id);
        // a shared task is left through world, which answers with the real removal
        if task_type == TaskType::Shared
            && !self
                .cl(client_id)
                .is_some_and(|c| c.requested_shared_task_removal)
        {
            self.quit_shared_task(client_id);
            return;
        }
        let removed_task_id = {
            let Some(c) = self.entity.clients.get_mut(&client_id) else {
                return;
            };
            let tid = c.tasks.cancel_task_slot(slot, task_type);
            let pkt = self.tasks.build_cancel_task(slot, task_type);
            c.queue(OP_CancelTask, pkt);
            c.tasks.has_explore_task = has_explore_task_check(&c.tasks, &self.tasks);
            tid
        };
        if let Some(tid) = removed_task_id {
            let ct_table = self.db.t("character_tasks");
            let ca_table = self.db.t("character_activities");
            self.queue_sql(
                cid,
                format!("DELETE FROM {ct_table} WHERE charid = {cid} AND taskid = {tid}"),
            )
            .await;
            self.queue_sql(
                cid,
                format!("DELETE FROM {ca_table} WHERE charid = {cid} AND taskid = {tid}"),
            )
            .await;
        }
    }

    pub async fn update_task_activity(
        &mut self,
        client_id: u16,
        task_id: u32,
        activity_id: usize,
        count: i32,
    ) {
        let Some(task) = self.tasks.get_task(task_id).cloned() else {
            return;
        };
        // ClientTaskState::UpdateTaskActivity: the client has the task, the activity exists and is not hidden (an
        // update from world, SharedTaskIncrementDoneCount, does not ask that)
        let (Some(act), Some(c)) = (
            task.activities.get(activity_id),
            self.entity.clients.get(&client_id),
        ) else {
            return;
        };
        let open = c.tasks.get_task(task_id).is_some_and(|t| {
            c.shared_task_update
                || t.activity
                    .get(activity_id)
                    .is_some_and(|a| a.activity_state != ActivityState::Hidden)
        });
        if !open {
            return;
        }

        // a shared task update goes to world first, which tells every member
        if task.type_ == TaskType::Shared
            && !self.cl(client_id).is_some_and(|c| c.shared_task_update)
        {
            self.send_shared_task_update(client_id, &task, activity_id, count);
            return;
        }

        let (slot, type_, count, done, is_act_complete, is_task_complete) = {
            let Some(c) = self.entity.clients.get_mut(&client_id) else {
                return;
            };
            let Some(ti) = c.tasks.get_task_mut(task_id) else {
                return;
            };
            let slot = ti.slot;
            let type_ = task.type_;
            let ca = &mut ti.activity[activity_id];
            // IncrementDoneCount (task_client_state.cpp:819-820): no more than what is left
            let count = count.min(act.goal_count - ca.done_count);
            // a script may count down; `donecount` is unsigned and a negative value refuses the whole save
            ca.done_count = (ca.done_count + count).max(0);
            ca.updated = true;
            ti.updated = true;
            let done = ca.done_count;
            let is_act_complete = done >= act.goal_count;
            if is_act_complete {
                ca.activity_state = ActivityState::Completed;
            }

            // IncrementDoneCount (task_client_state.cpp:892): only an activity that reaches its goal can complete the task,
            // so an optional one's steps after a shared task's completion raise no second EVENT_TASK_COMPLETE
            let is_task_complete = is_act_complete && unlock_activities_internal(&task, ti);

            c.tasks.has_explore_task = has_explore_task_check(&c.tasks, &self.tasks);
            (slot, type_, count, done, is_act_complete, is_task_complete)
        };

        if let Some(c) = self.entity.clients.get_mut(&client_id) {
            // the live message of each increment of a non-shared task
            if type_ != TaskType::Shared {
                let msg_count = if act.activity_type == TaskActivityType::GiveCash {
                    1
                } else {
                    count
                        .min(self.rules.i("TaskSystem:MaxUpdateMessages"))
                        .max(0)
                };
                for _ in 0..msg_count {
                    c.message_string_args(
                        crate::worldserver::chat::DEFAULT_TEXT,
                        crate::tasks::TASK_UPDATED as u32,
                        &[task.title.as_bytes()],
                    );
                }
            }
            if is_act_complete {
                // IncrementDoneCount (task_client_state.cpp:904-907): a shared task's one update message
                if type_ == TaskType::Shared {
                    c.message_string_args(
                        crate::worldserver::chat::DEFAULT_TEXT,
                        crate::tasks::TASK_UPDATED as u32,
                        &[task.title.as_bytes()],
                    );
                }
                // IncrementDoneCount (task_client_state.cpp:908-911): "Task Stage Completed", then the whole task
                // again (OP_TaskDescription and every activity, the unlocked ones included)
                let complete_pkt = self.tasks.build_task_activity_complete(
                    slot,
                    type_,
                    task_id,
                    activity_id as u32,
                    true,
                    true,
                );
                c.queue(OP_TaskActivityComplete, complete_pkt);
                if let Some(ti) = c.tasks.get_task(task_id).cloned() {
                    self.tasks.send_single_active_task_to_client(c, &ti, false);
                }
            } else {
                // task_client_state.cpp:968: an updated packet for this one activity
                let pkt =
                    self.tasks
                        .build_task_activity_long(&task, task_id, activity_id, slot, done);
                c.queue(OP_TaskActivity, pkt);
            }
        }

        // EVENT_TASK_UPDATE (ClientTaskState::IncrementDoneCount): the activity's new done count, its id, the task
        let upd_str = format!("{done} {activity_id} {task_id}");
        self.quest_event_player(crate::quest::Event::TaskUpdate, client_id, &upd_str);
        // PlayerEvent::TASK_UPDATE (the activity is not done yet) / TASK_COMPLETE (the task is)
        let pe_kind = if is_task_complete {
            Some(crate::player_events::kind::TASK_COMPLETE)
        } else if !is_act_complete {
            Some(crate::player_events::kind::TASK_UPDATE)
        } else {
            None
        };
        if let Some(k) = pe_kind {
            self.pe_task_progress(
                client_id,
                k,
                task_id,
                &task.title,
                activity_id as u32,
                done as u32,
            );
        }

        // IncrementDoneCount (task_client_state.cpp:913): every finished activity is a "stage"
        // (complete_task raises the last one's, once the completion is recorded)
        if is_act_complete && !is_task_complete {
            let stage_str = format!("{task_id} {activity_id}");
            self.quest_event_player(
                crate::quest::Event::TaskStageComplete,
                client_id,
                &stage_str,
            );
        }

        if is_task_complete {
            self.complete_task(client_id, task_id, (done, activity_id))
                .await;
        } else {
            self.queue_task_state(client_id).await;
        }
    }

    /// The faction and reward point part of ClientTaskState::RewardTask: `faction_reward` alone is an NPC
    /// faction id (SetFactionLevel), with `faction_amount` a faction id and its amount (RewardFaction); the
    /// reward points go to the radiant or ebon crystals when their type is those crystals' currency
    /// (EBON_CRYSTAL 40902, RADIANT_CRYSTAL 40903), else to the alternate currency of that id, with a message.
    async fn reward_task_faction_and_points(&mut self, client_id: u16, task: &TaskInformation) {
        if task.faction_reward != 0 && task.faction_amount == 0 {
            Box::pin(self.set_faction_level(client_id, task.faction_reward, false)).await;
        } else if task.faction_reward != 0 && task.faction_amount != 0 {
            Box::pin(self.reward_faction(client_id, task.faction_reward, task.faction_amount))
                .await;
        }
        if task.reward_points <= 0 {
            return;
        }
        let points = task.reward_points as u32;
        let currencies = self.alt_currencies().await;
        let currency_of = |item: u32| {
            currencies
                .iter()
                .find(|(_, i)| *i == item)
                .map_or(0, |(id, _)| *id as i32)
        };
        let ty = task.reward_point_type;
        if ty == currency_of(40903) {
            let item = self.rules.i("Zone:RadiantCrystalItemID") as u32;
            self.add_crystal_kind(client_id, points, item, false, false)
                .await;
        } else if ty == currency_of(40902) {
            let item = self.rules.i("Zone:EbonCrystalItemID") as u32;
            self.add_crystal_kind(client_id, points, item, true, false)
                .await;
        } else if let Some(&(id, item)) = currencies.iter().find(|(id, _)| *id as i32 == ty)
            && let Some(name) = self
                .get_item(item)
                .map(|i| String::from_utf8_lossy(&crate::pod::cstr(&i.Name)).into_owned())
        {
            self.add_alt_currency(client_id, id, i64::from(points))
                .await;
            if let Some(c) = self.cl(client_id) {
                c.message(
                    crate::worldserver::chat::YELLOW,
                    &format!("You have received ({points}) {name}!"),
                );
            }
        }
    }

    /// ClientTaskState::LockSharedTask: ServerOP_SharedTaskLock (ServerSharedTaskLock_Struct {source_character_id,
    /// task_id, lock}) for the client's shared task, if it has one
    pub(crate) fn lock_shared_task(&mut self, id: u16, lock: bool) {
        let Some((cid, task_id)) = self
            .entity
            .clients
            .get(&id)
            .map(|c| (c.character_id, c.tasks.active_shared_task.task_id))
            .filter(|&(_, t)| t != TASKSLOTEMPTY)
        else {
            return;
        };
        let mut b = cid.to_le_bytes().to_vec();
        b.extend(task_id.to_le_bytes());
        b.extend([u8::from(lock), 0, 0, 0]);
        self.world.send(0x0316, &b);
    }

    /// TaskManager::EndSharedTask(client, task_id, send_fail): ServerOP_SharedTaskEnd
    /// (ServerSharedTaskEnd_Struct {character_id, task_id, dz_id 0, send_fail}); world ends it for every member
    pub(crate) fn end_shared_task(&mut self, id: u16, task_id: u32, send_fail: bool) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let mut b = cid.to_le_bytes().to_vec();
        b.extend(task_id.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend([u8::from(send_fail), 0, 0, 0]);
        self.world.send(0x0317, &b);
    }

    /// Client::RemoveClientTaskState / ClientTaskState::CancelAllTasks (before a task reload): OP_CancelTask for the
    /// task slot and the shared task slot (whatever they hold) and for each held quest, nothing removed from the
    /// tables; the slots are emptied for the state read next
    pub(crate) fn cancel_all_tasks(&mut self, id: u16) {
        let task = self.tasks.build_cancel_task(TASKSLOTTASK, TaskType::Task);
        let shared = self
            .tasks
            .build_cancel_task(TASKSLOTSHAREDTASK, TaskType::Shared);
        let quests: Vec<Vec<u8>> = self.entity.clients.get(&id).map_or(vec![], |c| {
            c.tasks
                .active_quests
                .iter()
                .enumerate()
                .filter(|(_, q)| q.task_id != TASKSLOTEMPTY)
                .map(|(i, _)| self.tasks.build_cancel_task(i, TaskType::Quest))
                .collect()
        });
        let Some(c) = self.cl(id) else { return };
        c.queue(OP_CancelTask, task);
        c.queue(OP_CancelTask, shared);
        for q in quests {
            c.queue(OP_CancelTask, q);
        }
        c.tasks = crate::tasks::ClientTaskState::new();
    }

    /// ClientTaskState::CompleteTask (Client::CompleteTask): each activity of the task gets its goal count through
    /// ClientTaskState::UpdateTaskActivity's checks (the client holds the task, the activity is not hidden), which
    /// completes the task the usual way. False for an unknown task.
    pub(crate) async fn client_complete_task(&mut self, id: u16, task_id: u32) -> bool {
        let Some(goals) = self.tasks.get_task(task_id).map(|t| {
            t.activities
                .iter()
                .map(|a| a.goal_count)
                .collect::<Vec<i32>>()
        }) else {
            return false;
        };
        for (activity_id, count) in goals.into_iter().enumerate() {
            Box::pin(self.update_task_activity(id, task_id, activity_id, count)).await;
        }
        true
    }

    /// ClientTaskState::RewardTask: the task's rewards, once (`was_rewarded`: a shared task stays in its
    /// slot and can complete again)
    pub(crate) async fn reward_task(&mut self, client_id: u16, task: &TaskInformation) {
        if self
            .cl(client_id)
            .and_then(|c| c.tasks.get_task_mut(task.id))
            .is_some_and(|t| t.was_rewarded)
        {
            return;
        }
        // Emote
        if !task.completion_emote.is_empty()
            && let Some(c) = self.cl(client_id)
        {
            c.message(crate::worldserver::chat::YELLOW, &task.completion_emote);
        }
        // Cash
        if task.cash_reward > 0 {
            let mut copper = task.cash_reward;
            let plat = copper / 1000;
            copper -= plat * 1000;
            let gold = copper / 100;
            copper -= gold * 100;
            let silver = copper / 10;
            copper -= silver * 10;
            // Client::CashReward: the coin (saved with the character), then the OP_CashReward window
            self.add_money_to_pp_update(
                client_id,
                crate::loot::Coin {
                    copper,
                    silver,
                    gold,
                    platinum: plat,
                },
                false,
            )
            .await;
            if let Some(c) = self.cl(client_id) {
                let b: Vec<u8> = [copper, silver, gold, plat]
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                c.queue(eq_rof2::ops::OP_CashReward, b);
            }
        }
        // Exp
        if task.experience_reward > 0 {
            self.client_add_exp_con(
                client_id,
                task.experience_reward as u32,
                0xFF,
                crate::death::EXP_SOURCE_TASK,
            )
            .await;
        } else if task.experience_reward < 0 {
            // a negative reward: the percent of a level's experience, held to a level: -(level * 100 + percent),
            // 101..25699 (the minimum, 101, is 1 percent at level 1)
            let pos = task.experience_reward.unsigned_abs();
            if pos > 100 && pos < 25700 {
                let max_level = (pos / 100) as u8;
                let percent = (pos - u32::from(max_level) * 100) as u8;
                let ignore = self.rules.b("TaskSystem:ExpRewardsIgnoreLevelBasedEXPMods");
                self.client_add_level_based_exp(
                    client_id,
                    percent,
                    max_level,
                    ignore,
                    crate::death::EXP_SOURCE_TASK,
                )
                .await;
            }
        }
        // Items
        if task.reward_method != TaskMethodType::Quest && !task.reward_id_list.is_empty() {
            for item_entry in task.reward_id_list.split('|') {
                let (item_id, charges) = reward_entry(item_entry);
                if item_id > 0 {
                    self.load_items(vec![item_id]).await;
                    // upstream gives an item only when it exists: stacked onto what the player has, else
                    // into a free slot (the cursor when there is none)
                    let Some(item) = self.get_item(item_id) else {
                        continue;
                    };
                    self.check_item_discoverability(client_id, item_id).await;
                    let mut inst = crate::item_instance::ItemInstance::create_base(
                        item.clone(),
                        charges,
                        &mut self.items.serials,
                    );
                    if !Box::pin(self.try_stacking_buy(client_id, &mut inst)).await {
                        let free = self.cl(client_id).map_or(-1, |c| {
                            c.items.inv.find_free_slot(
                                crate::item_data::ItemDataExt::is_class_bag(&*item),
                                true,
                                item.Size,
                                false,
                            )
                        });
                        let slot = if free < 0 {
                            crate::inventory_profile::invslot::slotCursor
                        } else {
                            free
                        };
                        self.summon_item(
                            client_id,
                            item_id,
                            charges,
                            [0; 6],
                            false,
                            slot as u16,
                            (0, 0, 0),
                        )
                        .await;
                    }
                    // YOU_HAVE_BEEN_GIVEN: "You have been given: %1."
                    if let Some(name) = self
                        .get_item(item_id)
                        .map(|i| crate::pod::cstr(&i.Name).to_vec())
                        && let Some(c) = self.cl(client_id)
                    {
                        c.message_string_args(
                            crate::worldserver::chat::YELLOW,
                            u32::from(YOU_HAVE_BEEN_GIVEN),
                            &[&name],
                        );
                    }
                }
            }
        }
        Box::pin(self.reward_task_faction_and_points(client_id, task)).await;
        // the experience is in memory only until the character is saved
        if task.experience_reward != 0 {
            Box::pin(self.client_save_character_data(client_id)).await;
        }
        // marked after the rewards, so a crash between the two pays again rather than never
        if let Some(t) = self
            .cl(client_id)
            .and_then(|c| c.tasks.get_task_mut(task.id))
        {
            t.was_rewarded = true;
            t.updated = true;
        }
    }

    /// `last`: the done count and id of the activity that completed the task, for EVENT_TASK_COMPLETE
    /// (ClientTaskState::DispatchEventTaskComplete)
    pub async fn complete_task(&mut self, client_id: u16, task_id: u32, last: (i32, usize)) {
        let Some(task) = self.tasks.get_task(task_id).cloned() else {
            return;
        };
        let cid = self.cl(client_id).map_or(0, |c| c.character_id);
        let now = crate::unix_now() as u32;
        // ClientTaskState::UnlockActivities: the completion is recorded before any script hears of it
        // (RecordCompletedTask); with KeepOneRecordPerCompletedTask (upstream writes RuleB(TasksSystem, ...), and
        // RuleB ignores the category) the earlier completions of the task go, here and in the table
        // (DeleteCompletedTaskFromDatabase). A shared task is recorded by world
        let record = self.rules.b("TaskSystem:RecordCompletedTasks");
        let keep_one = self.rules.b("TaskSystem:KeepOneRecordPerCompletedTask");
        let mut erased = 0;
        if record
            && task.type_ != TaskType::Shared
            && let Some(c) = self.entity.clients.get_mut(&client_id)
        {
            if keep_one {
                let before = c.tasks.completed_tasks.len();
                c.tasks.completed_tasks.retain(|t| t.task_id != task_id);
                erased = before - c.tasks.completed_tasks.len();
                c.tasks.last_completed_task_loaded =
                    c.tasks.last_completed_task_loaded.saturating_sub(erased);
            }
            c.tasks.record_completed_task(task_id, now);
        }
        // the finishing activity's "stage" (IncrementDoneCount)
        let stage_str = format!("{task_id} {}", last.1);
        self.quest_event_player(
            crate::quest::Event::TaskStageComplete,
            client_id,
            &stage_str,
        );
        // a solo task's replay timer starts at its completion, before the event and the rewards
        self.add_replay_timer(client_id, &task).await;

        // Fire TaskComplete event
        let complete_str = format!("{} {} {task_id}", last.0, last.1);
        let event_res =
            self.quest_event_player(crate::quest::Event::TaskComplete, client_id, &complete_str);

        // IncrementDoneCount (task_client_state.cpp:946): the task's own completion packet, before the reward
        if let Some(c) = self.entity.clients.get_mut(&client_id)
            && let Some(slot) = c.tasks.get_task(task_id).map(|t| t.slot)
        {
            let pkt = self
                .tasks
                .build_task_activity_complete(slot, task.type_, task_id, 0, true, false);
            c.queue(OP_TaskActivityComplete, pkt);
        }

        // If event returns 0, give rewards
        if event_res == 0 {
            self.reward_task(client_id, &task).await;
        }

        // a shared task lingers at the completion step; world records it and adds the timers
        if task.type_ == TaskType::Shared {
            if let Some(c) = self.entity.clients.get_mut(&client_id) {
                // LoadClientSharedCompletedTasks (task_client_state.cpp:963): IsTaskCompleted knows the task from now on.
                // Guard: added to the list, not read back: world may not have written the completion yet
                if !c.tasks.completed_shared_tasks.contains(&task_id) {
                    c.tasks.completed_shared_tasks.push(task_id);
                }
            }
            // IncrementDoneCount ends with SaveClientState
            self.queue_task_state(client_id).await;
            return;
        }

        if let Some(c) = self.entity.clients.get_mut(&client_id) {
            let (slot, type_) = c.tasks.clear_task_slot(task_id, &task);
            self.tasks.send_completed_tasks_to_client(c);
            let cancel_pkt = self.tasks.build_cancel_task(slot, type_);
            c.queue(OP_CancelTask, cancel_pkt);
            c.tasks.has_explore_task = has_explore_task_check(&c.tasks, &self.tasks);
        } else {
            return;
        }

        // Save DB: record in completed_tasks and delete from character_tasks/activities. A job of the save
        // queue behind the rewards queued above (upstream saves them before SaveClientState): a crash can
        // not leave the task done and its rewards unsaved
        // Guard: one transaction: recorded as done but still active is rewarded a second time
        self.writer
            .submit(cid, move |db| async move {
                let comp_table = db.t("completed_tasks");
                let ct_table = db.t("character_tasks");
                let ca_table = db.t("character_activities");
                let r: crate::db::R<()> = async {
                    let mut conn = db.conn().await?;
                    let mut tx = conn.start_transaction(Default::default()).await?;
                    // without the table there is nothing to record; the task still ends
                    let there = |r: crate::db::R<u64>| match r {
                        Err(e) if crate::db::is_missing_table(&e) => Ok(0),
                        r => r,
                    };
                    if erased > 0 {
                        there(
                            query_affected(
                                &mut tx,
                                &format!(
                                    "DELETE FROM {comp_table} WHERE charid = {cid} AND taskid = {task_id}"
                                ),
                            )
                            .await,
                        )?;
                    }
                    if record {
                        there(
                            query_affected(
                                &mut tx,
                                &format!(
                                    "REPLACE INTO {comp_table} (charid, completedtime, taskid, activityid) VALUES ({cid}, {now}, {task_id}, -1)"
                                ),
                            )
                            .await,
                        )?;
                    }
                    for t in [&ct_table, &ca_table] {
                        query_affected(
                            &mut tx,
                            &format!("DELETE FROM {t} WHERE charid = {cid} AND taskid = {task_id}"),
                        )
                        .await?;
                    }
                    tx.commit().await?;
                    Ok(())
                }
                .await;
                crate::db::ok(r, "CompleteTask");
            })
            .await;
    }

    /// TaskManager::HandleUpdateTasksOnKill: every party member in the zone (Client::GetPartyMembers) gets
    /// ClientTaskState::UpdateTasksOnKill with the NPC as the filter's mob, at the NPC's position; a shared task
    /// is updated through the client with the experience (`winner`) only.
    pub async fn handle_task_kill(&mut self, winner: u16, npc: &crate::npc::Npc) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let mob = TaskMob {
            type_id: npc.npc_type.npc_id,
            name: String::from_utf8_lossy(&npc.name)
                .trim_end_matches(' ')
                .to_string(),
            clean: crate::quest::clean_mob_name(&String::from_utf8_lossy(&npc.name)),
            pos: Some([npc.position[0], npc.position[1], npc.position[2]]),
        };
        for c in self.get_party_members(winner) {
            let updates =
                self.task_updates_for_mob(c, TaskActivityType::Kill, 0, 1, &mob, Some(winner));
            self.apply_task_updates(c, &updates, 1).await;
        }
    }

    /// Client::GetPartyMembers: the raid's clients in this zone, else the group's, else the client alone
    pub(crate) fn get_party_members(&self, id: u16) -> Vec<u16> {
        if let Some(rid) = self.raid_of_client(id) {
            let v = self.raid_zone_clients(rid);
            if !v.is_empty() {
                return v;
            }
        }
        let name = self.name_of(id);
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            let v: Vec<u16> = g
                .members
                .iter()
                .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                .filter(|m| self.entity.clients.contains_key(m))
                .collect();
            if !v.is_empty() {
                return v;
            }
        }
        vec![id]
    }

    /// ClientTaskState::UpdateTasks' loop with ClientTaskState::CanUpdate for a filter that names a mob: the (task, activity,
    /// count it can take) of the client's active tasks. `mob.pos` None: the area is checked at the client.
    pub(crate) fn task_updates_for_mob(
        &self,
        client_id: u16,
        activity_type: TaskActivityType,
        item_id: u32,
        count: i32,
        mob: &TaskMob,
        exp_client: Option<u16>,
    ) -> Vec<(u32, usize, i32)> {
        let (zone_id, version) = self.zone.as_ref().map_or((0, 0), |z| {
            (z.zone_id as i32, i32::from(z.instance_version))
        });
        let proximity = self.rules.b("TaskSystem:EnableTaskProximity");
        let Some(c) = self.entity.clients.get(&client_id) else {
            return vec![];
        };
        let p = mob
            .pos
            .unwrap_or([c.position[0], c.position[1], c.position[2]]);
        let mut to_update = Vec::new();
        for ti in c.tasks.all_active_tasks() {
            let Some(task) = self.tasks.get_task(ti.task_id) else {
                continue;
            };
            if activity_type == TaskActivityType::Kill
                && task.type_ == TaskType::Shared
                && exp_client != Some(client_id)
            {
                continue;
            }
            for (act_id, act) in task.activities.iter().enumerate() {
                // CanUpdate (the filter's method is never METHODQUEST here; its dz switch id is 0)
                if act.goal_method == TaskMethodType::Quest
                    || ti.activity[act_id].activity_state != ActivityState::Active
                    || act.activity_type != activity_type
                    || act.dz_switch_id != 0
                    || !act.check_zone(zone_id, version)
                {
                    continue;
                }
                if act.has_area
                    && proximity
                    && (p[0] < act.min_x
                        || p[0] > act.max_x
                        || p[1] < act.min_y
                        || p[1] > act.max_y
                        || p[2] < act.min_z
                        || p[2] > act.max_z)
                {
                    continue;
                }
                if !act.item_id_list.is_empty()
                    && item_id != 0
                    && !is_in_match_list_u32(&act.item_id_list, item_id)
                {
                    continue;
                }
                // a filter without a mob (explore) never meets a match list
                let no_mob = mob.type_id == 0 && mob.name.is_empty();
                if !act.npc_match_list.is_empty()
                    && (no_mob
                        || !is_in_match_list_partial(&act.npc_match_list, &mob.name)
                            && !is_in_match_list_partial(&act.npc_match_list, &mob.clean)
                            && !is_in_match_list_u32(&act.npc_match_list, mob.type_id))
                {
                    continue;
                }
                let remaining = act.goal_count - ti.activity[act_id].done_count;
                to_update.push((ti.task_id, act_id, count.min(remaining)));
            }
        }
        to_update
    }

    /// ClientTaskState::UpdateTasksOnLoot: the corpse is the filter's mob (its name, clean name and NPC type id
    /// meet the activity's match list), the item and the count (a stack's charges, else 1) are the update's
    pub async fn handle_task_loot(
        &mut self,
        client_id: u16,
        corpse: u16,
        item_id: u32,
        count: i32,
    ) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let Some(mob) = self.entity.corpses.get(&corpse).map(|cp| {
            let name =
                String::from_utf8_lossy(&crate::pod::cstr(&cp.spawn.spawn.name)).into_owned();
            TaskMob {
                type_id: cp.loot.npc_type_id,
                clean: crate::quest::clean_mob_name(&name),
                name,
                pos: None,
            }
        }) else {
            return;
        };
        let updates = self.task_updates_for_mob(
            client_id,
            TaskActivityType::Loot,
            item_id,
            count,
            &mob,
            None,
        );
        self.apply_task_updates(client_id, &updates, count).await;
    }

    /// Client::UpdateTasksForItem(type, item, count): the Loot, Fish, Forage and TradeSkill activities
    pub async fn update_tasks_for_item(
        &mut self,
        client_id: u16,
        activity_type: TaskActivityType,
        item_id: u32,
        count: i32,
    ) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        // UpdateTasks with a filter that names the item and no mob
        let no_mob = TaskMob {
            type_id: 0,
            name: String::new(),
            clean: String::new(),
            pos: None,
        };
        let updates =
            self.task_updates_for_mob(client_id, activity_type, item_id, count, &no_mob, None);
        self.apply_task_updates(client_id, &updates, count).await;
    }

    /// ClientTaskState::UpdateTasksOnSpeakWith (ClientTaskState::UpdateTasksByNPC): the SpeakWith activities CanUpdate lets the
    /// NPC update. True when an activity was updated (the NPC then pauses for the speaker).
    pub async fn handle_task_speak_with(&mut self, client_id: u16, npc: u16) -> bool {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return false;
        }
        let Some(mob) = self.task_mob(npc) else {
            return false;
        };
        let updates =
            self.task_updates_for_mob(client_id, TaskActivityType::SpeakWith, 0, 1, &mob, None);
        self.apply_task_updates(client_id, &updates, 1).await > 0
    }

    /// The filter's mob for an NPC of this zone
    fn task_mob(&self, npc: u16) -> Option<TaskMob> {
        let n = self.entity.npcs.get(&npc)?;
        Some(TaskMob {
            type_id: n.npc_type.npc_id,
            name: String::from_utf8_lossy(&n.name)
                .trim_end_matches(' ')
                .to_string(),
            clean: self.mob_clean_name(npc),
            pos: None,
        })
    }

    /// Client::UpdateTasksOnTouchSwitch: the Touch activities of the door's dynamic zone switch
    pub async fn handle_task_touch(&mut self, client_id: u16, dz_switch_id: i32) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let (zone_id, version) = self.zone.as_ref().map_or((0, 0), |z| {
            (z.zone_id as i32, i32::from(z.instance_version))
        });
        let proximity = self.rules.b("TaskSystem:EnableTaskProximity");
        let updates = {
            let Some(c) = self.entity.clients.get(&client_id) else {
                return;
            };
            let pos = [c.position[0], c.position[1], c.position[2]];
            let mut to_update = Vec::new();
            for ti in c.tasks.all_active_tasks() {
                let Some(task) = self.tasks.get_task(ti.task_id) else {
                    continue;
                };
                for (act_id, act) in task.activities.iter().enumerate() {
                    if act.goal_method == TaskMethodType::Quest
                        || act.activity_type != TaskActivityType::Touch
                        || ti.activity[act_id].activity_state != ActivityState::Active
                        || (act.dz_switch_id != 0 && act.dz_switch_id != dz_switch_id)
                        || !act.check_zone(zone_id, version)
                        // a touch names no mob, so no match list is met
                        || !act.npc_match_list.is_empty()
                    {
                        continue;
                    }
                    if act.has_area
                        && proximity
                        && (pos[0] < act.min_x
                            || pos[0] > act.max_x
                            || pos[1] < act.min_y
                            || pos[1] > act.max_y
                            || pos[2] < act.min_z
                            || pos[2] > act.max_z)
                    {
                        continue;
                    }
                    to_update.push((ti.task_id, act_id, 1));
                }
            }
            to_update
        };
        self.apply_task_updates(client_id, &updates, 1).await;
    }

    /// `ClientTaskState::UpdateTasks(filter, count)` for a hand-in to `npc`: the Deliver activities
    /// (`item_id` set) or the GiveCash activities (`item_id` 0, `count` the coin in copper).
    /// Returns the largest count an activity took (`max_updated`).
    pub(crate) async fn update_tasks_on_npc(
        &mut self,
        client_id: u16,
        npc: u16,
        activity_type: TaskActivityType,
        item_id: u32,
        count: i32,
    ) -> i32 {
        let Some(mob) = self.task_mob(npc) else {
            return 0;
        };
        let updates =
            self.task_updates_for_mob(client_id, activity_type, item_id, count, &mob, None);
        self.apply_task_updates(client_id, &updates, count).await
    }

    /// ClientTaskState::UpdateTasksOnExplore: CanUpdate with no mob at the client's position: an Explore
    /// activity with an area counts inside its box (with TaskSystem:EnableTaskProximity), one without anywhere
    /// in its zone
    pub async fn handle_task_explore(&mut self, client_id: u16, pos: [f32; 3]) {
        if !self.rules.b("TaskSystem:EnableTaskSystem")
            || !self
                .entity
                .clients
                .get(&client_id)
                .is_some_and(|c| c.tasks.has_explore_task)
        {
            return;
        }
        let mob = TaskMob {
            type_id: 0,
            name: String::new(),
            clean: String::new(),
            pos: Some(pos),
        };
        let updates =
            self.task_updates_for_mob(client_id, TaskActivityType::Explore, 0, 1, &mob, None);
        self.apply_task_updates(client_id, &updates, 1).await;
    }

    pub async fn task_periodic_checks(&mut self, client_id: u16) {
        if !self.rules.b("TaskSystem:EnableTaskSystem") {
            return;
        }
        let now = crate::unix_now() as u32;
        let mut failed = Vec::new();

        if let Some(c) = self.entity.clients.get(&client_id) {
            // ClientTaskState::TaskOutOfTime: a duration that has run out since the task was accepted
            let out_of_time = |ti: &ClientTaskInformation| {
                ti.task_id != TASKSLOTEMPTY
                    && self
                        .tasks
                        .get_task(ti.task_id)
                        .is_some_and(|t| t.duration > 0 && ti.accepted_time + t.duration <= now)
            };
            // ClientTaskState::TaskPeriodicChecks: the Task slot, else the first quest out of time: one failure
            // per call (so each failure message is seen); shared tasks are world's
            if out_of_time(&c.tasks.active_task) {
                failed.push((c.tasks.active_task.task_id, TASKSLOTTASK, TaskType::Task));
            } else if let Some((i, q)) = c
                .tasks
                .active_quests
                .iter()
                .enumerate()
                .find(|(_, q)| out_of_time(q))
            {
                failed.push((q.task_id, i, TaskType::Quest));
            }
        }

        for (tid, slot, task_type) in failed {
            // Client::SendTaskFailed: EVENT_TASK_FAIL, then OP_TaskActivityComplete with task_completed 0
            self.quest_event_player(crate::quest::Event::TaskFail, client_id, &tid.to_string());
            let pkt = self
                .tasks
                .build_task_activity_complete(slot, task_type, tid, 0, false, false);
            if let Some(c) = self.cl(client_id) {
                c.queue(OP_TaskActivityComplete, pkt);
            }
            self.cancel_task(client_id, slot, task_type).await;
        }
    }
}

impl Server {
    /// Client::EnableTask for one task (REPLACE INTO character_enabledtasks)
    pub async fn enable_task(&mut self, client_id: u16, task_id: u32) {
        let Some(c) = self.entity.clients.get_mut(&client_id) else {
            return;
        };
        let cid = c.character_id;
        if c.tasks.enable_task(task_id as i32) {
            let t = self.db.t("character_enabledtasks");
            self.queue_sql(
                cid,
                format!("REPLACE INTO {t} (charid, taskid) VALUES ({cid}, {task_id})"),
            )
            .await;
        }
    }

    /// Client::DisableTask for one task (DELETE FROM character_enabledtasks)
    pub async fn disable_task(&mut self, client_id: u16, task_id: u32) {
        let Some(c) = self.entity.clients.get_mut(&client_id) else {
            return;
        };
        let cid = c.character_id;
        if c.tasks.disable_task(task_id as i32) {
            let t = self.db.t("character_enabledtasks");
            self.queue_sql(
                cid,
                format!("DELETE FROM {t} WHERE charid = {cid} AND taskid = {task_id}"),
            )
            .await;
        }
    }

    /// The slot and type an active task of the client is in.
    pub(crate) fn active_task_slot(
        &self,
        client_id: u16,
        task_id: u32,
    ) -> Option<(usize, TaskType)> {
        let c = self.entity.clients.get(&client_id)?;
        let slot = c
            .tasks
            .all_active_tasks()
            .iter()
            .find(|t| t.task_id == task_id)
            .map(|t| t.slot)?;
        let ty = if slot == TASKSLOTTASK && c.tasks.active_task.task_id == task_id {
            TaskType::Task
        } else {
            TaskType::Quest
        };
        Some((slot, ty))
    }

    /// ClientTaskState::FailTask: the failure packet and EVENT_TASK_FAIL, then the task is removed; the shared
    /// task (checked after the Task slot) is failed by world for every member (TaskManager::EndSharedTask).
    pub async fn fail_task(&mut self, client_id: u16, task_id: u32) {
        if self.entity.clients.get(&client_id).is_some_and(|c| {
            c.tasks.active_task.task_id != task_id
                && task_id != TASKSLOTEMPTY
                && c.tasks.active_shared_task.task_id == task_id
        }) {
            self.end_shared_task(client_id, task_id, true);
            return;
        }
        let Some((slot, ty)) = self.active_task_slot(client_id, task_id) else {
            return;
        };
        self.quest_event_player(
            crate::quest::Event::TaskFail,
            client_id,
            &task_id.to_string(),
        );
        let pkt = self
            .tasks
            .build_task_activity_complete(slot, ty, task_id, 0, false, false);
        if let Some(c) = self.entity.clients.get_mut(&client_id) {
            c.queue(OP_TaskActivityComplete, pkt);
        }
        self.cancel_task(client_id, slot, ty).await;
    }

    /// ClientTaskState::ResetTaskActivity: the done count goes back to zero.
    pub async fn reset_task_activity(&mut self, client_id: u16, task_id: u32, activity_id: i32) {
        if activity_id < 0 {
            return;
        }
        let Some(task) = self.tasks.get_task(task_id) else {
            return;
        };
        if activity_id as usize >= task.activities.len() {
            return;
        }
        let done = self
            .entity
            .clients
            .get(&client_id)
            .and_then(|c| c.tasks.get_task(task_id))
            .map(|ti| ti.activity[activity_id as usize])
            .filter(|a| a.activity_state != ActivityState::Hidden)
            .map(|a| a.done_count);
        if let Some(done) = done {
            self.update_task_activity(client_id, task_id, activity_id as usize, -done)
                .await;
        }
    }
}

/// `Strings::IsNumber`: digits only, a leading '-' (and any other '-' equal to the first character) allowed; empty is a number
fn is_number(s: &str) -> bool {
    let first = s.chars().next();
    s.chars()
        .all(|c| c.is_ascii_digit() || (first == Some('-') && c == '-'))
}

/// `Strings::ToInt` (0 when it does not parse)
fn to_int(s: &str) -> i32 {
    s.parse::<i32>().unwrap_or(0)
}

/// One entry of `ClientTaskState::RewardTask`'s `reward_id_list` ("item" or "item,charges"): a non-number is item 0, a
/// non-number charge count is 0, an entry with more than one comma is no item; charges are -1 by default.
pub(crate) fn reward_entry(entry: &str) -> (u32, i16) {
    let mut item_id = if is_number(entry) { to_int(entry) } else { 0 };
    let mut charges: i16 = -1;
    if entry.contains(',') {
        let s: Vec<&str> = entry.split(',').collect();
        if s.len() == 2 {
            item_id = if is_number(s[0]) { to_int(s[0]) } else { 0 };
            charges = if is_number(s[1]) {
                to_int(s[1]) as i16
            } else {
                0
            };
        }
    }
    (item_id as u32, charges)
}

#[cfg(test)]
mod unread_tests {
    use super::*;

    fn one_task() -> TaskRaw {
        TaskRaw {
            tasks: vec![CharacterTasks {
                charid: 9,
                taskid: 500,
                ..Default::default()
            }],
            enabled: vec![],
            activities: vec![],
            completed: None,
        }
    }

    /// A task the definitions do not hold is removed from the character, as the C++ does, but not
    /// when the definitions could not be loaded: then every task would be "gone" and deleted.
    #[tokio::test]
    async fn no_task_is_removed_while_the_definitions_are_unread() {
        let mut tm = TaskManager::new();
        let mut cts = ClientTaskState::new();
        assert_eq!(tm.build_client_state(one_task(), &mut cts), vec![500]);
        // the load at boot fails: nothing is held, which tasks exist is not known
        assert!(tm.load_tasks(&crate::itest::dead_db()).await.is_err());
        assert!(tm.unread);
        assert!(tm.build_client_state(one_task(), &mut cts).is_empty());
        // a reload that fails with definitions held keeps them: they are still what is known
        tm.unread = false;
        tm.tasks.insert(7, TaskInformation::default());
        assert!(tm.load_tasks(&crate::itest::dead_db()).await.is_err());
        assert!(!tm.unread && tm.tasks.contains_key(&7));
        assert_eq!(tm.build_client_state(one_task(), &mut cts), vec![500]);
    }

    /// ClientTaskState::SaveClientState / LoadClientState of a shared task: its character_tasks row (type 1,
    /// slot 0) and activity rows are written, and read back into the shared slot. Before, a shared task had
    /// no rows (only world's tables).
    #[test]
    fn a_shared_task_has_its_character_rows() {
        let mut tm = TaskManager::new();
        tm.tasks.insert(
            7,
            TaskInformation {
                id: 7,
                type_: TaskType::Shared,
                activity_count: 2,
                activities: vec![Default::default(), Default::default()],
                ..Default::default()
            },
        );
        let mut cts = ClientTaskState::new();
        cts.active_shared_task.task_id = 7;
        cts.active_shared_task.accepted_time = 1000;
        cts.active_shared_task.updated = true;
        cts.active_shared_task.activity[1].done_count = 3;
        cts.active_shared_task.activity[1].updated = true;
        let sql = tm.client_state_sql(&crate::itest::dead_db(), 9, &mut cts, false, false);
        assert!(
            sql.iter()
                .any(|q| q.contains("character_tasks")
                    && q.ends_with("VALUES (9, 7, 0, 1, 1000, 0)")),
            "{sql:?}"
        );
        assert!(
            sql.iter()
                .any(|q| q.contains("character_activities") && q.contains("(9, 7, 1, 3, 0)")),
            "{sql:?}"
        );
        let raw = TaskRaw {
            tasks: vec![CharacterTasks {
                charid: 9,
                taskid: 7,
                slot: 0,
                r#type: 1,
                acceptedtime: 1000,
                was_rewarded: 0,
            }],
            enabled: vec![],
            activities: vec![CharacterActivities {
                charid: 9,
                taskid: 7,
                activityid: 1,
                donecount: 3,
                completed: 0,
            }],
            completed: None,
        };
        let mut back = ClientTaskState::new();
        assert!(tm.build_client_state(raw, &mut back).is_empty());
        assert_eq!(back.active_shared_task.task_id, 7);
        assert_eq!(back.active_shared_task.activity[1].done_count, 3);
    }
}

#[cfg(test)]
mod accept_tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::tasks::TaskInformation;
    use crate::{Server, itest};

    const TASK: u32 = 500;
    const NPC: u16 = 600;

    fn setup(task: TaskInformation) -> (Server, u16) {
        let (mut s, _) = itest::server(0, itest::dead_db(), vec![]);
        s.rules.set("TaskSystem:EnableTaskSystem", "true");
        s.tasks.tasks.insert(task.id, task);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 10;
        let id = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        npc.id = NPC;
        s.entity.npcs.insert(NPC, npc.into());
        (s, id)
    }

    fn quest(f: impl FnOnce(&mut TaskInformation)) -> TaskInformation {
        let mut t = TaskInformation {
            id: TASK,
            type_: TaskType::Quest,
            title: "Test".into(),
            ..Default::default()
        };
        f(&mut t);
        t
    }

    fn accept(task: u32, npc: u16) -> Vec<u8> {
        let mut b = 2u32.to_le_bytes().to_vec();
        b.extend(task.to_le_bytes());
        b.extend(u32::from(npc).to_le_bytes());
        b
    }

    /// Client::ProcessTaskProximities (client_packet.cpp:4965): an Explore activity is checked as the position
    /// updates come, once for each position that changed, and not by TaskPeriodicChecks. Before, only the 5 second
    /// periodic checks looked, and counted a client standing still each time.
    #[tokio::test]
    async fn explore_is_checked_by_position_updates_not_by_the_periodic_checks() {
        use crate::tasks::{
            ActivityInformation, ActivityState, ClientTaskInformation, TaskActivityType,
        };
        crate::timer::set_for_test(1_000);
        let (mut s, a) = setup(quest(|t| {
            t.type_ = TaskType::Task;
            t.activity_count = 1;
            t.activities = vec![ActivityInformation {
                activity_type: TaskActivityType::Explore,
                goal_count: 3,
                req_activity_id: -1,
                ..Default::default()
            }];
        }));
        let mut t = ClientTaskInformation {
            task_id: TASK,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        let c = s.entity.clients.get_mut(&a).unwrap();
        c.tasks.active_task = t;
        c.tasks.has_explore_task = true;
        // no stream here: LinkDead keeps the tick from treating that as a disconnect on every call
        c.client_state = ClientState::LinkDead;
        let done = |s: &Server| s.entity.clients[&a].tasks.active_task.activity[0].done_count;
        // the first call starts the proximity timer
        s.quest_proximity_update(a, [1.0, 2.0, 3.0]);
        for (time, pos, want) in [
            (1_151, [1.0, 2.0, 3.0], 1),
            (1_302, [1.0, 2.0, 3.0], 1),
            (1_453, [2.0, 2.0, 3.0], 2),
        ] {
            crate::timer::set_for_test(time);
            s.quest_proximity_update(a, pos);
            assert!(s.client_process(a).await);
            s.task_periodic_checks(a).await;
            assert_eq!(done(&s), want, "at {time}");
        }
    }

    /// ClientTaskState::IncrementDoneCount (task_client_state.cpp:913): EVENT_TASK_STAGE_COMPLETE follows every
    /// activity that reaches its goal. Before, it waited for every required activity of the same step.
    #[tokio::test]
    async fn stage_complete_is_raised_for_each_finished_activity() {
        use crate::tasks::{ActivityInformation, ActivityState, ClientTaskInformation};
        let (mut s, a) = setup(quest(|t| {
            t.type_ = TaskType::Task;
            t.activity_count = 2;
            t.activities = vec![
                ActivityInformation {
                    goal_count: 1,
                    req_activity_id: -1,
                    ..Default::default()
                };
                2
            ];
        }));
        let dir = std::env::temp_dir().join(format!("zz_stage_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_task_stage_complete(e)\n\
               e.self:Message(15, 'stage ' .. e.task_id .. ' ' .. e.activity_id .. '|')\n\
             end",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            Default::default(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let mut t = ClientTaskInformation {
            task_id: TASK,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        t.activity[1].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&a).unwrap().tasks.active_task = t;
        s.update_task_activity(a, TASK, 0, 1).await;
        s.quest_flush().await;
        std::fs::remove_dir_all(dir).unwrap();
        let text = b"stage 500 0|";
        assert!(
            s.entity.clients[&a]
                .outbox
                .iter()
                .any(|(_, b)| b.windows(text.len()).any(|w| w == text))
        );
    }

    /// IncrementDoneCount (task_client_state.cpp:819-820): a count is cut to what is left before anything is said.
    /// Before, 5 counted where 3 were wanted said "updated" 5 times.
    #[tokio::test]
    async fn only_the_counted_increments_are_announced() {
        use crate::tasks::{ActivityInformation, ActivityState, ClientTaskInformation};
        let (mut s, a) = setup(quest(|t| {
            t.type_ = TaskType::Task;
            t.activity_count = 1;
            t.activities = vec![ActivityInformation {
                goal_count: 3,
                req_activity_id: -1,
                ..Default::default()
            }];
        }));
        let mut t = ClientTaskInformation {
            task_id: TASK,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&a).unwrap().tasks.active_task = t;
        s.update_task_activity(a, TASK, 0, 5).await;
        let id = u32::from(crate::tasks::TASK_UPDATED).to_le_bytes();
        let told = s.entity.clients[&a].outbox.iter().filter(|(op, b)| {
            *op == eq_rof2::ops::OP_FormattedMessage && b.get(4..8) == Some(&id[..])
        });
        assert_eq!(told.count(), 3);
    }

    /// ClientTaskState::UpdateTaskActivity: an activity the task does not have, or a hidden one, is left alone.
    /// Before, a GM's `#task update` with a wrong activity number stopped the zone, and a hidden step counted.
    #[tokio::test]
    async fn a_missing_or_hidden_activity_is_not_updated() {
        use crate::tasks::{ActivityInformation, ActivityState, ClientTaskInformation};
        let (mut s, a) = setup(quest(|t| {
            t.type_ = TaskType::Task;
            t.activity_count = 1;
            t.activities = vec![ActivityInformation {
                goal_count: 3,
                req_activity_id: -1,
                ..Default::default()
            }];
        }));
        let mut t = ClientTaskInformation {
            task_id: TASK,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Hidden;
        s.entity.clients.get_mut(&a).unwrap().tasks.active_task = t;
        s.update_task_activity(a, TASK, 7, 1).await;
        s.update_task_activity(a, TASK, 0, 1).await;
        let task = &s.entity.clients[&a].tasks.active_task;
        assert_eq!(task.activity[0].done_count, 0);
    }

    /// IncrementDoneCount (task_client_state.cpp:946): after the activity's completion packet, one more for the
    /// task itself. Before, only a shared task got it.
    #[tokio::test]
    async fn a_finished_solo_task_sends_the_task_completion() {
        use crate::tasks::{ActivityInformation, ActivityState, ClientTaskInformation};
        let (mut s, a) = setup(quest(|t| {
            t.type_ = TaskType::Task;
            t.activity_count = 1;
            t.activities = vec![ActivityInformation {
                goal_count: 1,
                req_activity_id: -1,
                ..Default::default()
            }];
        }));
        let mut t = ClientTaskInformation {
            task_id: TASK,
            ..Default::default()
        };
        t.activity[0].activity_state = ActivityState::Active;
        s.entity.clients.get_mut(&a).unwrap().tasks.active_task = t;
        s.update_task_activity(a, TASK, 0, 1).await;
        let done: Vec<&Vec<u8>> = s.entity.clients[&a]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_TaskActivityComplete)
            .map(|(_, b)| b)
            .collect();
        assert_eq!(done.len(), 2);
        // task_completed 1, stage_complete 0 marks the task's own packet
        assert_eq!(done[1][16..], [1, 0, 0, 0, 0, 0, 0, 0]);
    }

    /// Client::CompleteConnect (client_packet.cpp:685, 833): LoadClientTaskState sends the task windows before the
    /// EVENT_ENTER_ZONE scripts run, so the task a zone-in script assigns (a new character's first one) reaches the
    /// client once, as AssignTask sends it, and not again with the list of active tasks.
    #[tokio::test]
    async fn a_task_assigned_at_enter_zone_is_sent_once() {
        let (mut s, id) = setup(quest(|t| {
            t.activities.push(crate::tasks::ActivityInformation {
                goal_count: 1,
                ..Default::default()
            });
            t.activity_count = 1;
        }));
        s.quest_pending.push(crate::quest::Action::AssignTask {
            client_id: u32::from(id),
            mob_id: 0,
            task_id: TASK,
            enforce_level_requirement: false,
        });
        s.complete_connect(id).await;
        let sent = &s.entity.clients[&id].outbox;
        let desc: Vec<_> = sent
            .iter()
            .filter(|(o, _)| *o == OP_TaskDescription)
            .collect();
        assert_eq!(desc.len(), 1, "once, by AssignTask");
        assert_eq!(desc[0].1[8], 1, "with the window open");
    }

    /// Client::CashReward: a completed task's cash is saved (AddMoneyToPP's SaveCurrency) along with the task.
    /// Before, the cash waited for the next autosave while the task was already recorded as done.
    #[tokio::test]
    async fn a_task_cash_reward_is_saved() {
        // the saves of a completion with and without cash: the cash adds exactly one
        async fn saves(cash: u32) -> (u64, i32) {
            let (mut s, id) = setup(quest(|t| {
                t.cash_reward = cash;
                t.activity_count = 1;
                t.activities = vec![Default::default()];
            }));
            let task = s.tasks.get_task(TASK).cloned().unwrap();
            let cid = {
                let c = s.cl(id).unwrap();
                c.tasks.accept_task_slot(&task, 1).unwrap();
                c.currency_loaded = true;
                c.character_id
            };
            let n0 = s.writer.submitted(cid);
            s.complete_task(id, TASK, (1, 0)).await;
            (
                s.writer.submitted(cid) - n0,
                s.entity.clients[&id].pp.platinum,
            )
        }
        let (without, _) = saves(0).await;
        let (with, plat) = saves(1234).await;
        assert_eq!(plat, 1);
        assert_eq!(with, without + 1, "the cash was saved");
    }

    /// A completion that cannot be saved whole saves nothing of it: a task gone from one table and
    /// not another is done (and rewarded) a second time, or half there.
    #[tokio::test]
    async fn a_task_completion_that_fails_part_way_changes_nothing() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [
            ("character_tasks", ""),
            ("character_activities", ""),
            ("completed_tasks", ""),
        ];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id) = setup(quest(|t| {
                t.activity_count = 1;
                t.activities = vec![Default::default()];
            }));
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            let task = s.tasks.get_task(TASK).cloned().unwrap();
            let cid = {
                let c = s.cl(id).unwrap();
                c.tasks.accept_task_slot(&task, 1).unwrap();
                c.character_id
            };
            let (active, activities) = (db.t("character_tasks"), db.t("character_activities"));
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {active} (charid, taskid, slot) VALUES ({cid}, {TASK}, 0)"),
                format!("ALTER TABLE {activities} RENAME COLUMN charid TO gone"),
            ] {
                c.query_drop(q).await.unwrap();
            }
            s.complete_task(id, TASK, (1, 0)).await;
            assert!(s.writer.flush(cid).await.is_err(), "the refusal is known");
            let n: Option<i64> = c
                .query_first(format!("SELECT COUNT(*) FROM {active}"))
                .await
                .unwrap();
            assert_eq!(n, Some(1));
        })
        .await;
    }

    /// A database without `completed_tasks` records nothing, and the task still ends: left active it
    /// would pay again at every login.
    #[tokio::test]
    async fn a_task_completion_without_the_completed_table_still_ends_the_task() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [("character_tasks", ""), ("character_activities", "")];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id) = setup(quest(|t| {
                t.activity_count = 1;
                t.activities = vec![Default::default()];
            }));
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            let task = s.tasks.get_task(TASK).cloned().unwrap();
            let cid = {
                let c = s.cl(id).unwrap();
                c.tasks.accept_task_slot(&task, 1).unwrap();
                c.character_id
            };
            let active = db.t("character_tasks");
            let mut c = db.conn().await.unwrap();
            c.query_drop(format!(
                "INSERT INTO {active} (charid, taskid, slot) VALUES ({cid}, {TASK}, 0)"
            ))
            .await
            .unwrap();
            s.complete_task(id, TASK, (1, 0)).await;
            let _ = s.writer.flush(cid).await;
            let n: Option<i64> = c
                .query_first(format!("SELECT COUNT(*) FROM {active}"))
                .await
                .unwrap();
            assert_eq!(n, Some(0));
        })
        .await;
    }

    /// `ClientTaskState::RewardTask`: the cash comes with the OP_CashReward window (not a plain money update), and
    /// a reward item goes into a free inventory slot rather than onto the cursor. Before, the window never opened
    /// and every item landed on the cursor.
    #[tokio::test]
    async fn a_task_reward_opens_the_cash_window_and_fills_a_free_slot() {
        let (mut s, id) = setup(quest(|t| {
            t.cash_reward = 1234;
            t.reward_id_list = "9001".into();
            t.activity_count = 1;
            t.activities = vec![Default::default()];
        }));
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9001;
        d.Size = 1;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        let mut src = crate::item_data::DbItems::default();
        src.insert(d);
        s.items.source = Box::new(src);
        let task = s.tasks.get_task(TASK).cloned().unwrap();
        s.cl(id).unwrap().tasks.accept_task_slot(&task, 1).unwrap();
        s.cl(id).unwrap().outbox.clear();
        s.complete_task(id, TASK, (1, 0)).await;
        let c = &s.entity.clients[&id];
        assert!(
            c.outbox
                .iter()
                .any(|(op, b)| *op == eq_rof2::ops::OP_CashReward && b[..4] == 4u32.to_le_bytes()),
            "the cash window"
        );
        assert!(
            c.items
                .inv
                .get(crate::inventory_profile::invslot::slotCursor)
                .is_none(),
            "nothing on the cursor"
        );
        assert!(
            (crate::inventory_profile::invslot::GENERAL_BEGIN
                ..=crate::inventory_profile::invslot::slotGeneral10)
                .any(|slot| c.items.inv.get(slot).is_some_and(|i| i.id() == 9001)),
            "the item in a general slot"
        );
    }

    /// Client::AssignTask is AcceptNewTask, which tells the player why a task is not given. Before, an unknown
    /// id and a wrong level said nothing.
    #[tokio::test]
    async fn assigning_a_task_that_cannot_be_given_says_why() {
        let (mut s, id) = setup(quest(|t| t.min_level = 200));
        s.cl(id).unwrap().outbox.clear();
        s.handle_assign_task(id, NPC, 999_999, false).await;
        s.handle_assign_task(id, NPC, TASK, true).await;
        let sent = &s.entity.clients[&id].outbox;
        let level = u32::from(crate::tasks::TASK_NOT_RIGHT_LEVEL).to_le_bytes();
        assert!(
            sent.iter()
                .any(|(_, b)| b.windows(22).any(|w| w == b"Invalid task_id 999999")),
            "{sent:?}"
        );
        assert!(
            sent.iter().any(|(_, b)| b.windows(4).any(|w| w == level)),
            "{sent:?}"
        );
    }

    /// ClientTaskState::AcceptNewTask: a full task slot is told with message string MAX_ACTIVE_TASKS.
    #[tokio::test]
    async fn a_full_task_slot_is_told_with_the_message_string() {
        let (mut s, id) = setup(quest(|t| t.type_ = TaskType::Task));
        let task = s.tasks.get_task(TASK).cloned().unwrap();
        s.cl(id).unwrap().tasks.accept_task_slot(&task, 1).unwrap();
        s.cl(id).unwrap().outbox.clear();
        s.accept_task(id, TASK, NPC, false).await;
        let sent = &s.entity.clients[&id].outbox;
        let max = u32::from(crate::tasks::MAX_ACTIVE_TASKS).to_le_bytes();
        assert!(
            sent.iter().any(|(_, b)| b.windows(4).any(|w| w == max)),
            "{sent:?}"
        );
    }

    /// F-TASK-1: with no offer open the client cannot take any task id.
    #[tokio::test]
    async fn a_task_that_was_never_offered_is_not_accepted() {
        let (mut s, id) = setup(quest(|_| {}));
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert!(!s.entity.clients[&id].tasks.is_task_active(TASK));
    }

    /// `Client:TaskSelector` offers with the client as its own giver (Lua_Client::TaskSelector), and
    /// CanAcceptNewTask takes any mob that is there; an NPC that has left is refused. Before, only an NPC was
    /// looked for, so a script's offer could not be accepted.
    #[tokio::test]
    async fn a_task_the_client_offers_itself_is_accepted() {
        let (mut s, id) = setup(quest(|_| {}));
        s.handle_task_quest_set_selector(id, id, &[TASK], false);
        s.handle_accept_new_task(id, &accept(TASK, id)).await;
        assert!(s.entity.clients[&id].tasks.is_task_active(TASK));

        let (mut s, id) = setup(quest(|_| {}));
        s.handle_task_quest_set_selector(id, NPC, &[TASK], false);
        s.entity.npcs.remove(&NPC);
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert!(!s.entity.clients[&id].tasks.is_task_active(TASK));
    }

    /// EVENT_TASK_ACCEPTED is raised to the giver first, with the client as `e.other`, then to the player
    /// (task_client_state.cpp:2230, handle_npc_task_accepted). Before, the player's script ran first and the
    /// giver's had no `e.other`.
    #[tokio::test]
    async fn the_giver_hears_of_the_accepted_task_before_the_player() {
        let (mut s, id) = setup(quest(|_| {}));
        let dir = std::env::temp_dir().join(format!("zz_task_accepted_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("global")).unwrap();
        for (file, to) in [("global_npc", "e.other"), ("global_player", "e.self")] {
            let script =
                format!("function event_task_accepted(e) {to}:Message(15, \"{file}\") end");
            std::fs::write(dir.join("global").join(format!("{file}.lua")), script).unwrap();
        }
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![],
            Default::default(),
            (1, 0, "Test".into()),
            None,
        ));
        s.handle_task_quest_set_selector(id, NPC, &[TASK], false);
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        s.quest_flush().await;
        let said: Vec<String> = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(_, d)| String::from_utf8_lossy(d).into_owned())
            .filter_map(|d| {
                ["global_npc", "global_player"]
                    .iter()
                    .find(|f| d.contains(**f))
            })
            .map(|f| f.to_string())
            .collect();
        assert_eq!(said, ["global_npc", "global_player"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// ClientTaskState::UnlockActivities records a finished task (RecordCompletedTask) before the completion is
    /// scripted. Before, `IsTaskCompleted` was false in event_task_stage_complete and event_task_complete.
    #[tokio::test]
    async fn the_task_is_completed_when_its_completion_is_scripted() {
        let (mut s, id) = setup(quest(|t| {
            t.activity_count = 1;
            t.activities = vec![Default::default()];
        }));
        let dir = std::env::temp_dir().join(format!("zz_task_done_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("global")).unwrap();
        let script = ["stage_complete", "complete"]
            .map(|e| {
                format!(
                    "function event_task_{e}(e) e.self:Message(15, \"zz_{e}=\" .. tostring(e.self:IsTaskCompleted({TASK}))) end\n"
                )
            })
            .concat();
        std::fs::write(dir.join("global/global_player.lua"), script).unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            vec![],
            Default::default(),
            (1, 0, "Test".into()),
            None,
        ));
        let task = s.tasks.get_task(TASK).cloned().unwrap();
        s.cl(id).unwrap().tasks.accept_task_slot(&task, 1).unwrap();
        s.complete_task(id, TASK, (1, 0)).await;
        s.quest_flush().await;
        let said: Vec<String> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter_map(|(_, d)| {
                let d = String::from_utf8_lossy(d);
                let at = d.find("zz_")?;
                Some(d[at..].trim_end_matches('\0').to_string())
            })
            .collect();
        assert_eq!(said, ["zz_stage_complete=true", "zz_complete=true"]);
        assert_eq!(s.entity.clients[&id].tasks.completed_tasks.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An offered task is taken once, only from the NPC that offered it and within 60 units; the one-time and the
    /// duplicate checks apply. `AcceptNewTask` leaves the level alone (client_packet.cpp:1950 passes no
    /// enforce_level_requirement). Before, an offered task out of the level range was refused.
    #[tokio::test]
    async fn an_offered_task_is_accepted_with_the_upstream_checks() {
        let offer = |s: &mut Server, id: u16| {
            s.handle_task_quest_set_selector(id, NPC, &[TASK], false);
            // the selector filters; put the offer back for the hostile cases
            s.entity.clients.get_mut(&id).unwrap().tasks.last_offers =
                vec![crate::tasks::TaskOffer {
                    task_id: TASK,
                    npc_entity_id: NPC,
                }];
        };
        // wrong NPC id
        let (mut s, id) = setup(quest(|_| {}));
        offer(&mut s, id);
        s.handle_accept_new_task(id, &accept(TASK, NPC + 1)).await;
        assert!(!s.entity.clients[&id].tasks.is_task_active(TASK));
        // out of range
        let (mut s, id) = setup(quest(|_| {}));
        offer(&mut s, id);
        s.entity.clients.get_mut(&id).unwrap().position = [100.0, 0.0, 0.0, 0.0];
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert!(!s.entity.clients[&id].tasks.is_task_active(TASK));
        // the level is not asked again
        let (mut s, id) = setup(quest(|t| t.min_level = 40));
        offer(&mut s, id);
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert!(s.entity.clients[&id].tasks.is_task_active(TASK));
        // a one-time task already completed
        let (mut s, id) = setup(quest(|_| {}));
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .tasks
            .completed_tasks
            .push(crate::tasks::CompletedTaskInformation {
                task_id: TASK,
                ..Default::default()
            });
        offer(&mut s, id);
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert!(!s.entity.clients[&id].tasks.is_task_active(TASK));
        // the good case, and the offer is used up
        let (mut s, id) = setup(quest(|_| {}));
        offer(&mut s, id);
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert!(s.entity.clients[&id].tasks.is_task_active(TASK));
        assert!(s.entity.clients[&id].tasks.last_offers.is_empty());
        s.handle_accept_new_task(id, &accept(TASK, NPC)).await;
        assert_eq!(s.entity.clients[&id].tasks.active_task_count, 1);
    }

    /// `Client::UpdateTasksForItem(TaskActivityType::TradeSkill, item, count)`: a step that asks for an item to be
    /// made counts what a combine made (before, a combine told the tasks nothing); another item counts nothing.
    #[tokio::test]
    async fn a_made_item_counts_for_a_tradeskill_step() {
        let task = quest(|t| {
            t.activities.push(crate::tasks::ActivityInformation {
                activity_type: TaskActivityType::TradeSkill,
                item_id_list: "2004".into(),
                goal_count: 5,
                ..Default::default()
            });
        });
        let (mut s, id) = setup(task);
        s.accept_task(id, TASK, NPC, false).await;
        let done =
            |s: &Server| s.entity.clients[&id].tasks.get_task(TASK).unwrap().activity[0].done_count;
        s.update_tasks_for_item(id, TaskActivityType::TradeSkill, 2005, 2)
            .await;
        assert_eq!(done(&s), 0);
        s.update_tasks_for_item(id, TaskActivityType::Forage, 2004, 1)
            .await;
        assert_eq!(done(&s), 0);
        s.update_tasks_for_item(id, TaskActivityType::TradeSkill, 2004, 2)
            .await;
        assert_eq!(done(&s), 2);
    }

    /// A touch names no mob, so a step naming an NPC takes none (CanUpdate)
    #[tokio::test]
    async fn a_touch_never_meets_an_npc_list() {
        for (npc_list, want) in [("", 1), ("orc", 0)] {
            let (mut s, id) = setup(quest(|t| {
                t.activities.push(crate::tasks::ActivityInformation {
                    activity_type: TaskActivityType::Touch,
                    npc_match_list: npc_list.into(),
                    goal_count: 5,
                    ..Default::default()
                });
            }));
            s.accept_task(id, TASK, NPC, false).await;
            s.handle_task_touch(id, 1).await;
            let done = s.entity.clients[&id].tasks.get_task(TASK).unwrap().activity[0].done_count;
            assert_eq!(done, want, "{npc_list:?}");
        }
    }

    /// CanUpdate for an item update: a step without an item list takes any item; a step the quests drive
    /// (METHODQUEST) and a step that names an NPC take none
    #[tokio::test]
    async fn an_item_update_is_filtered_as_can_update() {
        for (method, npc_list, want) in [
            (TaskMethodType::SingleId, "", 1),
            (TaskMethodType::Quest, "", 0),
            (TaskMethodType::SingleId, "orc", 0),
        ] {
            let (mut s, id) = setup(quest(|t| {
                t.activities.push(crate::tasks::ActivityInformation {
                    activity_type: TaskActivityType::Fish,
                    goal_method: method,
                    npc_match_list: npc_list.into(),
                    goal_count: 5,
                    ..Default::default()
                });
            }));
            s.accept_task(id, TASK, NPC, false).await;
            s.update_tasks_for_item(id, TaskActivityType::Fish, 2004, 1)
                .await;
            let done = s.entity.clients[&id].tasks.get_task(TASK).unwrap().activity[0].done_count;
            assert_eq!(done, want, "{method:?} {npc_list:?}");
        }
    }

    /// CZ/WW task updates: enable and disable keep the sorted list, fail removes the task with the
    /// failure packet, reset puts an activity back to zero.
    #[tokio::test]
    async fn enable_disable_fail_and_reset_a_task() {
        let task = quest(|t| {
            t.activities.push(crate::tasks::ActivityInformation {
                goal_count: 5,
                ..Default::default()
            });
        });
        let (mut s, id) = setup(task);
        s.enable_task(id, 30).await;
        s.enable_task(id, 10).await;
        s.enable_task(id, 30).await;
        assert_eq!(s.entity.clients[&id].tasks.enabled_tasks, vec![10, 30]);
        s.disable_task(id, 10).await;
        s.disable_task(id, 99).await;
        assert_eq!(s.entity.clients[&id].tasks.enabled_tasks, vec![30]);

        s.accept_task(id, TASK, NPC, false).await;
        assert!(s.entity.clients[&id].tasks.is_task_active(TASK));
        s.update_task_activity(id, TASK, 0, 3).await;
        assert_eq!(
            s.entity.clients[&id].tasks.get_task(TASK).unwrap().activity[0].done_count,
            3
        );
        s.reset_task_activity(id, TASK, 0).await;
        assert_eq!(
            s.entity.clients[&id].tasks.get_task(TASK).unwrap().activity[0].done_count,
            0
        );
        // an activity that does not exist is ignored
        s.reset_task_activity(id, TASK, 7).await;
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.fail_task(id, TASK).await;
        assert!(!s.entity.clients[&id].tasks.is_task_active(TASK));
        let out = &s.entity.clients[&id].outbox;
        let fail = out
            .iter()
            .find(|(op, _)| *op == OP_TaskActivityComplete)
            .expect("the failure packet");
        // task_completed is the fifth u32
        assert_eq!(u32::from_le_bytes(fail.1[16..20].try_into().unwrap()), 0);
        assert!(out.iter().any(|(op, _)| *op == OP_CancelTask));
        // a task the client does not have is ignored
        s.fail_task(id, TASK).await;
    }

    /// `TaskSystem:MaxUpdateMessages`: "task updated" once per counted step, up to the rule.
    #[tokio::test]
    async fn task_update_messages_follow_the_rule() {
        let task = quest(|t| {
            t.activities.push(crate::tasks::ActivityInformation {
                goal_count: 50,
                ..Default::default()
            });
        });
        let (mut s, id) = setup(task);
        s.accept_task(id, TASK, NPC, false).await;
        let msgs = |s: &mut Server| {
            let c = s.entity.clients.get_mut(&id).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_FormattedMessage)
                .count();
            c.outbox.clear();
            n
        };
        msgs(&mut s);
        s.update_task_activity(id, TASK, 0, 3).await;
        assert_eq!(msgs(&mut s), 3);
        s.rules.set("TaskSystem:MaxUpdateMessages", "2");
        s.update_task_activity(id, TASK, 0, 3).await;
        assert_eq!(msgs(&mut s), 2);
    }

    /// ClientTaskState::AcceptNewTask (task_client_state.cpp:2212-2214): the task window opens (open_window 1 in
    /// OP_TaskDescription) and "You have been assigned the task" is the string YOU_ASSIGNED_TASK with the title
    /// (OP_FormattedMessage, not a plain text line). IncrementDoneCount (907-911): a finished activity is
    /// followed by the whole task again (description and every activity), a partial one by the one activity.
    /// Found by the differential harness (DIFF_SOCIAL.md); before, the window stayed shut, the line was a plain
    /// message and a finished activity sent its activity packets only.
    #[tokio::test]
    async fn an_accepted_task_opens_the_window_and_a_done_activity_resends_the_task() {
        let task = quest(|t| {
            for goal in [2, 1] {
                t.activities.push(crate::tasks::ActivityInformation {
                    goal_count: goal,
                    ..Default::default()
                });
            }
            t.activities[1].step = 1;
            t.activity_count = 2;
        });
        let (mut s, id) = setup(task);
        s.accept_task(id, TASK, NPC, false).await;
        let take =
            |s: &mut Server| std::mem::take(&mut s.entity.clients.get_mut(&id).unwrap().outbox);
        let sent = take(&mut s);
        let desc: Vec<_> = sent
            .iter()
            .filter(|(o, _)| *o == OP_TaskDescription)
            .collect();
        assert_eq!(desc.len(), 1);
        assert_eq!(desc[0].1[8], 1, "open_window");
        assert_eq!(
            sent.iter()
                .filter(|(o, _)| *o == OP_FormattedMessage)
                .count(),
            1
        );
        assert!(!sent.iter().any(|(o, _)| *o == OP_SpecialMesg));
        // one of two: only that activity again
        s.update_task_activity(id, TASK, 0, 1).await;
        let sent = take(&mut s);
        assert_eq!(
            sent.iter().filter(|(o, _)| *o == OP_TaskActivity).count(),
            1
        );
        assert!(!sent.iter().any(|(o, _)| *o == OP_TaskDescription));
        // two of two: the activity is complete and the task comes again, with the window left as it is
        s.update_task_activity(id, TASK, 0, 1).await;
        let sent = take(&mut s);
        let ops: Vec<_> = sent.iter().map(|(o, _)| *o).collect();
        let complete = ops
            .iter()
            .position(|o| *o == OP_TaskActivityComplete)
            .unwrap();
        let desc = ops.iter().position(|o| *o == OP_TaskDescription).unwrap();
        assert!(complete < desc);
        assert_eq!(sent[desc].1[8], 0, "open_window");
        assert_eq!(ops.iter().filter(|o| **o == OP_TaskActivity).count(), 2);
    }

    /// `TaskManager::SaveClientState`: an activity short of its goal is written with its count. Before, its row
    /// kept a count of 0 and the progress was lost at the next zone-in.
    #[tokio::test]
    async fn an_activity_short_of_its_goal_is_saved_with_its_count() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [("character_tasks", ""), ("character_activities", "")];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id) = setup(quest(|t| {
                for step in [0, 1] {
                    t.activities.push(crate::tasks::ActivityInformation {
                        goal_count: 3,
                        step,
                        ..Default::default()
                    });
                }
                t.activity_count = 2;
            }));
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            let cid = s.cl(id).unwrap().character_id;
            s.accept_task(id, TASK, NPC, false).await;
            let table = db.t("character_activities");
            let mut c = db.conn().await.unwrap();
            for (count, want) in [(1, [(0, 1, 0), (1, 0, 0)]), (2, [(0, 3, 1), (1, 0, 0)])] {
                s.update_task_activity(id, TASK, 0, count).await;
                s.writer.flush(cid).await.unwrap();
                let rows: Vec<(i32, i32, i32)> = c
                    .query(format!(
                        "SELECT activityid, donecount, completed FROM {table} ORDER BY activityid"
                    ))
                    .await
                    .unwrap();
                assert_eq!(rows, want);
            }
        })
        .await;
    }

    /// `TaskManager::LoadTasks`: any negative `zone_version` means every version. Before, one below -1 was kept and
    /// the step matched no zone.
    #[tokio::test]
    async fn a_negative_zone_version_is_any_version() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [("tasks", "*"), ("task_activities", "*")];
        crate::itest::with_scratch(&t, |db| async move {
            let mut c = db.conn().await.unwrap();
            let table = db.t("task_activities");
            let id: u32 = c
                .query_first(format!(
                    "SELECT a.taskid FROM {table} a JOIN {} t ON t.id = a.taskid \
                     WHERE t.enabled = 1 AND a.activityid = 0 ORDER BY a.taskid LIMIT 1",
                    db.t("tasks")
                ))
                .await
                .unwrap()
                .unwrap();
            c.query_drop(format!(
                "UPDATE {table} SET zone_version = -5 WHERE taskid = {id}"
            ))
            .await
            .unwrap();
            let mut tasks = TaskManager::default();
            tasks.load_tasks(&db).await.unwrap();
            assert_eq!(tasks.get_task(id).unwrap().activities[0].zone_version, -1);
        })
        .await;
    }

    /// `TaskSystem:UpdateOneElementPerTask`: one update per task, not one per matching element.
    #[tokio::test]
    async fn one_element_per_task_is_updated() {
        for (one, want) in [("true", [1, 0]), ("false", [1, 1])] {
            let (mut s, id) = setup(quest(|t| {
                for _ in 0..2 {
                    t.activities.push(crate::tasks::ActivityInformation {
                        activity_type: TaskActivityType::Fish,
                        goal_count: 5,
                        step: 1,
                        ..Default::default()
                    });
                }
                t.activity_count = 2;
            }));
            s.rules.set("TaskSystem:UpdateOneElementPerTask", one);
            s.accept_task(id, TASK, NPC, false).await;
            s.update_tasks_for_item(id, TaskActivityType::Fish, 2004, 1)
                .await;
            let t = s.entity.clients[&id].tasks.get_task(TASK).unwrap();
            assert_eq!([t.activity[0].done_count, t.activity[1].done_count], want);
        }
    }

    /// EVENT_TASK_BEFORE_UPDATE vetoes a filtered update by returning non-zero; a script's own update
    /// (`UpdateTaskActivity`) does not raise it
    #[tokio::test]
    async fn a_script_can_veto_a_task_update() {
        let (mut s, id) = setup(quest(|t| {
            t.activities.push(crate::tasks::ActivityInformation {
                activity_type: TaskActivityType::Fish,
                goal_count: 5,
                ..Default::default()
            });
        }));
        let dir = std::env::temp_dir().join(format!("zz_task_veto_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_player.lua"),
            "function event_task_before_update(e) return 1 end",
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
        s.accept_task(id, TASK, NPC, false).await;
        let done =
            |s: &Server| s.entity.clients[&id].tasks.get_task(TASK).unwrap().activity[0].done_count;
        s.update_tasks_for_item(id, TaskActivityType::Fish, 2004, 1)
            .await;
        assert_eq!(done(&s), 0);
        s.update_task_activity(id, TASK, 0, 1).await;
        assert_eq!(done(&s), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn task_accept_flow_fits_a_1mb_stack() {
        crate::itest::small_stack(
            1 << 20,
            an_offered_task_is_accepted_with_the_upstream_checks,
        );
    }

    /// The task-set calls: lookups over the set, counts for the client, the selector offers the enabled
    /// tasks of the set (a leading 0 enables all)
    #[tokio::test]
    async fn task_sets_answer_the_set_calls() {
        let (mut s, id) = setup(quest(|_| {}));
        s.tasks.task_sets.insert(3, vec![0, 500, 510, 520]);
        s.tasks.task_sets.insert(4, vec![500, 510]);
        let get = |s: &Server, k: &str, a: [f64; 2]| s.quest_task_set_get(id, k, a);
        assert_eq!(get(&s, "FirstTaskInSet", [3.0, 0.0]), 500.0);
        assert_eq!(get(&s, "LastTaskInSet", [3.0, 0.0]), 520.0);
        assert_eq!(get(&s, "NextTaskInSet", [3.0, 500.0]), 510.0);
        assert_eq!(get(&s, "NextTaskInSet", [3.0, 520.0]), 0.0);
        assert_eq!(get(&s, "FirstTaskInSet", [0.0, 0.0]), 0.0);
        assert_eq!(get(&s, "FirstTaskInSet", [9.0, 0.0]), 0.0);
        assert_eq!(get(&s, "ActiveTasksInSet", [1000.0, 0.0]), -1.0);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.tasks.enable_task(500);
        c.tasks
            .completed_tasks
            .push(crate::tasks::CompletedTaskInformation {
                task_id: 520,
                completed_time: 1,
                activity_done: [false; crate::tasks::MAXACTIVITIESPERTASK],
            });
        assert_eq!(get(&s, "EnabledTaskCount", [4.0, 0.0]), 1.0);
        assert_eq!(get(&s, "CompletedTasksInSet", [3.0, 0.0]), 1.0);
        assert_eq!(get(&s, "ActiveTasksInSet", [3.0, 0.0]), 0.0);
        // the selector offers only the enabled task of set 4 (set 3 starts with 0: all of it)
        s.task_set_selector(id, NPC, 4, false);
        assert_eq!(s.entity.clients[&id].tasks.last_offers.len(), 1);
        assert_eq!(s.entity.clients[&id].tasks.last_offers[0].task_id, 500);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .tasks
            .last_offers
            .clear();
        s.task_set_selector(id, NPC, 3, false);
        let offers: Vec<u32> = s.entity.clients[&id]
            .tasks
            .last_offers
            .iter()
            .map(|o| o.task_id)
            .collect();
        // 510 and 520 have no task row: only 500 is offered
        assert_eq!(offers, vec![500]);
        // without the task system everything is -1
        s.rules.set("TaskSystem:EnableTaskSystem", "false");
        assert_eq!(get(&s, "FirstTaskInSet", [3.0, 0.0]), -1.0);
    }
}

#[cfg(test)]
mod enabled_tasks_tests {
    use super::*;
    use mysql_async::prelude::Queryable;

    /// found by the database fuzz: a `character_enabledtasks` row above i32::MAX panicked the load
    #[tokio::test(flavor = "current_thread")]
    async fn an_out_of_range_enabled_task_row_is_skipped_not_a_panic() {
        crate::itest::with_scratch(
            &[
                ("character_tasks", ""),
                ("character_activities", ""),
                ("completed_tasks", ""),
                ("character_enabledtasks", ""),
            ],
            |db| async move {
                let mut c = db.conn().await.unwrap();
                c.query_drop(format!(
                    "INSERT INTO {} (charid, taskid) VALUES (1, 4294967295), (1, 7)",
                    db.t("character_enabledtasks")
                ))
                .await
                .unwrap();
                let raw = TaskManager::read_client_state_raw(&mut c, &db, 1, false).await;
                let raw = raw.unwrap();
                assert_eq!(raw.enabled, vec![7]);
            },
        )
        .await;
    }
}

#[cfg(test)]
mod reward_entry_tests {
    use super::reward_entry;

    /// `ClientTaskState::RewardTask` (task_client_state.cpp:1030): the entries of `reward_id_list` as `Strings::IsNumber`
    /// reads them. Before, a bad charge count was -1 (the item's own) and "id,a,b" gave item id.
    #[test]
    fn reward_entries_follow_strings_is_number() {
        assert_eq!(reward_entry("77"), (77, -1));
        assert_eq!(reward_entry("1234,5"), (1234, 5));
        assert_eq!(reward_entry("1234,abc"), (1234, 0));
        assert_eq!(reward_entry("abc,5"), (0, 5));
        assert_eq!(reward_entry("12,3,4"), (0, -1));
        assert_eq!(reward_entry(" 12"), (0, -1));
        assert_eq!(reward_entry(""), (0, -1));
    }
}
