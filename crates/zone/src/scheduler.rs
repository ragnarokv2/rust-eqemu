//! zone/zone_event_scheduler.cpp: the scheduled events a zone switches on for a while, polled once a minute:
//! `hot_zone_activate` (event data: zone short names; the zone is a hot zone while the event is on),
//! `rule_change` (`rule=value`, set while the event is on; when one ends every rule is read again) and
//! `content_flag_change` (a content flag turned on while the event is on; when one ends the flags are read
//! again). World's `ServerOP_UpdateSchedulerEvents` makes the zone read the table again. The shared logic is
//! `eq_db_repos::scheduler`.
//!
//! Kept C++ behaviour: an event with `rule_change` data without a `=` is skipped here (the C++ indexes the
//! missing second part, Fixed vs C++: memory safety); ending a rule or content flag event clears the
//! zone's whole list of active events, so the ones still due are switched on again at the next poll.
use eq_db_repos::scheduler;
use eq_db_repos::tables::content_flags::ContentFlags;
use eq_db_repos::tables::server_scheduled_events::ServerScheduledEvents as Event;

use crate::{Server, log};

/// `Strings::SearchDelim(data, name)`: `name` is one of the comma separated words
fn names_zone(data: &str, short_name: &str) -> bool {
    data.split(',').any(|w| w.trim() == short_name)
}

impl Server {
    /// `ServerOP_UpdateSchedulerEvents` and the boot: `LoadScheduledEvents`
    pub(crate) async fn scheduler_load(&mut self) {
        let rows = self.scheduled_event_rows().await;
        log!(Debug, "Loaded scheduled events [{}]", rows.len());
        self.scheduler.set_events(rows);
    }

    async fn scheduled_event_rows(&self) -> Vec<Event> {
        let Ok(mut c) = self.db.conn().await else {
            return vec![];
        };
        crate::db::ok(
            self.db
                .repo::<Event>()
                .get_where(&mut c, "deleted_at is null")
                .await,
            "LoadScheduledEvents",
        )
    }

    /// `ZoneEventScheduler::Process`
    pub(crate) async fn scheduler_process(&mut self) {
        let now = scheduler::local_now();
        if self.scheduler.last_polled_minute == now.min {
            return;
        }
        if !self.scheduler_loaded {
            self.scheduler_loaded = true;
            self.scheduler_load().await;
        }
        self.scheduler.sync_active();
        let short = self
            .zone
            .as_ref()
            .map(|z| z.short_name.clone())
            .unwrap_or_default();
        // active events that are no longer due
        for e in self.scheduler.active.clone() {
            if scheduler::ready(&e, &now) {
                continue;
            }
            match e.event_type.as_str() {
                scheduler::EVENT_TYPE_HOT_ZONE_ACTIVE => {
                    log!(
                        Info,
                        "Deactivating event [{}] disabling hotzone status",
                        e.description
                    );
                    if names_zone(&e.event_data, &short)
                        && let Some(z) = self.zone.as_mut()
                    {
                        z.is_hotzone = false;
                    }
                    self.scheduler.remove_active(&e);
                }
                scheduler::EVENT_TYPE_RULE_CHANGE => {
                    log!(
                        Info,
                        "Deactivating event [{}] resetting rules to normal",
                        e.description
                    );
                    let set = self.rules.active_name.clone();
                    self.load_rules(&set, true).await;
                    self.scheduler.active.clear();
                }
                scheduler::EVENT_TYPE_CONTENT_FLAG_CHANGE => {
                    if !e.event_data.is_empty() {
                        log!(
                            Info,
                            "Deactivating event [{}] resetting content flags",
                            e.description
                        );
                        self.content.reload_content_flags(&self.db).await;
                    }
                    self.scheduler.active.clear();
                }
                _ => {}
            }
        }
        // events that are due
        for e in self.scheduler.events.clone() {
            if !matches!(
                e.event_type.as_str(),
                scheduler::EVENT_TYPE_HOT_ZONE_ACTIVE
                    | scheduler::EVENT_TYPE_CONTENT_FLAG_CHANGE
                    | scheduler::EVENT_TYPE_RULE_CHANGE
            ) || !scheduler::ready(&e, &now)
                || self.scheduler.is_active(&e)
            {
                continue;
            }
            match e.event_type.as_str() {
                scheduler::EVENT_TYPE_HOT_ZONE_ACTIVE => {
                    if names_zone(&e.event_data, &short)
                        && let Some(z) = self.zone.as_mut()
                    {
                        z.is_hotzone = true;
                        log!(
                            Info,
                            "Activating Event [{}] Enabling zone as hotzone",
                            e.description
                        );
                    }
                    self.scheduler.active.push(e);
                }
                scheduler::EVENT_TYPE_RULE_CHANGE => {
                    if let Some((key, value)) = e.event_data.split_once('=')
                        && !key.is_empty()
                        && !value.is_empty()
                    {
                        log!(
                            Info,
                            "Activating Event [{}] scheduled rule change, setting rule [{key}] to [{value}]",
                            e.description
                        );
                        self.rules.set(key, value);
                    }
                    self.scheduler.active.push(e);
                }
                _ => {
                    if !e.event_data.is_empty() {
                        log!(
                            Info,
                            "Activating Event [{}] scheduled content flag change, setting flag [{}] to enabled",
                            e.description,
                            e.event_data
                        );
                        // a new flag on top of the list
                        self.content.content_flags.push(ContentFlags {
                            flag_name: e.event_data.clone(),
                            enabled: 1,
                            ..Default::default()
                        });
                        self.scheduler.active.push(e);
                    }
                }
            }
        }
        self.scheduler.last_polled_minute = now.min;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: i32, kind: &str, data: &str) -> Event {
        Event {
            id,
            event_type: kind.into(),
            event_data: data.into(),
            ..Default::default()
        }
    }

    #[test]
    fn zone_names_in_the_event_data() {
        assert!(names_zone("qeynos,freportw", "qeynos"));
        assert!(names_zone("qeynos, freportw", "freportw"));
        assert!(!names_zone("qeynos2", "qeynos"));
    }

    /// An always-on hot zone event switches the zone on for the zone it names only; a rule event sets the rule
    /// and a content flag event adds the flag; when they are gone (the table emptied) the hot zone ends.
    #[tokio::test]
    async fn events_switch_a_zone_state_on_and_off() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.scheduler_loaded = true;
        s.scheduler.set_events(vec![
            event(1, "hot_zone_activate", "qeynos2"),
            event(2, "hot_zone_activate", "other"),
            event(3, "rule_change", "Pathing:Find=false"),
            event(4, "rule_change", "nonsense"),
            event(5, "content_flag_change", "zz_flag"),
        ]);
        s.rules.set("Pathing:Find", "true");
        s.scheduler_process().await;
        assert!(s.zone.as_ref().unwrap().is_hotzone);
        assert!(!s.rules.b("Pathing:Find"));
        assert!(s.content.is_content_flag_enabled("zz_flag"));
        // 1 and 2 (hot zone), 3, 4 (no `=`: counted, nothing set) and 5
        assert_eq!(s.scheduler.active.len(), 5);
        // the same minute is not polled again
        s.zone.as_mut().unwrap().is_hotzone = false;
        s.scheduler_process().await;
        assert!(!s.zone.as_ref().unwrap().is_hotzone);
    }
}
