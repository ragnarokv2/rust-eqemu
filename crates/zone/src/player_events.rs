//! Player event logs, the zone side (common/events/player_event_logs.cpp, `RecordPlayerEventLog`):
//! the settings table (`IsEventEnabled`), the cereal `ServerOP_PlayerEvent` packet built from a client and an
//! event body, and its delivery to world (default) or queryserv (`Logging:PlayerEventsQSProcess`).
//! The batch, ETL and retention half is `rust-queryserv`'s `events` module, run by world or queryserv.
//! Not ported: the Discord side (UCS) and the event types whose zone code is not ported (see PORTING_STATUS.md).

use crate::Server;
use crate::servertalk::OP_PLAYER_EVENT;
use rust_queryserv::events::{self, Ctx, EventLog, PlayerEvents};
use serde_json::Value;

/// PlayerEvent::EventType ids the zone records.
pub mod kind {
    pub const GM_COMMAND: i32 = 1;
    pub const ZONING: i32 = 2;
    pub const AA_GAIN: i32 = 3;
    pub const AA_PURCHASE: i32 = 4;
    pub const FORAGE_SUCCESS: i32 = 5;
    pub const FORAGE_FAILURE: i32 = 6;
    pub const FISH_SUCCESS: i32 = 7;
    pub const FISH_FAILURE: i32 = 8;
    pub const ITEM_DESTROY: i32 = 9;
    pub const WENT_ONLINE: i32 = 10;
    pub const WENT_OFFLINE: i32 = 11;
    pub const LEVEL_GAIN: i32 = 12;
    pub const LEVEL_LOSS: i32 = 13;
    pub const LOOT_ITEM: i32 = 14;
    pub const MERCHANT_PURCHASE: i32 = 15;
    pub const MERCHANT_SELL: i32 = 16;
    pub const GROUNDSPAWN_PICKUP: i32 = 21;
    pub const NPC_HANDIN: i32 = 22;
    pub const SKILL_UP: i32 = 23;
    pub const TASK_ACCEPT: i32 = 24;
    pub const TASK_UPDATE: i32 = 25;
    pub const TASK_COMPLETE: i32 = 26;
    pub const TRADE: i32 = 27;
    pub const SAY: i32 = 29;
    pub const REZ_ACCEPTED: i32 = 30;
    pub const DEATH: i32 = 31;
    pub const COMBINE_FAILURE: i32 = 32;
    pub const COMBINE_SUCCESS: i32 = 33;
    pub const DROPPED_ITEM: i32 = 34;
    pub const SPLIT_MONEY: i32 = 35;
    pub const POSSIBLE_HACK: i32 = 43;
    pub const KILLED_NPC: i32 = 44;
    pub const KILLED_NAMED_NPC: i32 = 45;
    pub const KILLED_RAID_NPC: i32 = 46;
}

/// A cereal `JSONOutputArchiveSingleLine` body: `{"a":1,"b":"x"}`, fields in the struct's order.
pub fn body(fields: &[(&str, Value)]) -> String {
    let mut s = String::from("{");
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&Value::from(*k).to_string());
        s.push(':');
        s.push_str(&v.to_string());
    }
    s.push('}');
    s
}

/// `body!("message" => text, "target" => name)`
#[macro_export]
macro_rules! pe_body {
    ($($k:expr => $v:expr),* $(,)?) => {
        $crate::player_events::body(&[$(($k, serde_json::Value::from($v))),*])
    };
}

impl crate::client::Client {
    /// RecordPlayerEventLog from a client method (no access to the settings): the zone drops the event on
    /// its next tick when it is off. shortcut: the body is built even for an event that is off; only used
    /// for rare events (level changes, a loot), not per-hit ones.
    pub fn player_event(&mut self, event: i32, body: impl FnOnce() -> String) {
        self.pe_pending.push((event, body()));
    }
}

