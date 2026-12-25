//! Task replay and request timers (zone/task_client_state.cpp: `AddReplayTimer`, the solo timer check and the request
//! timer of `AcceptNewTask`, `ListTaskTimers`; `Handle_OP_TaskTimers`). A solo task with a `replay_timer_seconds`
//! locks the task (and its `replay_timer_group`) for the character from its completion; one with a
//! `request_timer_seconds` locks its `request_timer_group` from the moment it is accepted. The timers are rows of
//! `character_task_timers`. Shared task timers are world's (the shared task manager), not this port's.

use crate::Server;
use crate::tasks::{TaskInformation, TaskType};
use crate::worldserver::chat::{RED, YELLOW};
use eq_db_repos::repo::query_affected;

/// `TaskTimerType`
pub const TIMER_REPLAY: i32 = 0;
pub const TIMER_REQUEST: i32 = 1;
/// TaskStr::ASSIGN_REPLAY_TIMER and REPLAY_TIMER_REMAINING, NO_REPLAY_TIMERS
const ASSIGN_REPLAY_TIMER: u32 = 8017;
const REPLAY_TIMER_REMAINING: u32 = 8987;
const NO_REPLAY_TIMERS: u32 = 8989;

/// (days, hours, minutes) of a number of seconds, as the C++ formats them.
pub fn dhm(seconds: i64) -> (i64, i64, i64) {
    (seconds / 86400, (seconds / 3600) % 24, (seconds / 60) % 60)
}

impl Server {
    /// `TaskStr::Get(..)` lines: the text of the eqstr ids the C++ formats itself.
    fn request_line(kind: &str, title: &str, s: i64) -> String {
        let (d, h, m) = dhm(s);
        match kind {
            "remaining" => format!("'{title}' request timer:  {d}d:{h}h:{m}m remaining."),
            "received_request" => format!(
                "You have received a request timer for '{title}': {d}d:{h}h:{m}m remaining."
            ),
            "received_replay" => {
                format!("You have received a replay timer for '{title}': {d}d:{h}h:{m}m remaining.")
            }
            _ => format!(
                "This task can not be assigned to you because you must wait {d}d:{h}h:{m}m before you can request another task of this type."
            ),
        }
    }

