//! Task data types, serialization, and client task state.
//! Ported from upstream common/tasks.h, zone/tasks.h, zone/task_client_state.h.

pub const MAXACTIVEQUESTS: usize = 19;
pub const MAXACTIVITIESPERTASK: usize = 20;
pub const TASKSLOTEMPTY: u32 = 0;
pub const MAXCHOOSERENTRIES: usize = 40;
pub const TASKSLOTTASK: usize = 0;
pub const TASKSLOTSHAREDTASK: usize = 0;

/// string ids (zone/string_ids.h)
pub const TASK_UPDATED: u16 = 3471;
pub const YOU_ASSIGNED_TASK: u16 = 3472;
pub const MAX_ACTIVE_TASKS: u16 = 6010;
pub const TASK_NOT_RIGHT_LEVEL: u16 = 615;
pub const NO_TASK_OFFERS: u16 = 6009;
pub const YOU_HAVE_BEEN_GIVEN: u16 = 8994;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum TaskType {
    #[default]
    Task = 0,
    Shared = 1,
    Quest = 2,
    E = 3,
}

impl TaskType {
    pub fn from_u32(val: u32) -> Self {
        match val {
            0 => TaskType::Task,
            1 => TaskType::Shared,
            2 => TaskType::Quest,
            3 => TaskType::E,
            _ => TaskType::Task,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum TaskActivityType {
    Unknown = -1,
    #[default]
    None = 0,
    Deliver = 1,
    Kill = 2,
    Loot = 3,
    SpeakWith = 4,
    Explore = 5,
    TradeSkill = 6,
    Fish = 7,
    Forage = 8,
    CastOn = 9,
    SkillOn = 10,
    Touch = 11,
    Collect = 13,
    GiveCash = 100,
}

impl TaskActivityType {
    pub fn from_i32(val: i32) -> Self {
        match val {
            1 => TaskActivityType::Deliver,
            2 => TaskActivityType::Kill,
            3 => TaskActivityType::Loot,
            4 => TaskActivityType::SpeakWith,
            5 => TaskActivityType::Explore,
            6 => TaskActivityType::TradeSkill,
            7 => TaskActivityType::Fish,
            8 => TaskActivityType::Forage,
            9 => TaskActivityType::CastOn,
            10 => TaskActivityType::SkillOn,
            11 => TaskActivityType::Touch,
            13 => TaskActivityType::Collect,
            100 => TaskActivityType::GiveCash,
            -1 => TaskActivityType::Unknown,
            _ => TaskActivityType::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ActivityState {
    #[default]
    Hidden = 0,
    Active = 1,
    Completed = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum DurationCode {
    #[default]
    None = 0,
    Short = 1,
    Medium = 2,
    Long = 3,
}

impl DurationCode {
    pub fn from_u32(val: u32) -> Self {
        match val {
            1 => DurationCode::Short,
            2 => DurationCode::Medium,
            3 => DurationCode::Long,
            _ => DurationCode::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum TaskMethodType {
    #[default]
    SingleId = 0,
    Quest = 2,
}

impl TaskMethodType {
    pub fn from_u32(val: u32) -> Self {
        match val {
            2 => TaskMethodType::Quest,
            _ => TaskMethodType::SingleId,
        }
    }
}

pub fn is_in_match_list(match_list: &str, entry: &str) -> bool {
    match_list.split('|').any(|s| s == entry)
}

pub fn is_in_match_list_u32(match_list: &str, entry: u32) -> bool {
    let s = entry.to_string();
    is_in_match_list(match_list, &s)
}

pub fn is_in_match_list_partial(match_list: &str, entry: &str) -> bool {
    let entry_lower = entry.to_lowercase();
    match_list.split('|').any(|s| {
        let s_lower = s.to_lowercase();
        !s_lower.is_empty() && entry_lower.contains(&s_lower)
    })
}

#[derive(Clone, Debug, Default)]
pub struct TaskBuffer {
    data: Vec<u8>,
}

impl TaskBuffer {
    pub fn new() -> Self {
        Self { data: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            data: Vec::with_capacity(capacity),
        }
    }

    pub fn write_u8(&mut self, val: u8) {
        self.data.push(val);
    }

    pub fn write_i8(&mut self, val: i8) {
        self.data.push(val as u8);
    }

    pub fn write_u32(&mut self, val: u32) {
        self.data.extend_from_slice(&val.to_le_bytes());
    }

    pub fn write_i32(&mut self, val: i32) {
        self.data.extend_from_slice(&val.to_le_bytes());
    }

    pub fn write_f32(&mut self, val: f32) {
        self.data.extend_from_slice(&val.to_le_bytes());
    }

    /// Null-terminated C string.
    pub fn write_string(&mut self, val: &str) {
        self.data.extend_from_slice(val.as_bytes());
        self.data.push(0);
    }

    /// Length-prefixed string (4-byte LE length + bytes, NOT null terminated).
    pub fn write_length_string(&mut self, val: &str) {
        self.write_u32(val.len() as u32);
        self.data.extend_from_slice(val.as_bytes());
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.data
    }
}

#[derive(Clone, Debug)]
pub struct ActivityInformation {
    pub req_activity_id: i32,
    pub step: i32,
    pub activity_type: TaskActivityType,
    pub target_name: String,
    pub item_list: String,
    pub skill_list: String,
    pub spell_list: String,
    pub description_override: String,
    pub skill_id: i32,
    pub spell_id: i32,
    pub goal_method: TaskMethodType,
    pub goal_count: i32,
    pub npc_match_list: String,
    pub item_id_list: String,
    pub dz_switch_id: i32,
    pub min_x: f32,
    pub min_y: f32,
    pub min_z: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub max_z: f32,
    pub zone_ids: Vec<i32>,
    pub zones: String,
    pub zone_version: i32,
    pub optional: bool,
    pub list_group: u8,
    pub has_area: bool,
}

impl Default for ActivityInformation {
    fn default() -> Self {
        Self {
            req_activity_id: -1,
            step: 0,
            activity_type: TaskActivityType::None,
            target_name: String::new(),
            item_list: String::new(),
            skill_list: String::from("-1"),
            spell_list: String::from("0"),
            description_override: String::new(),
            skill_id: -1,
            spell_id: 0,
            goal_method: TaskMethodType::SingleId,
            goal_count: 0,
            npc_match_list: String::new(),
            item_id_list: String::new(),
            dz_switch_id: 0,
            min_x: 0.0,
            min_y: 0.0,
            min_z: 0.0,
            max_x: 0.0,
            max_y: 0.0,
            max_z: 0.0,
            zone_ids: Vec::new(),
            zones: String::new(),
            zone_version: -1,
            optional: false,
            list_group: 0,
            has_area: false,
        }
    }
}

impl ActivityInformation {
    pub fn check_zone(&self, zone_id: i32, version: i32) -> bool {
        if self.zone_ids.is_empty() {
            return true;
        }
        let found = self.zone_ids.iter().any(|&id| id <= 0 || id == zone_id);
        found && (self.zone_version == version || self.zone_version == -1)
    }

    pub fn serialize_selector(&self, out: &mut TaskBuffer) {
        out.write_i32(self.activity_type as i32);
        out.write_i32(0); // solo/group/raid request type
        out.write_string(&self.target_name);

        out.write_length_string(&self.item_list);
        let goal_count = if self.activity_type == TaskActivityType::GiveCash {
            1
        } else {
            self.goal_count
        };
        out.write_i32(goal_count);
        out.write_length_string(&self.skill_list);
        out.write_length_string(&self.spell_list);
        out.write_string(&self.zones);

        out.write_string(&self.description_override);
        out.write_string(&self.zones); // target zone version internal id
    }

    pub fn serialize_objective(&self, out: &mut TaskBuffer, done_count: i32) {
        let mut real_goal_count = self.goal_count;
        let mut actual_done_count = done_count;
        if self.activity_type == TaskActivityType::GiveCash {
            actual_done_count = if done_count >= self.goal_count { 1 } else { 0 };
            real_goal_count = 1;
        }

        out.write_i32(self.activity_type as i32);
        out.write_i8(if self.optional { 1 } else { 0 });
        out.write_i32(0); // solo/group/raid request type
        out.write_string(&self.target_name);

        out.write_length_string(&self.item_list);
        out.write_i32(real_goal_count);
        out.write_length_string(&self.skill_list);
        out.write_length_string(&self.spell_list);
        out.write_string(&self.zones);

        out.write_i32(self.dz_switch_id);
        out.write_string(&self.description_override);
        out.write_i32(actual_done_count);
        out.write_i8(1); // unknown
        out.write_string(&self.zones);
    }
}

#[derive(Clone, Debug, Default)]
pub struct TaskInformation {
    pub id: u32,
    pub type_: TaskType,
    pub duration: u32,
    pub duration_code: DurationCode,
    pub title: String,
    pub description: String,
    pub reward: String,
    pub item_link: String,
    /// the reward text the window shows in place of `reward` (an alternate currency's "Name (points)")
    pub reward_shown: String,
    pub completion_emote: String,
    pub reward_id_list: String,
    pub cash_reward: u32,
    pub experience_reward: i32,
    pub faction_reward: i32,
    pub faction_amount: i32,
    pub reward_method: TaskMethodType,
    pub reward_points: i32,
    pub reward_point_type: i32,
    pub activity_count: usize,
    pub min_level: u8,
    pub max_level: u8,
    pub repeatable: bool,
    pub replay_timer_group: u32,
    pub replay_timer_seconds: u32,
    pub request_timer_group: u32,
    pub request_timer_seconds: u32,
    pub activities: Vec<ActivityInformation>,
    pub selector_ids: Vec<usize>,
    pub selector_step: i32,
}

impl TaskInformation {
    pub fn serialize_selector(&self, out: &mut TaskBuffer) {
        out.write_f32(1.0); // reward multiplier
        out.write_u32(self.duration);
        out.write_u32(self.duration_code as u32);
        out.write_string(&self.title);
        out.write_string(&self.description);
        out.write_u8(0); // 0: no rewards preview button
        out.write_u32(self.selector_ids.len() as u32);
        for &id in &self.selector_ids {
            out.write_i32(id as i32);
            if let Some(act) = self.activities.get(id) {
                act.serialize_selector(out);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveElements {
    pub is_task_complete: bool,
    pub active: Vec<usize>,
}

pub fn get_active_elements(
    activities: &[ActivityInformation],
    activity_states: &[ClientActivityInformation],
) -> ActiveElements {
    let activity_count = activities.len();
    let mut is_task_complete = true;
    let mut active = Vec::with_capacity(activity_count);

    let mut completed_ids = [false; MAXACTIVITIESPERTASK];
    for slot in completed_ids.iter_mut().take(activity_count) {
        *slot = true;
    }

    let mut sequence_mode = true;
    let mut current_step = i32::MAX;

    for i in 0..activity_count {
        let el = &activities[i];
        if activity_states[i].activity_state != ActivityState::Completed {
            completed_ids[i] = false;
            if !el.optional {
                current_step = current_step.min(el.step);
                is_task_complete = false;
            }
        }
        if el.step != 0 {
            sequence_mode = false;
        }
    }

    let mut added_sequence = false;
    for i in 0..activity_count {
        let el = &activities[i];
        if activity_states[i].activity_state != ActivityState::Completed {
            let has_req_id =
                el.req_activity_id >= 0 && (el.req_activity_id as usize) < activity_count;
            if (has_req_id && completed_ids[el.req_activity_id as usize])
                || (!has_req_id && !sequence_mode && el.step <= current_step)
                || (!has_req_id && sequence_mode && !added_sequence)
            {
                active.push(i);
                if !has_req_id && sequence_mode {
                    added_sequence = !el.optional;
                }
            }
        }
    }

    ActiveElements {
        is_task_complete,
        active,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientActivityInformation {
    pub activity_id: i32,
    pub done_count: i32,
    pub activity_state: ActivityState,
    pub updated: bool,
}

impl Default for ClientActivityInformation {
    fn default() -> Self {
        Self {
            activity_id: -1,
            done_count: 0,
            activity_state: ActivityState::Hidden,
            updated: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClientTaskInformation {
    pub slot: usize,
    pub task_id: u32,
    pub accepted_time: u32,
    pub updated: bool,
    pub was_rewarded: bool,
    pub activity: [ClientActivityInformation; MAXACTIVITIESPERTASK],
}

impl Default for ClientTaskInformation {
    fn default() -> Self {
        Self {
            slot: 0,
            task_id: TASKSLOTEMPTY,
            accepted_time: 0,
            updated: false,
            was_rewarded: false,
            activity: [ClientActivityInformation::default(); MAXACTIVITIESPERTASK],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CompletedTaskInformation {
    pub task_id: u32,
    pub completed_time: u32,
    pub activity_done: [bool; MAXACTIVITIESPERTASK],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskOffer {
    pub task_id: u32,
    pub npc_entity_id: u16,
}

#[derive(Clone, Debug, Default)]
pub struct ClientTaskState {
    pub active_task: ClientTaskInformation,
    /// the shared task (world keeps it; zone rebuilds this from the shared task rows at load)
    pub active_shared_task: ClientTaskInformation,
    pub active_quests: [ClientTaskInformation; MAXACTIVEQUESTS],
    pub active_task_count: usize,
    pub completed_tasks: Vec<CompletedTaskInformation>,
    pub last_completed_task_loaded: usize,
    pub last_offers: Vec<TaskOffer>,
    /// `SharedTask::GetRequestCharacters`' (lowest, highest) level, read from the database before a selector
    /// opens (members in other zones count); taken by the shared task selector
    pub shared_request_levels: Option<(u8, u8)>,
    pub has_explore_task: bool,
    /// ClientTaskState::m_enabled_tasks (sorted)
    pub enabled_tasks: Vec<i32>,
    /// Client::m_completed_shared_tasks (Client::LoadClientSharedCompletedTasks)
    pub completed_shared_tasks: Vec<u32>,
}

impl ClientTaskState {
    pub fn new() -> Self {
        let active_quests = core::array::from_fn(|i| ClientTaskInformation {
            slot: i,
            ..Default::default()
        });
        Self {
            active_task: ClientTaskInformation {
                slot: TASKSLOTTASK,
                ..Default::default()
            },
            active_shared_task: ClientTaskInformation {
                slot: TASKSLOTSHAREDTASK,
                ..Default::default()
            },
            active_quests,
            active_task_count: 0,
            completed_tasks: Vec::new(),
            last_completed_task_loaded: 0,
            last_offers: Vec::new(),
            shared_request_levels: None,
            has_explore_task: false,
            enabled_tasks: Vec::new(),
            completed_shared_tasks: Vec::new(),
        }
    }

    /// ClientTaskState::EnableTask for one task: true when it was not enabled before.
    pub fn enable_task(&mut self, task_id: i32) -> bool {
        match self.enabled_tasks.binary_search(&task_id) {
            Ok(_) => false,
            Err(i) => {
                self.enabled_tasks.insert(i, task_id);
                true
            }
        }
    }

    /// ClientTaskState::DisableTask for one task: true when it was enabled.
    pub fn disable_task(&mut self, task_id: i32) -> bool {
        match self.enabled_tasks.binary_search(&task_id) {
            Ok(i) => {
                self.enabled_tasks.remove(i);
                true
            }
            Err(_) => false,
        }
    }

    /// ClientTaskState::IsTaskEnabled
    pub fn is_task_enabled(&self, task_id: i32) -> bool {
        self.enabled_tasks.binary_search(&task_id).is_ok()
    }

    pub fn get_client_task_info(
        &self,
        task_type: TaskType,
        index: usize,
    ) -> Option<&ClientTaskInformation> {
        match task_type {
            TaskType::Task => {
                if index == TASKSLOTTASK {
                    Some(&self.active_task)
                } else {
                    None
                }
            }
            TaskType::Quest => self.active_quests.get(index),
            TaskType::Shared => {
                if index == TASKSLOTSHAREDTASK {
                    Some(&self.active_shared_task)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn get_client_task_info_mut(
        &mut self,
        task_type: TaskType,
        index: usize,
    ) -> Option<&mut ClientTaskInformation> {
        match task_type {
            TaskType::Task => {
                if index == TASKSLOTTASK {
                    Some(&mut self.active_task)
                } else {
                    None
                }
            }
            TaskType::Quest => self.active_quests.get_mut(index),
            TaskType::Shared => {
                if index == TASKSLOTSHAREDTASK {
                    Some(&mut self.active_shared_task)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn is_task_active(&self, task_id: u32) -> bool {
        if task_id == 0 {
            return false;
        }
        if self.active_task.task_id == task_id || self.active_shared_task.task_id == task_id {
            return true;
        }
        self.active_quests.iter().any(|q| q.task_id == task_id)
    }

    pub fn is_task_completed(&self, task_id: u32) -> bool {
        self.completed_tasks.iter().any(|c| c.task_id == task_id)
    }

    /// ClientTaskState::IsTaskCompleted with the client (Client::IsTaskCompleted): with
    /// TaskSystem:RecordCompletedTasks, a recorded completion or a completed shared task.
    pub fn is_task_completed_client(&self, task_id: u32, record: bool) -> bool {
        record
            && (self.is_task_completed(task_id) || self.completed_shared_tasks.contains(&task_id))
    }

    pub fn has_slot_for_task(&self, task: &TaskInformation) -> bool {
        match task.type_ {
            TaskType::Task => self.active_task.task_id == TASKSLOTEMPTY,
            TaskType::Quest => self.active_task_count < MAXACTIVEQUESTS,
            TaskType::Shared => self.active_shared_task.task_id == TASKSLOTEMPTY,
            _ => false,
        }
    }

    pub fn all_active_tasks(&self) -> Vec<&ClientTaskInformation> {
        let mut res = Vec::new();
        if self.active_task.task_id != TASKSLOTEMPTY {
            res.push(&self.active_task);
        }
        if self.active_shared_task.task_id != TASKSLOTEMPTY {
            res.push(&self.active_shared_task);
        }
        for q in &self.active_quests {
            if q.task_id != TASKSLOTEMPTY {
                res.push(q);
            }
        }
        res
    }

    pub fn all_active_tasks_mut(&mut self) -> Vec<&mut ClientTaskInformation> {
        let mut res = Vec::new();
        if self.active_task.task_id != TASKSLOTEMPTY {
            res.push(&mut self.active_task);
        }
        if self.active_shared_task.task_id != TASKSLOTEMPTY {
            res.push(&mut self.active_shared_task);
        }
        for q in &mut self.active_quests {
            if q.task_id != TASKSLOTEMPTY {
                res.push(q);
            }
        }
        res
    }

    pub fn get_task(&self, task_id: u32) -> Option<&ClientTaskInformation> {
        if self.active_task.task_id == task_id {
            return Some(&self.active_task);
        }
        if self.active_shared_task.task_id == task_id {
            return Some(&self.active_shared_task);
        }
        self.active_quests.iter().find(|q| q.task_id == task_id)
    }

    pub fn get_task_mut(&mut self, task_id: u32) -> Option<&mut ClientTaskInformation> {
        if self.active_task.task_id == task_id {
            return Some(&mut self.active_task);
        }
        if self.active_shared_task.task_id == task_id {
            return Some(&mut self.active_shared_task);
        }
        self.active_quests.iter_mut().find(|q| q.task_id == task_id)
    }

    pub fn accept_task_slot(
        &mut self,
        task: &TaskInformation,
        accept_time: u32,
    ) -> Option<&mut ClientTaskInformation> {
        match task.type_ {
            TaskType::Task => {
                if self.active_task.task_id != TASKSLOTEMPTY {
                    return None;
                }
                self.active_task.task_id = task.id;
                self.active_task.accepted_time = accept_time;
                self.active_task.updated = true;
                self.active_task.was_rewarded = false;
                for (i, act) in self.active_task.activity.iter_mut().enumerate() {
                    act.activity_id = if i < task.activity_count {
                        i as i32
                    } else {
                        -1
                    };
                    act.done_count = 0;
                    act.activity_state = ActivityState::Hidden;
                    act.updated = true;
                }
                Some(&mut self.active_task)
            }
            TaskType::Shared => {
                if self.active_shared_task.task_id != TASKSLOTEMPTY {
                    return None;
                }
                let st = &mut self.active_shared_task;
                st.task_id = task.id;
                st.accepted_time = accept_time;
                st.updated = true;
                st.was_rewarded = false;
                for (i, act) in st.activity.iter_mut().enumerate() {
                    act.activity_id = if i < task.activity_count {
                        i as i32
                    } else {
                        -1
                    };
                    act.done_count = 0;
                    act.activity_state = ActivityState::Hidden;
                    act.updated = true;
                }
                Some(st)
            }
            TaskType::Quest => {
                let slot = self
                    .active_quests
                    .iter()
                    .position(|q| q.task_id == TASKSLOTEMPTY)?;
                let quest = &mut self.active_quests[slot];
                quest.task_id = task.id;
                quest.slot = slot;
                quest.accepted_time = accept_time;
                quest.updated = true;
                quest.was_rewarded = false;
                for (i, act) in quest.activity.iter_mut().enumerate() {
                    act.activity_id = if i < task.activity_count {
                        i as i32
                    } else {
                        -1
                    };
                    act.done_count = 0;
                    act.activity_state = ActivityState::Hidden;
                    act.updated = true;
                }
                self.active_task_count += 1;
                Some(quest)
            }
            _ => None,
        }
    }

    pub fn cancel_task_slot(&mut self, slot: usize, task_type: TaskType) -> Option<u32> {
        match task_type {
            TaskType::Task => {
                if slot == TASKSLOTTASK && self.active_task.task_id != TASKSLOTEMPTY {
                    let tid = self.active_task.task_id;
                    self.active_task = ClientTaskInformation {
                        slot: TASKSLOTTASK,
                        ..Default::default()
                    };
                    Some(tid)
                } else {
                    None
                }
            }
            TaskType::Shared => {
                if slot == TASKSLOTSHAREDTASK && self.active_shared_task.task_id != TASKSLOTEMPTY {
                    let tid = self.active_shared_task.task_id;
                    self.active_shared_task = ClientTaskInformation {
                        slot: TASKSLOTSHAREDTASK,
                        ..Default::default()
                    };
                    Some(tid)
                } else {
                    None
                }
            }
            TaskType::Quest => {
                if let Some(q) = self.active_quests.get_mut(slot) {
                    if q.task_id != TASKSLOTEMPTY {
                        let tid = q.task_id;
                        *q = ClientTaskInformation {
                            slot,
                            ..Default::default()
                        };
                        self.active_task_count = self.active_task_count.saturating_sub(1);
                        Some(tid)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// The push of `ClientTaskState::RecordCompletedTask`: the task as it stands, still in its slot
    pub fn record_completed_task(&mut self, task_id: u32, completed_time: u32) {
        let mut activity_done = [false; MAXACTIVITIESPERTASK];
        if let Some(t) = self.get_task(task_id) {
            for (done, a) in activity_done.iter_mut().zip(&t.activity) {
                *done = a.activity_state == ActivityState::Completed;
            }
        }
        self.completed_tasks.push(CompletedTaskInformation {
            task_id,
            completed_time,
            activity_done,
        });
    }

    /// Empties a finished solo task's or quest's slot, for `OP_CancelTask`
    pub fn clear_task_slot(&mut self, task_id: u32, task: &TaskInformation) -> (usize, TaskType) {
        let mut slot = 0;
        let mut task_type = task.type_;

        if self.active_task.task_id == task_id {
            slot = self.active_task.slot;
            task_type = TaskType::Task;
            self.active_task = ClientTaskInformation {
                slot: TASKSLOTTASK,
                ..Default::default()
            };
        } else if let Some(pos) = self.active_quests.iter().position(|q| q.task_id == task_id) {
            slot = pos;
            task_type = TaskType::Quest;
            self.active_quests[pos] = ClientTaskInformation {
                slot: pos,
                ..Default::default()
            };
            self.active_task_count = self.active_task_count.saturating_sub(1);
        }

        (slot, task_type)
    }

    /// Recorded and gone from its slot at once (a script's `UpdateTaskActivity`)
    pub fn complete_task(
        &mut self,
        task_id: u32,
        completed_time: u32,
        task: &TaskInformation,
    ) -> (usize, TaskType) {
        self.record_completed_task(task_id, completed_time);
        self.clear_task_slot(task_id, task)
    }

    pub fn clear_last_offers(&mut self) {
        self.last_offers.clear();
    }

    pub fn add_offer(&mut self, task_id: u32, npc_entity_id: u16) {
        self.last_offers.push(TaskOffer {
            task_id,
            npc_entity_id,
        });
    }

    /// ClientTaskState::CanAcceptNewTask (the offer part): only a task this client was offered, by
    /// the NPC that offered it. Scripted assignment does not come through here.
    pub fn can_accept_new_task(&self, task_id: u32, npc_entity_id: u16) -> bool {
        self.last_offers
            .iter()
            .any(|o| o.task_id == task_id && o.npc_entity_id == npc_entity_id)
    }
}

pub struct TaskUpdateFilter<'a> {
    pub task_id: u32,
    pub dz_switch_id: i32,
    pub item_id: u32,
    pub pos: [f32; 3],
    pub use_pos: bool,
    pub ignore_area: bool,
    pub npc_id: u32,
    pub npc_name: &'a str,
    pub npc_clean_name: &'a str,
    pub activity_type: TaskActivityType,
    pub method: TaskMethodType,
}

impl<'a> Default for TaskUpdateFilter<'a> {
    fn default() -> Self {
        Self {
            task_id: 0,
            dz_switch_id: 0,
            item_id: 0,
            pos: [0.0; 3],
            use_pos: false,
            ignore_area: false,
            npc_id: 0,
            npc_name: "",
            npc_clean_name: "",
            activity_type: TaskActivityType::None,
            method: TaskMethodType::SingleId,
        }
    }
}

#[cfg(test)]
mod tests {

    /// Client::IsTaskCompleted: a completed shared task counts, and nothing counts without
    /// TaskSystem:RecordCompletedTasks. Before, the completed shared tasks were not known.
    #[test]
    fn completed_shared_tasks_count_as_completed() {
        let mut cts = ClientTaskState::new();
        cts.completed_shared_tasks = vec![70];
        assert!(cts.is_task_completed_client(70, true));
        assert!(!cts.is_task_completed_client(70, false));
        assert!(!cts.is_task_completed_client(71, true));
    }

    use super::*;

    #[test]
    fn test_match_list() {
        assert!(is_in_match_list("100|200|300", "200"));
        assert!(!is_in_match_list("100|200|300", "400"));
        assert!(is_in_match_list_u32("100|200|300", 100));
        assert!(is_in_match_list_u32("100|200|300", 300));
        assert!(!is_in_match_list_u32("100|200|300", 250));

        assert!(is_in_match_list_partial("Orc|Gnoll|Goblin", "an Orc pawn"));
        assert!(is_in_match_list_partial("Orc|Gnoll", "A GNOLL PUP"));
        assert!(!is_in_match_list_partial("Orc|Gnoll", "a bat"));
    }

    #[test]
    fn test_client_task_state_slots() {
        let mut cts = ClientTaskState::new();
        assert_eq!(cts.active_task_count, 0);

        let task = TaskInformation {
            id: 42,
            type_: TaskType::Quest,
            title: "Test Quest".into(),
            activity_count: 2,
            activities: vec![
                ActivityInformation {
                    activity_type: TaskActivityType::Kill,
                    goal_count: 5,
                    ..Default::default()
                },
                ActivityInformation {
                    activity_type: TaskActivityType::Loot,
                    goal_count: 1,
                    step: 1,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        assert!(cts.has_slot_for_task(&task));
        let ti = cts.accept_task_slot(&task, 1000).expect("should accept");
        assert_eq!(ti.task_id, 42);
        assert_eq!(ti.slot, 0);
        assert_eq!(cts.active_task_count, 1);
        assert!(cts.is_task_active(42));

        // Attempting to accept the same task fails slot check if full or already active
        let t_info = cts.get_task(42).expect("should exist");
        assert_eq!(t_info.accepted_time, 1000);

        // Cancel
        let cancelled = cts.cancel_task_slot(0, TaskType::Quest);
        assert_eq!(cancelled, Some(42));
        assert_eq!(cts.active_task_count, 0);
        assert!(!cts.is_task_active(42));

        // Accept again and complete
        let _ = cts.accept_task_slot(&task, 2000);
        assert!(cts.is_task_active(42));
        let (slot, task_type) = cts.complete_task(42, 3000, &task);
        assert_eq!(slot, 0);
        assert_eq!(task_type, TaskType::Quest);
        assert!(!cts.is_task_active(42));
        assert!(cts.is_task_completed(42));
        assert_eq!(cts.completed_tasks.len(), 1);
        assert_eq!(cts.completed_tasks[0].task_id, 42);
        assert_eq!(cts.completed_tasks[0].completed_time, 3000);
    }

    #[test]
    fn test_get_active_elements_steps() {
        let task = TaskInformation {
            id: 101,
            type_: TaskType::Quest,
            activity_count: 4,
            activities: vec![
                ActivityInformation {
                    step: 0,
                    req_activity_id: -1,
                    activity_type: TaskActivityType::Kill,
                    goal_count: 3,
                    optional: false,
                    ..Default::default()
                },
                ActivityInformation {
                    step: 0,
                    req_activity_id: -1,
                    activity_type: TaskActivityType::Explore,
                    goal_count: 1,
                    optional: true,
                    ..Default::default()
                },
                ActivityInformation {
                    step: 1,
                    req_activity_id: -1,
                    activity_type: TaskActivityType::SpeakWith,
                    goal_count: 1,
                    optional: false,
                    ..Default::default()
                },
                ActivityInformation {
                    step: 2,
                    req_activity_id: -1,
                    activity_type: TaskActivityType::Deliver,
                    goal_count: 1,
                    optional: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut ti = ClientTaskInformation {
            task_id: 101,
            ..Default::default()
        };

        // Initially: step 0 activities (0 and 1) should be active
        let res = get_active_elements(&task.activities, &ti.activity);
        assert_eq!(res.active, vec![0, 1]);
        assert!(!res.is_task_complete);

        // Complete the optional one (1) -> step 0 is not yet complete because 0 is required
        ti.activity[1].activity_state = ActivityState::Completed;
        let res = get_active_elements(&task.activities, &ti.activity);
        assert_eq!(res.active, vec![0]);
        assert!(!res.is_task_complete);

        // Complete the required one (0) -> step 0 is complete, step 1 (activity 2) becomes active
        ti.activity[0].activity_state = ActivityState::Completed;
        let res = get_active_elements(&task.activities, &ti.activity);
        assert_eq!(res.active, vec![2]);
        assert!(!res.is_task_complete);

        // Complete step 1 -> step 2 (activity 3) becomes active
        ti.activity[2].activity_state = ActivityState::Completed;
        let res = get_active_elements(&task.activities, &ti.activity);
        assert_eq!(res.active, vec![3]);
        assert!(!res.is_task_complete);

        // Complete step 2 -> all complete
        ti.activity[3].activity_state = ActivityState::Completed;
        let res = get_active_elements(&task.activities, &ti.activity);
        assert!(res.active.is_empty());
        assert!(res.is_task_complete);
    }

    #[test]
    fn test_task_buffer_serialization() {
        let mut buf = TaskBuffer::with_capacity(32);
        buf.write_u32(12345);
        buf.write_i32(-6789);
        buf.write_u8(42);
        buf.write_string("hello world");

        let bytes = buf.into_vec();
        assert_eq!(&bytes[0..4], &12345u32.to_le_bytes());
        assert_eq!(&bytes[4..8], &(-6789i32).to_le_bytes());
        assert_eq!(bytes[8], 42);
        // string with null terminator
        assert_eq!(&bytes[9..9 + 12], b"hello world\0");
    }
}