/// DestroyItemEvent (cereal `save`: the augments are left out when 0).
pub fn destroy_item_body(inst: &crate::item_instance::ItemInstance, reason: &str) -> String {
    let it = &inst.item;
    let mut f: Vec<(&str, Value)> = vec![
        ("item_id", { it.ID }.into()),
        (
            "item_name",
            eq_db_repos::latin1_decode(&crate::pod::cstr(&{ it.Name })).into(),
        ),
        ("charges", inst.charges.into()),
    ];
    const AUG: [&str; 6] = [
        "augment_1_id",
        "augment_2_id",
        "augment_3_id",
        "augment_4_id",
        "augment_5_id",
        "augment_6_id",
    ];
    for (i, k) in AUG.iter().enumerate() {
        let a = inst.augment(i as u8).map_or(0, |a| a.item.ID);
        if a != 0 {
            f.push((k, a.into()));
        }
    }
    f.push(("attuned", inst.attuned.into()));
    f.push(("reason", reason.into()));
    body(&f)
}

impl Server {
    /// Send the events the clients' methods recorded.
    pub fn pe_drain(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| !c.pe_pending.is_empty())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let v = self
                .entity
                .clients
                .get_mut(&id)
                .map(|c| std::mem::take(&mut c.pe_pending))
                .unwrap_or_default();
            for (e, d) in v {
                self.record_player_event(id, e, d);
            }
        }
    }

    /// PlayerEventLogs::IsEventEnabled
    pub fn pe_enabled(&self, event: i32) -> bool {
        usize::try_from(event)
            .ok()
            .and_then(|i| self.pe.settings.get(i))
            .is_some_and(|s| s.event_enabled != 0)
    }

    /// Init (zone/main.cpp): the settings rows of the database replace the defaults.
    pub async fn load_player_event_settings(&mut self) {
        let sql = PlayerEvents::settings_select(rust_queryserv::sql::Tables::REAL);
        let rows = self.db.raw(&sql).await;
        let n = |r: &[Option<Vec<u8>>], i: usize| -> i64 {
            crate::db::cell(r, i)
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0)
        };
        let settings: Vec<events::Setting> = rows
            .iter()
            .map(|r| events::Setting {
                id: n(r, 0),
                event_name: r[1].clone().unwrap_or_default(),
                event_enabled: n(r, 2) as i8,
                retention_days: n(r, 3) as i32,
                discord_webhook_id: n(r, 4) as i32,
                etl_enabled: n(r, 5) as u8,
            })
            .collect();
        self.pe.apply(&settings);
    }

    /// QueryServ::HandleMessage ServerOP_SendPlayerEventSettings -> LoadPlayerEventSettingsFromQS
    pub fn pe_settings_from_qs(&mut self, d: &[u8]) {
        match events::decode_settings(d) {
            Some(v) => {
                self.pe.apply(&v);
                crate::log!(
                    Info,
                    "Loaded {} PlayerEventLogSettings from queryserv",
                    v.len()
                );
            }
            None => crate::log!(
                Error,
                "ServerOP_SendPlayerEventSettings: packet size mismatch or malformed"
            ),
        }
    }

    /// PlayerEvent::DEATH (a separate function: its locals stay out of the death handler's debug frame)
    #[inline(never)]
    pub fn pe_death(
        &mut self,
        id: u16,
        source: u16,
        damage: i64,
        skill: usize,
        spell: Option<u16>,
    ) {
        if !self.pe_enabled(kind::DEATH) {
            return;
        }
        let killer = self
            .mob_name(source)
            .map(|n| eq_db_repos::latin1_decode(&n));
        let spell_name = spell
            .and_then(|s| self.spells.get(s))
            .map(|s| s.name.clone());
        let skill_name = crate::gm_names::SKILL_NAMES
            .iter()
            .find(|(k, _)| usize::from(*k) == skill)
            .map(|(_, n)| (*n).to_string());
        let data = pe_body!(
            "killer_id" => if killer.is_some() { u32::from(source) } else { 0 },
            "killer_name" => killer.unwrap_or_else(|| "No Killer".into()),
            "damage" => damage,
            "spell_id" => spell.map_or(0, u32::from),
            "spell_name" => spell_name.unwrap_or_else(|| "No Spell".into()),
            "skill_id" => skill as i32,
            "skill_name" => skill_name.unwrap_or_else(|| "No Skill".into()),
        );
        self.record_player_event(id, kind::DEATH, data);
    }

    /// PlayerEvent::LOOT_ITEM from an NPC corpse: the augment ids are left out when 0
    #[inline(never)]
    pub fn pe_loot(&mut self, id: u16, corpse: u16, inst: &crate::item_instance::ItemInstance) {
        if !self.pe_enabled(kind::LOOT_ITEM) {
            return;
        }
        let it = &inst.item;
        let mut f: Vec<(&str, Value)> = vec![
            ("item_id", { it.ID }.into()),
            (
                "item_name",
                eq_db_repos::latin1_decode(&crate::pod::cstr(&{ it.Name })).into(),
            ),
            ("charges", inst.charges.into()),
        ];
        const AUG: [&str; 6] = [
            "augment_1_id",
            "augment_2_id",
            "augment_3_id",
            "augment_4_id",
            "augment_5_id",
            "augment_6_id",
        ];
        for (i, k) in AUG.iter().enumerate() {
            let a = inst.augment(i as u8).map_or(0, |a| a.item.ID);
            if a != 0 {
                f.push((k, a.into()));
            }
        }
        let (npc_id, cname) = self.entity.corpses.get(&corpse).map_or((0, vec![]), |c| {
            (
                c.loot.npc_type_id,
                crate::npc::remove_numbers(&crate::pod::cstr(&c.spawn.spawn.name)),
            )
        });
        f.push(("npc_id", npc_id.into()));
        f.push(("corpse_name", eq_db_repos::latin1_decode(&cname).into()));
        self.record_player_event(id, kind::LOOT_ITEM, body(&f));
    }

    /// PlayerEvent::TASK_ACCEPT
    #[inline(never)]
    pub fn pe_task_accept(&mut self, id: u16, mob: u16, task_id: u32, title: &str) {
        if !self.pe_enabled(kind::TASK_ACCEPT) {
            return;
        }
        let npc = self
            .entity
            .npcs
            .get(&mob)
            .map(|n| (n.npc_type.npc_id, self.clean_name(mob)));
        let (npc_id, npc_name) = npc.map_or((0, "No NPC".to_string()), |(i, n)| {
            (i, eq_db_repos::latin1_decode(&n))
        });
        let data = pe_body!("npc_id" => npc_id, "npc_name" => npc_name, "task_id" => task_id, "task_name" => title);
        self.record_player_event(id, kind::TASK_ACCEPT, data);
    }

    /// PlayerEvent::TASK_UPDATE / TASK_COMPLETE
    #[inline(never)]
    pub fn pe_task_progress(
        &mut self,
        id: u16,
        event: i32,
        task_id: u32,
        title: &str,
        activity: u32,
        done: u32,
    ) {
        if !self.pe_enabled(event) {
            return;
        }
        let data = pe_body!("task_id" => task_id, "task_name" => title, "activity_id" => activity, "done_count" => done);
        self.record_player_event(id, event, data);
    }

    /// PlayerEvent::ZONING
    #[inline(never)]
    pub fn pe_zoning(
        &mut self,
        id: u16,
        to_long: &str,
        to_short: &str,
        to_zone: u32,
        to_instance: u32,
        to_version: u32,
    ) {
        if !self.pe_enabled(kind::ZONING) {
            return;
        }
        let Some(cz) = self.zone.as_ref() else { return };
        let data = pe_body!(
            "from_zone_long_name" => cz.long_name.clone(),
            "from_zone_short_name" => cz.short_name.clone(),
            "from_zone_id" => cz.zone_id as i32,
            "from_instance_id" => cz.instance_id as i32,
            "from_instance_version" => cz.instance_version as i32,
            "to_zone_long_name" => to_long,
            "to_zone_short_name" => to_short,
            "to_zone_id" => to_zone as i32,
            "to_instance_id" => to_instance as i32,
            "to_instance_version" => to_version as i32,
        );
        self.record_player_event(id, kind::ZONING, data);
    }

    /// PlayerEvent::REZ_ACCEPTED
    #[inline(never)]
    pub fn pe_rez(&mut self, id: u16, rezzer: &[u8], spell: u16) {
        if !self.pe_enabled(kind::REZ_ACCEPTED) {
            return;
        }
        let spell_name = self
            .spells
            .get(spell)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let data = pe_body!("resurrecter_name" => eq_db_repos::latin1_decode(rezzer), "spell_name" => spell_name, "spell_id" => u32::from(spell));
        self.record_player_event(id, kind::REZ_ACCEPTED, data);
    }

    /// GetName() of whatever the client targets, "NONE" without a target.
    pub fn pe_target_name(&self, id: u16) -> String {
        let t = self.entity.clients.get(&id).and_then(|c| c.combat.target);
        let name = t.and_then(|t| {
            self.entity
                .clients
                .get(&t)
                .map(|c| c.name.clone())
                .or_else(|| self.entity.npcs.get(&t).map(|n| n.name.clone()))
        });
        name.map_or("NONE".into(), |n| eq_db_repos::latin1_decode(&n))
    }

    /// command_realdispatch: the GM command event, unless `Logging:PlayerEventsIgnoreGMCommands` names it.
    pub fn pe_gm_command(&mut self, id: u16, command: &str, message: &[u8]) {
        if !self.pe_enabled(kind::GM_COMMAND) {
            return;
        }
        let ignore = self.rules.s("Logging:PlayerEventsIgnoreGMCommands");
        if ignore
            .split(',')
            .any(|c| command.contains(&c.to_lowercase()))
        {
            return;
        }
        let data = pe_body!("message" => eq_db_repos::latin1_decode(message), "target" => self.pe_target_name(id));
        self.record_player_event(id, kind::GM_COMMAND, data);
    }

    /// The MERCHANT_PURCHASE / MERCHANT_SELL event of the platinum merchant window.
    pub fn pe_merchant(
        &mut self,
        id: u16,
        event: i32,
        npc: u16,
        item: &crate::item_data::ItemData,
        charges: i16,
        cost: u32,
    ) {
        if !self.pe_enabled(event) {
            return;
        }
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let (npc_id, merchant_type) = (n.npc_type.npc_id, n.npc_type.merchanttype);
        let name = eq_db_repos::latin1_decode(&self.clean_name(npc));
        let balance = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.get_carried_money());
        let data = pe_body!(
            "npc_id" => npc_id,
            "merchant_name" => name,
            "merchant_type" => merchant_type,
            "item_id" => { item.ID },
            "item_name" => eq_db_repos::latin1_decode(&crate::pod::cstr(&{ item.Name })),
            "charges" => charges,
            "cost" => cost,
            "alternate_currency_id" => 0u32,
            "player_money_balance" => balance,
            "player_currency_balance" => 0u64,
        );
        self.record_player_event(id, event, data);
    }

    /// RecordPlayerEventLogWithClient: nothing when the event is off; else the packet goes to queryserv
    /// when it processes the events, else to world.
    pub fn record_player_event(&mut self, client_id: u16, event: i32, data: String) {
        if !self.pe_enabled(event) {
            return;
        }
        let Some(zone) = self.zone.as_ref() else {
            return;
        };
        let (zone_id, instance_id) = (zone.zone_id as i32, zone.instance_id as i32);
        let (short, long) = (zone.short_name.clone(), zone.long_name.clone());
        let Some(c) = self.entity.clients.get(&client_id) else {
            return;
        };
        let guild_name = self
            .guilds
            .get_guild_name(c.guild_id)
            .unwrap_or("")
            .to_string();
        let ctx = Ctx {
            account_name: c.account_name.clone(),
            character_name: c.name.clone(),
            guild_id: c.guild_id as i64,
            guild_name: guild_name.into_bytes(),
            zone_short_name: short.into_bytes(),
            zone_long_name: long.into_bytes(),
        };
        let e = EventLog {
            account_id: c.account_id as i64,
            character_id: c.character_id as i64,
            zone_id,
            instance_id,
            x: c.position[0],
            y: c.position[1],
            z: c.position[2],
            heading: c.position[3],
            event_type_id: event,
            event_type_name: events::EVENT_NAMES[event as usize].into(),
            // RecordEvent: a body that mentions "noop" is stored as {}
            event_data: if data.contains("noop") {
                "{}".into()
            } else {
                data
            }
            .into_bytes(),
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
            ..Default::default()
        };
        let pkt = events::encode_container(&ctx, &e);
        if self.rules.b("Logging:PlayerEventsQSProcess") {
            self.qs.send(OP_PLAYER_EVENT, &pkt);
        } else {
            self.world.send(OP_PLAYER_EVENT, &pkt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState};
    use crate::servertalk::LinkEvent;

    fn setup() -> (Server, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>, u16) {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = 9;
        c.account_id = 4;
        c.name = b"Tester".to_vec();
        c.client_state = ClientState::Connected;
        c.position = [1.5, -2.0, 3.0, 128.0];
        let id = s.entity.add_client(c);
        (s, rx, id)
    }

    fn frame(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>) -> Option<(u16, Vec<u8>)> {
        let f = rx.try_recv().ok()?;
        let (op, d) = eq_servertalk::parse_message(&f[5..])?;
        Some((op, d.to_vec()))
    }

    #[test]
    fn body_is_cereal_single_line() {
        assert_eq!(
            pe_body!("message" => "#zone \"x\"", "target" => "Bob", "n" => 3),
            r##"{"message":"#zone \"x\"","target":"Bob","n":3}"##
        );
    }

    #[tokio::test]
    async fn an_enabled_event_goes_to_world_and_a_disabled_one_does_not() {
        let (mut s, mut rx, id) = setup();
        // SAY (29) starts disabled, GM_COMMAND (1) enabled
        s.record_player_event(id, kind::SAY, pe_body!("message" => "hi", "target" => ""));
        assert!(frame(&mut rx).is_none());
        s.record_player_event(
            id,
            kind::GM_COMMAND,
            pe_body!("message" => "#zone", "target" => "none"),
        );
        let (op, d) = frame(&mut rx).unwrap();
        assert_eq!(op, OP_PLAYER_EVENT);
        let e = events::decode_player_event(&d).unwrap();
        assert_eq!((e.account_id, e.character_id, e.zone_id), (4, 9, 2));
        assert_eq!((e.x, e.heading), (1.5, 128.0));
        assert_eq!(e.event_type_name, b"GM Command");
        assert_eq!(e.event_data, br##"{"message":"#zone","target":"none"}"##);
        // a settings push from queryserv turns SAY on
        let mut p = PlayerEvents::new();
        p.settings[kind::SAY as usize].event_enabled = 1;
        s.pe_settings_from_qs(&events::settings_packet(&p.settings));
        s.record_player_event(id, kind::SAY, pe_body!("message" => "hi", "target" => ""));
        assert!(frame(&mut rx).is_some());
    }

    #[tokio::test]
    async fn the_qs_rule_sends_to_queryserv_instead() {
        let (mut s, mut wrx, id) = setup();
        let (tx, mut qrx) = tokio::sync::mpsc::unbounded_channel();
        s.qs.on_event(&LinkEvent::Connected(tx));
        s.rules.set("Logging:PlayerEventsQSProcess", "true");
        s.record_player_event(
            id,
            kind::GM_COMMAND,
            pe_body!("message" => "x", "target" => ""),
        );
        assert!(frame(&mut wrx).is_none());
        assert_eq!(frame(&mut qrx).unwrap().0, OP_PLAYER_EVENT);
    }
}