    /// The solo task timer check of `AcceptNewTask`: true (and the client told) when a timer of this task or of its
    /// replay or request group is running. A shared task never.
    pub(crate) async fn task_timer_lockout(
        &mut self,
        client_id: u16,
        task: &TaskInformation,
    ) -> bool {
        if task.type_ == TaskType::Shared {
            return false;
        }
        let Some(char_id) = self.cl(client_id).map(|c| c.character_id) else {
            return false;
        };
        let sql = format!(
            "SELECT timer_type, UNIX_TIMESTAMP(expire_time) FROM {} WHERE character_id = {char_id} \
             AND (task_id = {} OR (timer_group > 0 AND timer_type = {TIMER_REPLAY} AND timer_group = {}) \
             OR (timer_group > 0 AND timer_type = {TIMER_REQUEST} AND timer_group = {})) \
             AND expire_time > {sql_now} ORDER BY timer_type ASC LIMIT 1",
            self.db.t("character_task_timers"),
            task.id,
            task.replay_timer_group,
            task.request_timer_group,
            sql_now = eq_clock::sql_now()
        );
        let rows = self.db.raw(&sql).await;
        let Some(row) = rows.first() else {
            return false;
        };
        let cell = |i: usize| {
            row.get(i)
                .and_then(|c| c.as_deref())
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0)
        };
        let seconds = cell(1) - crate::unix_now();
        let (d, h, m) = dhm(seconds);
        if let Some(c) = self.cl(client_id) {
            if cell(0) == i64::from(TIMER_REPLAY) {
                c.message_string_args(
                    RED,
                    ASSIGN_REPLAY_TIMER,
                    &[
                        d.to_string().as_bytes(),
                        h.to_string().as_bytes(),
                        m.to_string().as_bytes(),
                    ],
                );
            } else if cell(0) == i64::from(TIMER_REQUEST) {
                c.message(RED, &Self::request_line("assign", "", seconds));
            }
        }
        true
    }

    /// The request timer of `AcceptNewTask` after the task is assigned: a row (not for a shared task) and the line.
    pub(crate) async fn add_request_timer(
        &mut self,
        client_id: u16,
        task: &TaskInformation,
        accepted: u32,
    ) {
        if task.request_timer_seconds == 0 {
            return;
        }
        let expire = i64::from(accepted) + i64::from(task.request_timer_seconds);
        let seconds = expire - crate::unix_now();
        if seconds <= 0 {
            return;
        }
        let Some(char_id) = self.cl(client_id).map(|c| c.character_id) else {
            return;
        };
        if task.type_ != TaskType::Shared {
            self.task_timer_insert(
                char_id,
                task.id,
                TIMER_REQUEST,
                task.request_timer_group,
                expire,
                false,
            )
            .await;
        }
        if let Some(c) = self.cl(client_id) {
            c.message(
                YELLOW,
                &Self::request_line("received_request", &task.title, seconds),
            );
        }
    }

    /// `ClientTaskState::AddReplayTimer` (a solo task, at its completion): the old replay timer of the task or its
    /// group is replaced.
    pub(crate) async fn add_replay_timer(&mut self, client_id: u16, task: &TaskInformation) {
        // world adds a shared task's timers
        if task.type_ != TaskType::Shared {
            self.restart_replay_timer(client_id, task).await;
        }
    }

    /// `ClientTaskState::AddReplayTimer` itself, for any type
    pub(crate) async fn restart_replay_timer(&mut self, client_id: u16, task: &TaskInformation) {
        if task.replay_timer_seconds == 0 {
            return;
        }
        let Some(char_id) = self.cl(client_id).map(|c| c.character_id) else {
            return;
        };
        let expire = crate::unix_now() + i64::from(task.replay_timer_seconds);
        self.task_timer_insert(
            char_id,
            task.id,
            TIMER_REPLAY,
            task.replay_timer_group,
            expire,
            true,
        )
        .await;
        if let Some(c) = self.cl(client_id) {
            c.message(
                YELLOW,
                &Self::request_line(
                    "received_replay",
                    &task.title,
                    i64::from(task.replay_timer_seconds),
                ),
            );
        }
    }

    async fn task_timer_insert(
        &self,
        char_id: u32,
        task_id: u32,
        kind: i32,
        group: u32,
        expire: i64,
        replace: bool,
    ) {
        let table = self.db.t("character_task_timers");
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        if replace {
            let _ = query_affected(
                &mut conn,
                &format!(
                    "DELETE FROM {table} WHERE (task_id = {task_id} OR (timer_group > 0 AND timer_group = {group})) \
                     AND timer_type = {kind} AND character_id = {char_id}"
                ),
            )
            .await;
        }
        let _ = query_affected(
            &mut conn,
            &format!(
                "INSERT INTO {table} (character_id, task_id, timer_type, timer_group, expire_time) \
                 VALUES ({char_id}, {task_id}, {kind}, {group}, FROM_UNIXTIME({expire}))"
            ),
        )
        .await;
    }

    /// `Handle_OP_TaskTimers` -> `ClientTaskState::ListTaskTimers`: the running timers as chat lines, once a second at most.
    pub(crate) async fn handle_task_timers(&mut self, client_id: u16) {
        let Some(c) = self.cl(client_id) else { return };
        if !c.task_timers_limit.check() {
            c.message(crate::worldserver::chat::WHITE, "Sending messages too fast");
            return;
        }
        let char_id = c.character_id;
        let sql = format!(
            "SELECT timer_type, UNIX_TIMESTAMP(expire_time), task_id FROM {} WHERE character_id = {char_id} \
             AND expire_time > {sql_now}",
            self.db.t("character_task_timers"),
            sql_now = eq_clock::sql_now()
        );
        let rows = self.db.raw(&sql).await;
        let now = crate::unix_now();
        for row in &rows {
            let n = |i: usize| {
                row.get(i)
                    .and_then(|c| c.as_deref())
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0)
            };
            let Some(title) = self.tasks.get_task(n(2) as u32).map(|t| t.title.clone()) else {
                continue;
            };
            let seconds = n(1) - now;
            let (d, h, m) = dhm(seconds);
            if let Some(c) = self.cl(client_id) {
                if n(0) == i64::from(TIMER_REPLAY) {
                    c.message_string_args(
                        YELLOW,
                        REPLAY_TIMER_REMAINING,
                        &[
                            title.as_bytes(),
                            d.to_string().as_bytes(),
                            h.to_string().as_bytes(),
                            m.to_string().as_bytes(),
                        ],
                    );
                } else {
                    c.message(YELLOW, &Self::request_line("remaining", &title, seconds));
                }
            }
        }
        // the C++ tests the rows, not the tasks it could name
        if rows.is_empty()
            && let Some(c) = self.cl(client_id)
        {
            c.message_string(YELLOW, NO_REPLAY_TIMERS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_hours_minutes() {
        assert_eq!(dhm(0), (0, 0, 0));
        assert_eq!(dhm(59), (0, 0, 0));
        assert_eq!(dhm(86400 + 3600 * 5 + 60 * 7 + 3), (1, 5, 7));
        assert_eq!(dhm(3 * 86400 - 1), (2, 23, 59));
    }

    #[test]
    fn request_lines_read_like_the_eqstr_text() {
        assert_eq!(
            Server::request_line("remaining", "Fish", 90061),
            "'Fish' request timer:  1d:1h:1m remaining."
        );
        assert!(
            Server::request_line("received_replay", "Fish", 60)
                .starts_with("You have received a replay timer for 'Fish': 0d:0h:1m")
        );
    }
}
