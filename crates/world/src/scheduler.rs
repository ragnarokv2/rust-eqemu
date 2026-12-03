//! world/world_event_scheduler.cpp: once a minute world looks at `server_scheduled_events`. A change of the
//! table tells every zone (`ServerOP_UpdateSchedulerEvents`) to read it again; due `broadcast` events are
//! sent to everybody as a yellow emote, due `reload_world` events repop the world (`ServerReload::WorldRepop`).
//! The shared logic is `eq_db_repos::scheduler`. Like upstream, an event that stays due is run at every poll
//! of its window (the table's cron and time fields decide, there is no "already ran" mark).
use eq_db_repos::scheduler;
use eq_db_repos::tables::server_scheduled_events::ServerScheduledEvents;

use crate::ops;
use crate::world::World;
use crate::zones::{chat, status};

/// `ServerReload::Type::WorldRepop`
const RELOAD_WORLD_REPOP: i32 = 32;

impl World {
    async fn scheduled_events(&self) -> Vec<ServerScheduledEvents> {
        self.db
            .get_where::<ServerScheduledEvents>("deleted_at is null")
            .await
    }

    /// `WorldEventScheduler::Process`
    pub(crate) async fn scheduler_process(&mut self) {
        let now = scheduler::local_now();
        if self.scheduler.last_polled_minute == now.min {
            return;
        }
        let rows = self.scheduled_events().await;
        if !self.scheduler_loaded {
            // LoadScheduledEvents at boot
            self.scheduler_loaded = true;
            self.scheduler.set_events(rows);
        } else if self.scheduler.changed(rows) {
            self.zones_send_all(ops::UpdateSchedulerEvents, &[]);
        }
        for e in self.scheduler.events.clone() {
            if e.event_type != scheduler::EVENT_TYPE_BROADCAST
                && e.event_type != scheduler::EVENT_TYPE_RELOAD_WORLD
            {
                continue;
            }
            if !scheduler::ready(&e, &now) {
                continue;
            }
            if e.event_type == scheduler::EVENT_TYPE_BROADCAST {
                self.send_emote(b"", 0, status::PLAYER, chat::YELLOW, &e.event_data);
            } else {
                self.send_server_reload(RELOAD_WORLD_REPOP, None).await;
            }
        }
        self.scheduler.last_polled_minute = now.min;
    }
}
