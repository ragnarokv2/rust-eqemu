//! World's PlayerEventLogs (common/events/player_event_logs.cpp as `world` runs it): `Init` (settings rows,
//! missing ones inserted, ETL ids, retention truncation), `ServerOP_PlayerEvent` into the batch queue,
//! `Process` (the batch timer), `ReloadSettings`. The queue, the SQL and the ETL are `rust-queryserv`'s
//! `events` module, shared with queryserv (which runs them instead when `Logging:PlayerEventsQSProcess`).
//! The packet is forwarded to UCS when an event has a webhook; UCS delivers it (crates/ucs/src/discord.rs).

use crate::world::World;
use mysql_async::prelude::Queryable;
use rust_queryserv::events::{self, PlayerEvents, Rules, Setting};
use rust_queryserv::sql::{Stmt, Tables};

const T: Tables = Tables::REAL;

/// How many events the feed keeps for a reader that comes back (`server.api.port`).
pub const FEED_HELD: usize = 10_000;

fn num(c: &Option<Vec<u8>>) -> i64 {
    c.as_deref()
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

impl crate::db::Db {
    /// the `player_event_log_settings` rows
    pub async fn player_event_settings(&self) -> Vec<Setting> {
        let sql = PlayerEvents::settings_select(T);
        let Some(mut c) = self.conn().await else {
            return vec![];
        };
        let rows: Vec<mysql_async::Row> = c.query(sql).await.unwrap_or_default();
        rows.into_iter()
            .map(|r| {
                let cell = |i: usize| -> Option<Vec<u8>> {
                    match r.as_ref(i) {
                        Some(mysql_async::Value::Bytes(b)) => Some(b.clone()),
                        Some(mysql_async::Value::NULL) | None => None,
                        Some(v) => Some(v.as_sql(true).into_bytes()),
                    }
                };
                Setting {
                    id: num(&cell(0)),
                    event_name: cell(1).unwrap_or_default(),
                    event_enabled: num(&cell(2)) as i8,
                    retention_days: num(&cell(3)) as i32,
                    discord_webhook_id: num(&cell(4)) as i32,
                    etl_enabled: num(&cell(5)) as u8,
                }
            })
            .collect()
    }
}

impl World {
    async fn pe_run(&self, stmts: Vec<Stmt>) {
        if stmts.is_empty() {
            return;
        }
        let Some(mut c) = self.db.conn().await else {
            return;
        };
        for s in stmts {
            if let Err(e) = c.query_drop(s.as_slice()).await {
                let head: String = String::from_utf8_lossy(&s).chars().take(300).collect();
                eq_log::error!("[player events] query failed: {e} [{head}]");
            }
        }
    }

    async fn pe_settings(&self) -> Vec<Setting> {
        self.db.player_event_settings().await
    }

    /// PlayerEventLogs::Init at world boot.
    pub async fn player_events_init(&mut self) {
        let rows = self.pe_settings().await;
        self.pe.apply(&rows);
        let ids: Vec<i64> = rows
            .iter()
            .filter(|e| e.id < events::MAX as i64)
            .map(|e| e.id)
            .collect();
        self.pe_run(self.pe.init_sync(&ids, T)).await;
        if !self.rules.b("Logging:PlayerEventsQSProcess") {
            // LoadEtlIds
            for (e, table) in PlayerEvents::etl_tables(T) {
                let id = self.pe_next_table_id(&table).await;
                self.pe.etl_next.insert(e, id);
            }
            self.pe_run(self.pe.retention(T)).await;
        }
    }

    /// Database::GetNextTableId: the table's Auto_increment, 1 when it has none.
    async fn pe_next_table_id(&self, table: &str) -> i64 {
        let Some(mut c) = self.db.conn().await else {
            return 1;
        };
        let rows: Vec<mysql_async::Row> = c
            .query(format!("SHOW TABLE STATUS LIKE '{table}'"))
            .await
            .unwrap_or_default();
        for r in rows {
            let Some(i) = r
                .columns_ref()
                .iter()
                .position(|c| c.name_str().eq_ignore_ascii_case("auto_increment"))
            else {
                continue;
            };
            let v: Option<u64> = r.get_opt(i).and_then(|v| v.ok());
            return v.filter(|&x| x > 0).unwrap_or(1) as i64;
        }
        1
    }

    /// ReloadSettings (ServerReload::Logs)
    pub async fn player_events_reload(&mut self) {
        let rows = self.pe_settings().await;
        self.pe.apply(&rows);
    }

    /// PlayerEventLogs::Process: the batch queue is flushed when its timer fires or it reached the chunk
    /// size; retention truncation runs hourly. Only when world processes the events.
    pub async fn player_events_process(&mut self) {
        if self.rules.b("Logging:PlayerEventsQSProcess") {
            return;
        }
        let rules = Rules {
            qs_process: false,
            batch_interval_secs: self
                .rules
                .i("Logging:BatchPlayerEventProcessIntervalSeconds"),
            chunk_size: self.rules.i("Logging:BatchPlayerEventProcessChunkSize"),
        };
        let fired = self.pe_batch_timer.check();
        if self.pe.due(fired, &rules) {
            let stmts = self.pe.process_batch(T);
            self.pe_run(stmts).await;
        }
        if self.pe_retention_timer.check() {
            self.pe_run(self.pe.retention(T)).await;
        }
    }

    /// ServerOP_PlayerEvent: by default world records the event itself; with
    /// Logging:PlayerEventsQSProcess queryserv does. An event with a Discord webhook also goes to UCS.
    pub fn player_event(&mut self, p: &[u8]) {
        let Some((ctx, e)) = events::decode_container(p) else {
            eq_log::error!(
                "[zone] malformed ServerOP_PlayerEvent ({} bytes) dropped",
                p.len()
            );
            return;
        };
        let t = e.event_type_id;
        if let Some(hub) = &self.events {
            let text = String::from_utf8_lossy;
            hub.publish(&eq_events::Record {
                time: e.created_at,
                type_id: t,
                type_name: &text(&e.event_type_name),
                account_id: e.account_id,
                account: &text(&ctx.account_name),
                character_id: e.character_id,
                character: &text(&ctx.character_name),
                guild_id: ctx.guild_id,
                guild: &text(&ctx.guild_name),
                zone_id: e.zone_id,
                zone: &text(&ctx.zone_short_name),
                zone_name: &text(&ctx.zone_long_name),
                instance_id: e.instance_id,
                position: [e.x, e.y, e.z, e.heading],
                data: &e.event_data,
            });
        }
        if self.rules.b("Logging:PlayerEventsQSProcess") {
            self.qs_send(crate::ops::PlayerEvent, p);
        } else {
            self.pe.queue.push(e);
        }
        if self.pe_discord_enabled(t) {
            self.ucs_send(crate::ops::PlayerEvent, p);
        }
    }

    /// PlayerEventLogs::IsEventDiscordEnabled: a webhook id is set and that webhook has a URL.
    fn pe_discord_enabled(&self, t: i32) -> bool {
        let Some(id) = usize::try_from(t)
            .ok()
            .and_then(|i| self.pe.settings.get(i))
            .map(|s| s.discord_webhook_id)
            .filter(|&i| i != 0)
        else {
            return false;
        };
        eq_log::instance()
            .webhooks()
            .iter()
            .any(|w| w.id == id && !w.webhook_url.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::db::Db;
    use crate::rules::Rules;
    use rust_queryserv::events::{Ctx, EventLog, encode_container};
    use tokio::sync::mpsc::unbounded_channel;

    fn world() -> World {
        let cfg = Config::parse(
            r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
            "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
            "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
            "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
        )
        .unwrap();
        let (tx, _rx) = unbounded_channel();
        World::new(cfg, Rules::default(), Db::offline(), tx)
    }

    fn packet(t: i32) -> Vec<u8> {
        let e = EventLog {
            event_type_id: t,
            event_type_name: b"x".to_vec(),
            event_data: b"{}".to_vec(),
            ..Default::default()
        };
        encode_container(&Ctx::default(), &e)
    }

    #[test]
    fn world_queues_the_events_it_records_and_drops_malformed_ones() {
        let mut w = world();
        w.player_event(&packet(1));
        w.player_event(b"junk");
        assert_eq!(w.pe.queue.len(), 1);
        // with queryserv processing, world keeps nothing
        w.rules.set("Logging:PlayerEventsQSProcess", "true", false);
        w.player_event(&packet(1));
        assert_eq!(w.pe.queue.len(), 1);
    }

    #[test]
    fn an_event_reaches_the_feed_with_the_names_the_zone_sent() {
        let mut w = world();
        // no feed configured: nothing to publish to
        w.player_event(&packet(1));
        let hub = eq_events::Hub::new(FEED_HELD);
        w.events = Some(hub.clone());
        let e = EventLog {
            account_id: 5,
            character_id: 77,
            zone_id: 45,
            instance_id: 2,
            x: 1.0,
            y: 2.0,
            z: 3.0,
            heading: 64.0,
            event_type_id: rust_queryserv::etl::LOOT_ITEM,
            event_type_name: b"Loot Item".to_vec(),
            event_data: br#"{"item_id":1001,"corpse_name":"a_rat`s_corpse"}"#.to_vec(),
            created_at: 1_700_000_000,
            ..Default::default()
        };
        let ctx = Ctx {
            account_name: b"acct".to_vec(),
            character_name: b"Soandso".to_vec(),
            guild_id: 9,
            guild_name: b"Guild".to_vec(),
            zone_short_name: b"qcat".to_vec(),
            zone_long_name: b"The Qeynos Aqueduct System".to_vec(),
        };
        w.player_event(&encode_container(&ctx, &e));
        w.player_event(b"junk");
        let got = hub.after(0, &eq_events::Filter::default());
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].seq, got[0].kind.as_str()), (1, "LOOT_ITEM"));
        let v: serde_json::Value = serde_json::from_str(&got[0].json).unwrap();
        assert_eq!(v["time"], 1_700_000_000);
        assert_eq!(
            (&v["account"], &v["account_id"]),
            (&"acct".into(), &5.into())
        );
        assert_eq!(
            (&v["character"], &v["character_id"]),
            (&"Soandso".into(), &77.into())
        );
        assert_eq!((&v["guild"], &v["guild_id"]), (&"Guild".into(), &9.into()));
        assert_eq!(
            (&v["zone"], &v["zone_id"], &v["instance_id"]),
            (&"qcat".into(), &45.into(), &2.into())
        );
        assert_eq!(v["zone_name"], "The Qeynos Aqueduct System");
        assert_eq!(v["heading"].as_f64(), Some(64.0));
        assert_eq!(v["data"]["item_id"], 1001);
        // the feed does not change what world records
        assert_eq!(w.pe.queue.len(), 2);
    }

    #[tokio::test]
    async fn the_batch_timer_flushes_the_queue_into_insert_statements() {
        let mut w = world();
        w.player_event(&packet(1));
        let stmts = w.pe.process_batch(T);
        assert!(String::from_utf8_lossy(&stmts[0]).starts_with("INSERT INTO player_event_logs"));
        assert!(w.pe.queue.is_empty());
    }
}
