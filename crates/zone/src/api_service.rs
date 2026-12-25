//! The zone's websocket API (zone/api_service.cpp over common/net/websocket_server.cpp), what the Spire admin
//! tool reads a running zone with. main.cpp opens it on `TelnetIP`:`ZonePort` (TCP, beside the client UDP
//! socket) on the first loop pass that has a zone port.
//!
//! Each connection is a task of its own; a text frame is handed to the zone loop as an [`ApiCall`] (with the
//! connection's login and subscriptions), the loop answers it from [`Server`] and hands the connection back.
//! Log lines go to the subscribed connections through the zone's broadcast (`RegisterApiLogEvent`).
//!
//! Frames: `{"method","params","id"}` in, `{"type":"method","data","method","id","execution_time"}` out, or
//! `{"type":"method","error","execution_time"}`; events are `{"type":"event","event","data"}`.

use std::cell::RefCell;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use serde_json::{Map, Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::Server;
use crate::client::ClientState;
use crate::log;
use crate::mob::MobState;
use crate::npc::Npc;

/// `WebsocketSubscriptionEvent`: SubscriptionEventNone, SubscriptionEventLog, SubscriptionEventMax
pub const SUBSCRIPTION_EVENT_LOG: usize = 1;
pub const SUBSCRIPTION_EVENT_MAX: usize = 2;
/// the status every method of `RegisterApiService` and the log event require
pub const API_STATUS: i32 = 50;
/// `AccountStatus::Max`: what a login gives (WebsocketServer::Login ignores the account's own status)
const ACCOUNT_STATUS_MAX: i32 = 255;

/// `WebsocketServerConnection`'s login and subscriptions.
#[derive(Clone, Debug, Default)]
pub struct Conn {
    pub authorized: bool,
    pub account_name: String,
    pub account_id: u32,
    pub status: i32,
    pub remote_ip: String,
    pub subscriptions: [bool; SUBSCRIPTION_EVENT_MAX],
}

/// A text frame for the zone loop to answer: the connection comes back with the reply.
pub struct ApiCall {
    pub conn: Conn,
    pub text: String,
    pub reply: oneshot::Sender<(Conn, String)>,
}

/// A zone's log lines for its subscribed connections: (event, frame).
pub(crate) type LogEvents = broadcast::Sender<(usize, String)>;

/// The zone loop's end of the API: the calls of every connection, and whether the listener was opened.
pub struct ApiService {
    pub tx: mpsc::UnboundedSender<ApiCall>,
    pub rx: Option<mpsc::UnboundedReceiver<ApiCall>>,
    events: LogEvents,
    opened: bool,
}

impl ApiService {
    pub fn new() -> ApiService {
        let (tx, rx) = mpsc::unbounded_channel();
        ApiService {
            tx,
            rx: Some(rx),
            events: broadcast::channel(1024).0,
            opened: false,
        }
    }
}

impl Default for ApiService {
    fn default() -> Self {
        Self::new()
    }
}

/// `CheckLogin`'s answer (`WebsocketLoginStatus`)
#[derive(Debug, Default)]
struct LoginStatus {
    logged_in: bool,
    account_name: String,
    account_id: u32,
    #[allow(dead_code)]
    // kept as the C++ does: WebsocketServer::Login gives AccountStatus::Max instead
    status: i32,
}

// The console handler is one per process, but a C++ zone is a process and its subscribers get its own lines:
// the lines a thread logs go to the zone that runs on it (a zone of `rust-server` is one thread, and hands its
// channel to the threads it starts).
thread_local!(static ZONE_EVENTS: RefCell<Option<LogEvents>> = const { RefCell::new(None) });

// The shared save queue runs the jobs of every zone on one thread, many at a time: the zone's channel is a
// job's, not the thread's.
tokio::task_local!(static JOB_EVENTS: Option<LogEvents>);

/// `rust-zone`: the process is the one zone, so its other threads log to it too.
static PROCESS_EVENTS: OnceLock<LogEvents> = OnceLock::new();

/// `RegisterApiLogEvent`: every console line becomes a SubscriptionEventLog event for status 50 and up. The
/// handler set before (a test's) still gets the lines.
pub fn register_api_log_event() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let ls = eq_log::instance();
        let prev = ls.console_handler();
        ls.set_console_handler(Arc::new(move |c, msg: &str| {
            if let Some(p) = &prev {
                p(c, msg);
            }
            let zone = JOB_EVENTS
                .try_with(Clone::clone)
                .ok()
                .flatten()
                .or_else(|| ZONE_EVENTS.try_with(|z| z.borrow().clone()).ok().flatten());
            let Some(tx) = zone.as_ref().or_else(|| PROCESS_EVENTS.get()) else {
                return;
            };
            if tx.receiver_count() > 0 {
                let data = json!({"log_category": c as u16, "msg": msg});
                let _ = tx.send((
                    SUBSCRIPTION_EVENT_LOG,
                    event_frame(SUBSCRIPTION_EVENT_LOG, data),
                ));
            }
        }));
    });
}

/// Where this thread's lines go, to give to a thread a zone starts (`join_zone_log_events`).
pub(crate) fn zone_log_events() -> Option<LogEvents> {
    ZONE_EVENTS.with_borrow(Clone::clone)
}

/// Runs `job` with its lines going to the zone that `events` came from.
pub(crate) async fn with_zone_log_events<F: Future>(
    events: Option<LogEvents>,
    job: F,
) -> F::Output {
    JOB_EVENTS.scope(events, job).await
}

/// Sends this thread's lines to the zone that `events` came from.
pub(crate) fn join_zone_log_events(events: Option<LogEvents>) {
    ZONE_EVENTS.set(events);
}

/// `WebsocketServer::DispatchEvent`'s frame
fn event_frame(evt: usize, data: Value) -> String {
    json!({"type": "event", "event": evt, "data": data}).to_string()
}

/// Json::Value::asInt: null 0, numbers truncated, anything else throws
fn as_int(v: &Value) -> Result<i64, ()> {
    match v {
        Value::Null => Ok(0),
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => Ok(n
            .as_i64()
            .unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64)),
        _ => Err(()),
    }
}

/// Json::Value::asString of a login parameter (null is "")
fn as_string(v: &Value) -> Result<String, ()> {
    match v {
        Value::Null => Ok(String::new()),
        Value::String(s) => Ok(s.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(v.to_string()),
        _ => Err(()),
    }
}

/// A `Json::Value` that rows were appended to: null when there were none.
fn list(rows: Vec<Value>) -> Value {
    if rows.is_empty() {
        Value::Null
    } else {
        Value::Array(rows)
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Fills the keys a row has no Rust value for with the C++ type's default.
fn defaults(row: &mut Value, zero: &[&str], no: &[&str]) {
    let Value::Object(m) = row else { return };
    for k in zero {
        m.entry(*k).or_insert(json!(0));
    }
    for k in no {
        m.entry(*k).or_insert(json!(false));
    }
}

/// `json!` for the long rows (json! recurses once per key)
macro_rules! obj {
    ({ $($k:literal : $v:expr),* $(,)? }) => {{
        let mut m = Map::new();
        $( m.insert($k.into(), json!($v)); )*
        Value::Object(m)
    }};
}

const LOADED: &str = "Zone must be loaded to invoke this call";

// shortcut: these mob getters are not kept in the port (or have side effects: TryDeathSave, CalcFearResistChance); they read as the C++ type's default
#[rustfmt::skip]
const MOB_ZERO: &[&str] = &[
    "ac_softcap", "ac_sum", "active_light_type", "aura_slots", "base_fear_speed", "best_melee_skill",
    "calc_fear_resist_chance", "calc_resist_chance_bonus", "class_level_factor", "class_race_ac_bonus",
    "compute_defense", "count_dispellable_buffs", "cripp_blow_chance", "cwp", "cwpp", "dont_buff_me_before",
    "dont_cure_me_before", "dont_dot_me_before", "dont_heal_me_before", "dont_root_me_before",
    "dont_snare_me_before", "equipment_light_type", "fear_speed", "flurry_chance", "innate_light_type",
    "item_hp_bonuses", "mana_ratio", "melee_mitigation", "mitigation_ac", "movespeed", "orig_level",
    "pet_id", "run_anim_speed", "snared_amount", "spell_hp_bonuses", "spell_light_type", "spell_x",
    "spell_y", "spell_z", "temp_pet_count", "trap_slots",
];
#[rustfmt::skip]
const MOB_FALSE: &[&str] = &[
    "can_block_spell", "check_last_los_state", "has_disc_buff", "has_free_aura_slots",
    "has_free_trap_slots", "has_mgb", "has_numhits", "has_pet", "has_pet_affinity", "has_project_illusion",
    "has_projectile_attack", "has_shield_equipped", "has_special_abilities", "has_tar_reflection",
    "has_temp_pets_active", "has_two_hand_blunt_equipped", "has_two_hander_equipped", "hate_summon",
    "improved_taunt", "is_animation", "is_enraged", "is_familiar", "is_grouped", "is_looting",
    "is_off_hand_atk", "is_raid_grouped", "is_stunned", "is_tar_lock_pet", "is_tared",
    "qglobal", "sanctuary", "try_death_save", "try_divine_save", "try_spell_on_death",
    "update_active_light",
];
// shortcut: these client getters are not kept in the port; they read as the C++ type's default
#[rustfmt::skip]
const CLIENT_ZERO: &[&str] = &[
    "aa_percent", "aaxp", "act_agi", "act_cha", "act_dex", "act_int",
    "act_sta", "act_str", "act_wis", "active_task_count", "aggro_count", "base_agi",
    "base_cha", "base_corrup", "base_dex", "base_hp", "base_int", "base_ph_r", "base_sta", "base_str",
    "base_wis", "calc_atk", "calc_base_mana", "calc_current_weight", "calc_endurance_regen_cap",
    "calc_hp_regen_cap", "calc_mana_regen_cap", "calc_max_mana", "char_max_level_from_bucket",
    "char_max_level_from_q_global", "client_version_bit", "corpse_count", "ebon_crystals",
    "endurance_percent", "interrogate_inv_state", "last_inv_snapshot_time", "level_regen", "max_x_tars",
    "merc_id", "merc_slot", "next_inv_snapshot_time", "num_mercs", "pending_guild_invitation",
    "proximity_x", "proximity_y", "proximity_z", "pvp_points", "radiant_crystals",
    "raw_item_ac", "required_aa_experience", "total_atk", "weight",
];
#[rustfmt::skip]
const CLIENT_FALSE: &[&str] = &[
    "aggro_meter_available", "can_fast_regen", "can_fish", "can_med_on_horse", "check_can_unsuspend_merc",
    "check_double_attack", "check_double_ranged_attack", "check_dual_wield", "check_trade_non_droppable",
    "check_triple_attack", "feigned", "group_leadership_aa_health_enhancement",
    "group_leadership_aa_health_regeneration", "group_leadership_aa_mana_enhancement",
    "group_leadership_aa_offense_enhancement", "has_adventure_data", "hungry", "is_buyer",
    "is_dragging_corpse", "is_hovering_for_respawn", "is_ld", "is_leadership_exp_on", "is_medding",
    "is_on_adventure", "is_rezz_pending", "is_starved", "is_tracking", "is_trader", "is_unconscious",
    "merc_only_or_no_group", "pending_adventure_create", "pending_adventure_door_click",
    "pending_adventure_leave", "pending_adventure_request", "save_currency", "save_task_state", "thirsty",
];

/// The connection task: frames go to the zone loop, subscribed events come back, a ping every 5 s.
async fn connection(
    mut socket: WebSocket,
    addr: SocketAddr,
    tx: mpsc::UnboundedSender<ApiCall>,
    events: LogEvents,
) {
    let mut conn = Conn {
        remote_ip: addr.ip().to_string(),
        ..Default::default()
    };
    let mut evs = events.subscribe();
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            m = socket.recv() => match m {
                Some(Ok(Message::Text(t))) => {
                    let (reply, back) = oneshot::channel();
                    let call = ApiCall { conn: std::mem::take(&mut conn), text: t.to_string(), reply };
                    if tx.send(call).is_err() {
                        break;
                    }
                    let Ok((c, out)) = back.await else { break };
                    conn = c;
                    if socket.send(Message::Text(out.into())).await.is_err() {
                        break;
                    }
                }
                Some(Ok(_)) => {}
                _ => break,
            },
            e = evs.recv() => match e {
                Ok((evt, frame)) => {
                    if conn.status >= API_STATUS && conn.subscriptions[evt]
                        && socket.send(Message::Text(frame.into())).await.is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            },
            _ = ping.tick() => {
                if socket.send(Message::Ping("keepalive".into())).await.is_err() {
                    break;
                }
            }
        }
    }
}

impl Server {
    /// main.cpp: `ws_server = std::make_unique<EQ::Net::WebsocketServer>(Config->TelnetIP, Config->ZonePort)` and
    /// `RegisterApiService(ws_server)`, once, on the first loop pass with a zone port.
    pub(crate) async fn start_api_service(&mut self) {
        if self.api.opened || self.cfg.zone_port == 0 {
            return;
        }
        self.api.opened = true;
        let (ip, port) = (self.cfg.telnet_ip.clone(), self.cfg.zone_port);
        log!(
            Info,
            "Websocket Server listener started on address [{ip}] port [{port}]"
        );
        let listener = match tokio::net::TcpListener::bind((ip.as_str(), port)).await {
            Ok(l) => l,
            Err(e) => {
                log!(Warning, "Unable to bind websocket port [{port}]: {e}");
                return;
            }
        };
        register_api_log_event();
        if self.hosted.is_none() {
            let _ = PROCESS_EVENTS.set(self.api.events.clone());
        }
        let (tx, events) = (self.api.tx.clone(), self.api.events.clone());
        // websocketpp answers the upgrade on any path
        let app = axum::Router::new()
            .fallback(
                |ws: WebSocketUpgrade,
                 ConnectInfo(addr): ConnectInfo<SocketAddr>,
                 State((tx, events)): State<(mpsc::UnboundedSender<ApiCall>, LogEvents)>| async move {
                    ws.on_upgrade(move |s| connection(s, addr, tx, events))
                },
            )
            .with_state((tx, events));
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
    }

    /// The zone's log lines from now on, as its websocket connections get them: (event, frame).
    pub fn subscribe_log(&self) -> broadcast::Receiver<(usize, String)> {
        self.api.events.subscribe()
    }

    /// The log lines of this thread go to this zone's subscribers from now on: before the zone boots, so
    /// that the script thread the boot starts is given them.
    pub(crate) fn follow_log(&self) {
        register_api_log_event();
        ZONE_EVENTS.set(Some(self.api.events.clone()));
    }

    /// Answers one frame of a connection (the zone loop's arm for [`ApiCall`]).
    pub async fn api_call(&mut self, call: ApiCall) {
        let mut conn = call.conn;
        let out = self.api_on_message(&mut conn, &call.text).await;
        let _ = call.reply.send((conn, out));
    }

    /// `WebsocketServerConnection::OnMessage` and `WebsocketServerConnection::SendResponse`: the reply frame
    pub async fn api_on_message(&mut self, conn: &mut Conn, payload: &str) -> String {
        let t0 = Instant::now();
        let mut response = match serde_json::from_str::<Value>(payload) {
            Ok(root) => {
                let method = root["method"].as_str().unwrap_or("").to_string();
                let params = root["params"].clone();
                match self.api_handle_request(conn, &method, &params).await {
                    Ok(data) => {
                        let mut r = json!({"type": "method", "data": data, "method": method});
                        if let Some(id) = root["id"].as_str().filter(|id| !id.is_empty()) {
                            r["id"] = json!(id);
                        }
                        r
                    }
                    Err(e) => json!({"type": "method", "error": e}),
                }
            }
            Err(e) => json!({"type": "method", "error": e.to_string()}),
        };
        response["execution_time"] = json!(format!("{:.6}", t0.elapsed().as_secs_f64()));
        response.to_string()
    }

    /// `EQ::Net::WebsocketServer::HandleRequest`
    async fn api_handle_request(
        &mut self,
        conn: &mut Conn,
        method: &str,
        params: &Value,
    ) -> Result<Value, String> {
        if method != "login" && !conn.authorized {
            return Err("Not logged in".into());
        }
        // login, subscribe and unsubscribe need status 0
        match method {
            "login" => return self.api_login(conn, params).await,
            "subscribe" | "unsubscribe" => {
                return api_subscribe(conn, params, method == "subscribe");
            }
            _ => {}
        }
        if !API_METHODS.contains(&method) {
            return Err("Unknown Method".into());
        }
        if API_STATUS > conn.status {
            return Err("Status too low".into());
        }
        self.api_method(method, params)
    }

    /// `EQ::Net::WebsocketServer::Login`
    async fn api_login(&mut self, conn: &mut Conn, params: &Value) -> Result<Value, String> {
        let err = || "Unable to process login request".to_string();
        let user = as_string(&params[0]).map_err(|_| err())?;
        let pass = as_string(&params[1]).map_err(|_| err())?;
        let r = self.check_login(&user, &pass).await;
        let local = conn.remote_ip == "127.0.0.1" || conn.remote_ip == "::";
        if r.logged_in {
            *conn = Conn {
                authorized: true,
                account_name: r.account_name,
                account_id: r.account_id,
                status: ACCOUNT_STATUS_MAX,
                ..std::mem::take(conn)
            };
        } else if user == "admin" && local {
            // the default handler's name: CheckLogin's answer for a failed login has none
            *conn = Conn {
                authorized: true,
                account_name: r.account_name,
                account_id: 0,
                status: ACCOUNT_STATUS_MAX,
                ..std::mem::take(conn)
            };
        } else {
            *conn = Conn {
                authorized: false,
                account_name: String::new(),
                account_id: 0,
                status: 0,
                ..std::mem::take(conn)
            };
            return Ok(json!({"status": "Not Authorized"}));
        }
        Ok(json!({"status": "Ok"}))
    }

    /// `CheckLogin`: `Database::CheckLogin` with the "eqemu" login server (plain or MD5 password)
    async fn check_login(&self, username: &str, password: &str) -> LoginStatus {
        use eq_db_repos::escape;
        use eq_db_repos::tables::account::Account;
        if username.len() >= 50 || password.len() >= 50 {
            return LoginStatus::default();
        }
        let r: crate::db::R<Vec<Account>> = async {
            let mut c = self.db.conn().await?;
            self.db
                .repo::<Account>()
                .get_where(
                    &mut c,
                    &format!(
                        "`name` = '{}' AND `ls_id` = '{}' AND `password` IS NOT NULL AND LENGTH(`password`) > 0 AND (`password` = '{}' OR `password` = MD5('{}'))",
                        escape(username),
                        "eqemu",
                        escape(password),
                        escape(password)
                    ),
                )
                .await
        }
        .await;
        let l = crate::db::ok(r, "AccountRepository::GetWhere");
        match l.first() {
            Some(a) if a.id != 0 => LoginStatus {
                logged_in: true,
                account_name: a.name.clone(),
                account_id: a.id as u32,
                status: a.status,
            },
            _ => LoginStatus::default(),
        }
    }

    /// `RegisterApiService`'s method table (each needs status 50)
    fn api_method(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        if !self.is_zone_loaded() || self.zone.as_ref().is_some_and(|z| z.zone_id == 0) {
            return Err(LOADED.into());
        }
        Ok(match method {
            "get_packet_statistics" => self.api_get_packet_statistics(),
            "get_opcode_list" => api_get_opcode_list(),
            "get_npc_list_detail" => self.api_get_npc_list_detail(),
            "get_door_list_detail" => self.api_get_door_list_detail(),
            "get_corpse_list_detail" => self.api_get_corpse_list_detail(),
            "get_object_list_detail" => self.api_get_object_list_detail(),
            "get_mob_list_detail" => self.api_get_mob_list_detail(),
            "get_client_list_detail" => self.api_get_client_list_detail(),
            "get_zone_attributes" => self.api_get_zone_attributes(),
            "get_logsys_categories" => api_get_logsys_categories(),
            "set_logging_level" => api_set_logging_level(params),
            _ => return Err("Unknown Method".into()),
        })
    }

    /// `ApiGetPacketStatistics`
    fn api_get_packet_statistics(&self) -> Value {
        let rows = self
            .entity
            .clients
            .iter()
            .filter_map(|(id, c)| {
                let st = self.net.as_ref()?.peers.get(&c.addr)?.conn.stats();
                let loss = |a: u64, b: u64| 100.0 * (1.0 - a as f64 / b as f64);
                Some(obj!({
                    "client_id": id,
                    "client_name": self.clean_name_s(*id),
                    "seconds_since_reset": st.created.elapsed().as_secs_f64(),
                    "sent_bytes": st.sent_bytes,
                    "receive_bytes": st.recv_bytes,
                    "min_ping": st.min_ping,
                    "max_ping": st.max_ping,
                    "last_ping": st.last_ping,
                    "average_ping": st.avg_ping,
                    "realtime_receive_packets": st.recv_packets,
                    "realtime_sent_packets": st.sent_packets,
                    "sync_recv_packets": st.sync_recv_packets,
                    "sync_sent_packets": st.sync_sent_packets,
                    "sync_remote_recv_packets": st.sync_remote_recv_packets,
                    "sync_remote_sent_packets": st.sync_remote_sent_packets,
                    "packet_loss_in": loss(st.sync_recv_packets, st.sync_remote_sent_packets),
                    "packet_loss_out": loss(st.sync_remote_recv_packets, st.sync_sent_packets),
                    "resent_packets": st.resent_packets,
                    "resent_fragments": st.resent_fragments,
                    "resent_non_fragments": st.resent_full,
                    "dropped_datarate_packets": st.dropped_datarate_packets,
                    // shortcut: the stream keeps no per-opcode counts (SentCount / RecvCount); an empty Json::Value is null
                    "sent_packet_types": Value::Null,
                    "receive_packet_types": Value::Null,
                }))
            })
            .collect();
        list(rows)
    }

    /// `ApiGetNpcListDetail`
    fn api_get_npc_list_detail(&self) -> Value {
        let rows = self
            .entity
            .npcs
            .iter()
            .map(|(id, n)| {
                let t = &n.npc_type;
                let cd = &t.combat;
                let p = n.position;
                let mut row = obj!({
                    "id": id,
                    "clean_name": self.clean_name_s(*id),
                    "x": p[0], "y": p[1], "z": p[2], "heading": p[3],
                    "accuracy_rating": cd.accuracy,
                    "ai_has_spells": n.spell_ai.is_some(),
                    "ai_has_spells_effects": !n.spell_effects.is_empty(),
                    "attack_delay": cd.attack_delay,
                    "attack_speed": cd.attack_speed,
                    "avoidance_rating": cd.avoidance,
                    "combat_event": n.ai.combat_event,
                    "copper": n.loot_coin.copper,
                    "count_loot": n.loot_items.len(),
                    "drops_global_loot": !t.skip_global_loot,
                    "gold": n.loot_coin.gold,
                    "grid": n.wp.grid,
                    "is_animal": n.bodytype == 21,
                    "is_ldon_locked": n.ldon.locked,
                    "is_ldon_trap_detected": n.ldon.detected,
                    "is_ldon_trapped": n.ldon.trapped,
                    "is_merchant_open": n.merchant_open,
                    "is_not_targetable_with_hotkey": n.no_target_hotkey,
                    "is_taunting": n.is_taunting(),
                    "ldon_locked_skill": n.ldon.locked_skill,
                    "ldon_trap_spell_id": n.ldon.spell_id,
                    "ldon_trap_type": n.ldon.trap_type,
                    "loottable_id": t.loottable_id,
                    "max_dmg": cd.max_damage,
                    "max_wp": n.wp.max_wp,
                    "min_damage": cd.min_damage,
                    "min_dmg": cd.min_damage,
                    "npc_spells_effects_id": t.npc_spells_effects_id,
                    "npc_spells_id": t.npc_spells_id,
                    "npchp_regen": cd.hp_regen,
                    "number_of_attacks": cd.attack_count,
                    "pet_spell_id": n.pet.as_ref().map_or(0, |p| p.spell_id),
                    "platinum": n.loot_coin.platinum,
                    "prim_skill": cd.skill,
                    "raw_ac": cd.ac,
                    "sec_skill": cd.secondary_skill,
                    "silver": n.loot_coin.silver,
                    "slow_mitigation": cd.slow_mitigation,
                    "spawn_group_id": n.spawn_group_id,
                    "swarm_owner": n.swarm.as_ref().map_or(0, |s| s.owner),
                    "swarm_target": n.swarm.as_ref().map_or(0, |s| s.target),
                    "waypoint_max": n.wp.max_wp,
                    "npc_aggro": n.npc_aggro,
                });
                // shortcut: no ammo file, base damage, guard state, private corpse, proximity (its keys are left out
                // as when IsProximitySet is false), mercenary or ranged skill kept per NPC in the port
                defaults(
                    &mut row,
                    &[
                        "ammo_id_file",
                        "base_damage",
                        "num_merc_types",
                        "num_mercs",
                        "ranged_skill",
                    ],
                    &["has_private_corpse", "is_guarding", "is_proximity_set"],
                );
                row
            })
            .collect();
        list(rows)
    }

    /// `ApiGetDoorListDetail`
    fn api_get_door_list_detail(&self) -> Value {
        let rows = self
            .entity
            .doors
            .values()
            .map(|d| {
                let r = &d.row;
                obj!({
                    "door_name": r.name,
                    "client_version_mask": r.client_version_mask,
                    "disable_timer": r.disable_timer,
                    "door_db_id": r.id,
                    "door_id": { d.door_id },
                    "door_param": r.door_param,
                    "entity_id": { d.entity_id },
                    "guild_id": r.guild,
                    "incline": r.incline,
                    "invert_state": r.invert_state,
                    "is_door": true,
                    "is_door_open": { d.open },
                    "is_ldon_door": r.is_ldon_door,
                    "key_item": r.keyitem,
                    "lockpick": r.lockpick,
                    "no_keyring": r.nokeyring,
                    "open_type": r.opentype,
                    "size": r.size,
                    "trigger_door_id": r.triggerdoor,
                    "trigger_type": r.triggertype,
                    "x": r.pos_x,
                    "y": r.pos_y,
                    "z": r.pos_z,
                })
            })
            .collect();
        list(rows)
    }

    /// `ApiGetCorpseListDetail`
    fn api_get_corpse_list_detail(&self) -> Value {
        let rows = self
            .entity
            .corpses
            .values()
            .map(|c| {
                let pc = c.player.as_ref();
                let coin = &c.loot.coin;
                obj!({
                    "char_id": pc.map_or(0, |p| p.character_id),
                    "copper": coin.copper,
                    "corpse_dbid": pc.map_or(0, |p| p.db_id),
                    "count_items": c.loot.items.len(),
                    "decay_time": c.decay.remaining(),
                    "gold": coin.gold,
                    "is_become_npc_corpse": false,
                    "is_being_looted": c.loot.being_looted_by.is_some(),
                    "is_corpse": true,
                    "is_locked": pc.is_some_and(|p| p.locked),
                    "is_npc_corpse": !c.is_player(),
                    "is_player_corpse": c.is_player(),
                    "is_rezzed": pc.is_some_and(|p| p.rezzed),
                    "owner_name": pc.map_or_else(|| text(&crate::pod::cstr(&c.spawn.spawn.name)), |p| text(&p.owner)),
                    "platinum": coin.platinum,
                    "player_kill_item": c.loot.player_kill_item,
                    "rez_exp": pc.map_or(0, |p| p.rezzed_exp),
                    "rez_time": pc.map_or(0, |p| p.remaining_rez_time),
                    "silver": coin.silver,
                })
            })
            .collect();
        list(rows)
    }

    /// `ApiGetObjectListDetail`
    fn api_get_object_list_detail(&self) -> Value {
        let rows = self
            .entity
            .objects
            .values()
            .map(|o| {
                let d = &o.data;
                obj!({
                    "display_name": o.display_name,
                    "dbid": o.db_id,
                    "heading_data": { d.heading },
                    "icon": o.icon,
                    "is_ground_spawn": o.ground_spawn,
                    "item_id": o.item.as_ref().map_or(0, |i| i.id()),
                    "model_name": text(&crate::pod::cstr(&d.object_name)),
                    "size": { d.size },
                    "solid_type": { d.solid_type },
                    "tilt_x": { d.tilt_x },
                    "tilt_y": { d.tilt_y },
                    "type": o.kind,
                    "x": { d.x },
                    "y": { d.y },
                    "z": { d.z },
                })
            })
            .collect();
        list(rows)
    }

    /// `ApiGetMobListDetail`: the clients and the NPCs (the C++ mob_list)
    fn api_get_mob_list_detail(&self) -> Value {
        let mut rows: Vec<(u16, Value)> = self
            .entity
            .clients
            .iter()
            .map(|(id, c)| (*id, self.mob_row(*id, &c.mob, None, Some(c))))
            .chain(
                self.entity
                    .npcs
                    .iter()
                    .map(|(id, n)| (*id, self.mob_row(*id, &n.mob, Some(n), None))),
            )
            .collect();
        rows.sort_by_key(|r| r.0);
        list(rows.into_iter().map(|r| r.1).collect())
    }

    /// one row of `ApiGetMobListDetail`
    fn mob_row(
        &self,
        id: u16,
        m: &MobState,
        n: Option<&Npc>,
        c: Option<&crate::client::Client>,
    ) -> Value {
        let p = m.position;
        let t = n.map(|n| &*n.npc_type);
        let pet = n.and_then(|n| n.pet.as_ref());
        let pp = c.map(|c| &*c.pp);
        let ring = m.casting.target_ring;
        // appearance: the NPC's type or the client's profile
        let (beard, beard_color, eye1, eye2, hair_color, hair_style, face) = match (t, pp) {
            (Some(t), _) => (
                t.beard,
                t.beardcolor,
                t.eyecolor1,
                t.eyecolor2,
                t.haircolor,
                t.hairstyle,
                t.luclinface,
            ),
            (_, Some(pp)) => (
                pp.beard,
                pp.beardcolor,
                pp.eyecolor1,
                pp.eyecolor2,
                pp.haircolor,
                pp.hairstyle,
                pp.face,
            ),
            _ => Default::default(),
        };
        let (heritage, tattoo, details) = match (t, pp) {
            (Some(t), _) => (t.drakkin_heritage, t.drakkin_tattoo, t.drakkin_details),
            (_, Some(pp)) => (pp.drakkin_heritage, pp.drakkin_tattoo, pp.drakkin_details),
            _ => Default::default(),
        };
        let mut row = obj!({
            "id": id,
            "clean_name": self.clean_name_s(id),
            "x": p[0], "y": p[1], "z": p[2], "heading": p[3],
            "ac": t.map_or(0, |t| t.combat.ac),
            "aggro_range": t.map_or(0, |t| t.aggroradius),
            "allow_beneficial": m.allow_beneficial,
            "animation": c.map_or(0, |c| c.animation),
            "assist_range": t.map_or(0, |t| t.assistradius),
            "base_runspeed": n.map_or(0, |n| n.base_runspeed),
            "base_size": m.size,
            "base_walkspeed": n.map_or(0, |n| n.base_walkspeed),
            "beard": beard,
            "beard_color": beard_color,
            "can_facestab": n.is_some_and(|n| n.can_facestab),
            "casted_spell_inv_slot": m.casting.active.as_ref().map_or(-1, |a| a.inv_slot()),
            "casting_spell_id": m.casting.casting_spell_id().unwrap_or(0),
            "charmed": c.is_some_and(|c| c.charmed_by.is_some()),
            "class": m.class_,
            "cur_wp": n.map_or(0, |n| n.wp.cur_wp),
            "divine_aura": m.buffs.divine_aura,
            "drakkin_details": details,
            "drakkin_heritage": heritage,
            "drakkin_tattoo": tattoo,
            "emote_id": t.map_or(0, |t| t.emoteid),
            "eye_color1": eye1,
            "eye_color2": eye2,
            "follow_can_run": n.is_some_and(|n| n.follow_can_run),
            "follow_distance": n.map_or(0, |n| n.follow_distance),
            "follow_id": n.map_or(0, |n| n.follow_id),
            "gender": m.gender,
            "hair_color": hair_color,
            "hair_style": hair_style,
            "has_active_song": m.casting.song.is_some(),
            "has_assist_aggro": n.is_some_and(|n| n.ai.assist_aggro),
            "has_died": self.has_died(id),
            "has_endur_upkeep": m.buffs.endur_upkeep,
            "has_primary_aggro": n.is_some_and(|n| n.ai.primary_aggro),
            "helm_texture": n.map_or(0, |n| n.helmtexture),
            "hp": m.current_hp,
            "is_ai_controlled": n.is_some(),
            "is_amnesiad": m.buffs.amnesiac,
            "is_blind": m.buffs.blind,
            "is_casting": m.casting.is_casting(),
            "is_charmed": c.is_some_and(|c| c.charmed_by.is_some()),
            "is_destructible_object": n.is_some_and(|n| n.destructible),
            "is_engaged": !m.combat.hate.is_empty(),
            "is_feared": m.buffs.feared || n.is_some_and(|n| n.ai.is_feared()),
            "is_findable": n.is_some_and(|n| n.findable),
            "is_focused": pet.is_some_and(|p| p.focused),
            "is_g_held": pet.is_some_and(|p| p.gheld),
            "is_held": pet.is_some_and(|p| p.held),
            "is_melee_disabled": m.combat.melee_disabled,
            "is_mezzed": m.buffs.mezzed,
            "is_moved": n.is_some_and(|n| n.moved),
            "is_moving": m.moving,
            "is_no_cast": pet.is_some_and(|p| p.nocast),
            "is_pet_owner_client": pet.is_some_and(|p| !p.owner_npc),
            "is_pet_regroup": pet.is_some_and(|p| p.regroup),
            "is_pet_stop": pet.is_some_and(|p| p.stop),
            "is_rare_spawn": t.is_some_and(|t| t.rare_spawn),
            "is_roamer": n.is_some_and(|n| n.wp.roamer),
            "is_rooted": m.is_rooted(),
            "is_running": n.map_or_else(|| c.is_some_and(|c| c.runmode), |n| n.is_running),
            "is_silenced": m.buffs.silenced,
            "is_tarable": n.is_none_or(|n| n.targetable),
            "is_temp_pet": n.is_some_and(|n| n.swarm.is_some()),
            "is_trackable": t.is_none_or(|t| t.trackable),
            "last_name": text(&m.lastname),
            "level": m.level,
            "luclin_face": face,
            "mana": m.mana,
            "mana_percent": m.mana as f64 / m.max_mana as f64 * 100.0,
            "max_hp": m.max_hp,
            "max_mana": m.max_mana,
            "name": text(&m.name),
            "next_hp_event": n.map_or(-1, |n| n.next_hp_event),
            "next_inc_hp_event": n.map_or(-1, |n| n.next_inc_hp_event),
            "npc_assist_cap": n.map_or(0, |n| n.ai.assist_cap),
            "npc_type_id": t.map_or(0, |t| t.npc_id),
            "orig_name": n.map_or_else(String::new, |n| text(&n.orig_name)),
            "owner_id": pet.map(|p| p.owner).or_else(|| n.and_then(|n| n.swarm.as_ref().map(|s| s.owner))).unwrap_or(0),
            "pet_power": pet.map_or(0, |p| p.power),
            "pet_tar_lock_id": pet.map_or(0, |p| p.target_lock).max(n.map_or(0, |n| n.swarm_target_lock)),
            "race": m.race,
            "see_hide": t.map_or(0, |t| t.see_hide),
            "see_improved_hide": t.map_or(0, |t| t.see_improved_hide),
            "see_invisible": m.see_invis,
            "see_invisible_undead": m.see_invis_undead,
            "size": m.size,
            "slow_mitigation": t.map_or(0, |t| t.combat.slow_mitigation),
            "spawned": n.map_or_else(|| c.is_some_and(|c| c.spawned), |n| n.spawned),
            "spell_power_distance_mod": m.spell_power_distance_mod,
            "tar_ring_x": ring[0],
            "tar_ring_y": ring[1],
            "tar_ring_z": ring[2],
            "texture": n.map_or(0, |n| n.texture),
            "wander_type": n.map_or(0, |n| n.wp.wandertype),
            "is_pseudo_rooted": n.is_some_and(|n| n.pseudo_rooted),
        });
        defaults(&mut row, MOB_ZERO, MOB_FALSE);
        row
    }

    /// `ApiGetClientListDetail`
    fn api_get_client_list_detail(&self) -> Value {
        let instance_id = self.zone.as_ref().map_or(0, |z| z.instance_id);
        let rows = self
            .entity
            .clients
            .iter()
            .map(|(id, c)| {
                let pp = &*c.pp;
                let p = c.position;
                let carried = i64::from(pp.platinum) * 1000
                    + i64::from(pp.gold) * 100
                    + i64::from(pp.silver) * 10
                    + i64::from(pp.copper);
                let all = carried
                    + i64::from(pp.platinum_bank + pp.platinum_cursor + pp.platinum_shared) * 1000
                    + i64::from(pp.gold_bank + pp.gold_cursor) * 100
                    + i64::from(pp.silver_bank + pp.silver_cursor) * 10
                    + i64::from(pp.copper_bank + pp.copper_cursor);
                let connected = c.client_state == ClientState::Connected;
                let mut row = obj!({
                    "id": id,
                    "clean_name": self.clean_name_s(*id),
                    "x": p[0], "y": p[1], "z": p[2], "heading": p[3],
                    "aa_points": { pp.aapoints },
                    // `GetAccountAge`: time(nullptr) - account_creation
                    "account_age": crate::unix_now() - i64::from(c.account_creation),
                    "account_creation": c.account_creation,
                    "account_id": c.account_id,
                    "account_name": text(&c.account_name),
                    "admin": c.admin,
                    "all_money": all,
                    "anon": { pp.anon },
                    "auto_attack_enabled": c.combat.auto_attack,
                    "auto_fire_enabled": c.combat.auto_fire,
                    "auto_split_enabled": pp.autosplit != 0,
                    "base_beard": { pp.beard },
                    "base_beard_color": { pp.beardcolor },
                    "base_class": { pp.class_ },
                    "base_details": { pp.drakkin_details },
                    "base_eye_color": { pp.eyecolor1 },
                    "base_face": { pp.face },
                    "base_gender": { pp.gender },
                    "base_hair_color": { pp.haircolor },
                    "base_hair_style": { pp.hairstyle },
                    "base_heritage": { pp.drakkin_heritage },
                    "base_race": { pp.race },
                    "base_tattoo": { pp.drakkin_tattoo },
                    "become_npc_level": c.become_npc.unwrap_or(0),
                    "boat_id": c.controlling_boat_id,
                    "carried_money": carried,
                    "character_id": c.character_id,
                    "client_max_level": c.client_max_level,
                    "connected": connected,
                    "copper": { pp.copper },
                    "duel_tar": c.duel_target,
                    "endurance": c.endurance,
                    "exp": { pp.exp },
                    "face": { pp.face },
                    "gm": { pp.gm },
                    "gm_speed": c.gmspeed,
                    "gold": { pp.gold },
                    "group_exp": { pp.group_leadership_exp },
                    "group_points": { pp.group_leadership_points },
                    "guild_id": c.guild_id,
                    "guild_rank": c.guildrank,
                    "hide_me": c.gm_hide_me,
                    "horse_id": c.horse_id,
                    "hunger": { pp.hunger_level },
                    "in_zone": connected,
                    "instance_id": instance_id,
                    "ip": c.ip,
                    "is_become_npc": c.become_npc.is_some(),
                    "is_dead": c.combat.dead,
                    "is_dueling": c.dueling,
                    "is_guild_banker": pp.guildbanker != 0,
                    "is_in_a_guild": c.guild_id != 0 && c.guild_id != u32::MAX,
                    "is_lfp": c.lfp,
                    "is_sitting": c.combat.sitting(),
                    "ldon_losses": pp.ldon_losses_guk + pp.ldon_losses_mir + pp.ldon_losses_mmc + pp.ldon_losses_ruj + pp.ldon_losses_tak,
                    "ldon_wins": pp.ldon_wins_guk + pp.ldon_wins_mir + pp.ldon_wins_mmc + pp.ldon_wins_ruj + pp.ldon_wins_tak,
                    "last_name": text(&c.lastname),
                    "level2": { pp.level2 },
                    "ls_account_id": c.lsaccountid,
                    "max_endurance": c.max_end,
                    "platinum": { pp.platinum },
                    "port": c.port,
                    "raid_exp": { pp.raid_leadership_exp },
                    "raid_points": { pp.raid_leadership_points },
                    "revoked": c.revoked,
                    "run_mode": c.runmode,
                    "silver": { pp.silver },
                    "skill_points": { pp.points },
                    "spent_aa": { pp.aapoints_spent },
                    "tgb": c.tgb,
                    "thirst": { pp.thirst_level },
                    "total_seconds_played": c.total_seconds_played,
                    "wid": c.wid,
                    "x_tarting_available": true,
                    "atk_rating": crate::stats_record::atk_rating(c),
                    "primary_skill_value": crate::stats_record::primary_skill_value(c),
                });
                defaults(&mut row, CLIENT_ZERO, CLIENT_FALSE);
                row
            })
            .collect();
        list(rows)
    }

    /// `ApiGetZoneAttributes`
    fn api_get_zone_attributes(&self) -> Value {
        let Some(z) = self.zone.as_ref() else {
            return Value::Null;
        };
        let zrow =
            self.store
                .zone_with_fallback(&self.rules, z.zone_id, i32::from(z.instance_version));
        let suspended = matches!(
            crate::quest_zone_fields::zone_field(z, zrow, "BuffTimersSuspended"),
            Some(eq_quest_lua::ItemVal::Bool(true))
        );
        let row = obj!({
            "aggro_limit_reached": false,
            "allow_mercs": true,
            "buff_timers_suspended": suspended,
            "can_bind": z.can_bind,
            "can_cast_outdoor": z.can_castoutdoor,
            "can_do_combat": z.can_combat,
            "can_levitate": z.can_levitate,
            "count_auth": z.client_auth_list.len(),
            "count_spawn2": z.spawns.spawn2_list.len(),
            "file_name": z.file_name,
            "graveyard_id": z.graveyard_id as u32,
            // shortcut: the graveyard table is not read, so no graveyard zone
            "graveyard_zoneid": 0,
            "has_graveyard": false,
            "has_map": z.spawns.map.is_some(),
            "has_water_map": z.spawns.water.is_some(),
            "has_weather": z.has_weather(),
            "instance_id": z.instance_id,
            "instance_version": z.instance_version,
            "instant_grids": !z.spawns.initgrids_timer.enabled(),
            "is_city": z.is_city,
            "is_hotzone": z.is_hotzone,
            "is_instance_persistent": z.pers_instance,
            "is_pvp_zone": z.pvpzone,
            "is_static_zone": z.static_zone,
            "is_ucs_server_available": z.ucss_available,
            "long_name": z.long_name,
            "max_clients": z.max_clients,
            // shortcut: aggroedmobs is not counted in the port
            "mobs_aggro_count": 0,
            // shortcut: SaveZoneCFG writes the zone row; the API does not
            "save_zone_cfg": false,
            "short_name": z.short_name,
            "total_blocked_spells": z.blocked_spells.len(),
            "zone_id": z.zone_id,
            "zone_type": z.zone_type,
        });
        json!([row])
    }
}

/// `RegisterApiService`: the methods (besides login, subscribe and unsubscribe)
pub const API_METHODS: [&str; 11] = [
    "get_packet_statistics",
    "get_opcode_list",
    "get_npc_list_detail",
    "get_door_list_detail",
    "get_corpse_list_detail",
    "get_object_list_detail",
    "get_mob_list_detail",
    "get_client_list_detail",
    "get_zone_attributes",
    "get_logsys_categories",
    "set_logging_level",
];

/// `EQ::Net::WebsocketServer::Subscribe` and `EQ::Net::WebsocketServer::Unsubscribe`
fn api_subscribe(conn: &mut Conn, params: &Value, on: bool) -> Result<Value, String> {
    let evt =
        as_int(&params[0]).map_err(|_| "Unable to process unsubscribe request".to_string())?;
    if !(0..SUBSCRIPTION_EVENT_MAX as i64).contains(&evt) {
        return Err("Not a valid subscription".into());
    }
    conn.subscriptions[evt as usize] = on;
    Ok(json!({"status": "Ok"}))
}

/// `ApiGetOpcodeList`
fn api_get_opcode_list() -> Value {
    (0..eq_rof2::ops::MAX_EMU_OPCODE)
        .map(|i| json!(eq_rof2::EmuOp(i).name()))
        .collect()
}

/// `ApiGetLogsysCategories`
fn api_get_logsys_categories() -> Value {
    let ls = eq_log::instance();
    let rows = (1..eq_log::MAX_CATEGORY_ID)
        .filter_map(|i| {
            let s = ls.settings_of(eq_log::Category::from_index(i)?);
            let mut m = Map::new();
            m.insert("log_category_id".into(), json!(i));
            m.insert(
                "log_category_description".into(),
                json!(eq_log::CATEGORY_NAMES[i]),
            );
            m.insert("log_to_console".into(), json!(s.log_to_console));
            m.insert("log_to_file".into(), json!(s.log_to_file));
            m.insert("log_to_gmsay".into(), json!(s.log_to_gmsay));
            Some(Value::Object(m))
        })
        .collect();
    list(rows)
}

/// `ApiSetLoggingLevel`: the console level of a category (params [category, level])
fn api_set_logging_level(params: &Value) -> Value {
    let category = as_int(&params[0]).unwrap_or(0);
    let level = as_int(&params[1]).unwrap_or(0);
    log!(
        Info,
        "Logging category is [{category}] and level is [{level}]"
    );
    let ls = eq_log::instance();
    // fixed vs C++: a category out of range is not written (the C++ writes is_category_enabled past the array)
    let Some(c) = usize::try_from(category)
        .ok()
        .filter(|&i| i > 0)
        .and_then(eq_log::Category::from_index)
        .filter(|&c| (c as usize) < eq_log::MAX_CATEGORY_ID)
    else {
        return json!({"status": "Category doesn't exist"});
    };
    let mut s = ls.settings_of(c);
    s.log_to_console = level as u8;
    s.is_category_enabled = u8::from(level > 0);
    ls.set_settings_of(c, s);
    json!({"status": "Category log level updated"})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::zone_fixture;

    fn local() -> Conn {
        Conn {
            remote_ip: "127.0.0.1".into(),
            ..Default::default()
        }
    }

    async fn call(s: &mut Server, conn: &mut Conn, method: &str, params: Value) -> Value {
        let req = json!({"method": method, "params": params, "id": "7"}).to_string();
        serde_json::from_str(&s.api_on_message(conn, &req).await).unwrap()
    }

    async fn logged_in(s: &mut Server) -> Conn {
        let mut conn = local();
        let r = call(s, &mut conn, "login", json!(["admin", ""])).await;
        assert_eq!(r["data"]["status"], "Ok");
        conn
    }

    /// `CheckLogin` and `HandleRequest`'s errors: nothing before a login, the admin of 127.0.0.1 always
    /// gets in (status 255), another address does not, an unknown method is named so.
    #[tokio::test]
    async fn login_and_auth_errors() {
        let (mut s, _, _) = zone_fixture();
        let mut conn = local();
        let r = call(&mut s, &mut conn, "get_zone_attributes", json!([])).await;
        assert_eq!(r["error"], "Not logged in");
        assert_eq!(r["type"], "method");
        assert!(r["execution_time"].as_str().unwrap().contains('.'));
        let mut remote = Conn {
            remote_ip: "10.0.0.5".into(),
            ..Default::default()
        };
        let r = call(&mut s, &mut remote, "login", json!(["admin", "x"])).await;
        assert_eq!(r["data"]["status"], "Not Authorized");
        assert!(!remote.authorized);
        let r = call(&mut s, &mut conn, "login", json!(["admin", ""])).await;
        assert_eq!(
            (&r["data"]["status"], &r["method"], &r["id"]),
            (&json!("Ok"), &json!("login"), &json!("7"))
        );
        assert_eq!((conn.authorized, conn.status), (true, 255));
        let r = call(&mut s, &mut conn, "no_such_method", json!([])).await;
        assert_eq!(r["error"], "Unknown Method");
        conn.status = 10;
        let r = call(&mut s, &mut conn, "get_opcode_list", json!([])).await;
        assert_eq!(r["error"], "Status too low");
        let bad: Value = serde_json::from_str(&s.api_on_message(&mut conn, "{").await).unwrap();
        assert!(bad["error"].is_string());
    }

    /// `has_died` of the mob rows is the mob's HasDied (api_service.cpp:456): a player at -5 has not, at -11 it has.
    #[tokio::test]
    async fn the_mob_rows_say_who_has_died() {
        let (mut s, cid, _nid) = zone_fixture();
        let mut conn = logged_in(&mut s).await;
        for (hp, died) in [(-5, false), (-11, true)] {
            s.entity.clients.get_mut(&cid).unwrap().set_combat_hp(hp);
            let mobs = call(&mut s, &mut conn, "get_mob_list_detail", json!([])).await;
            let row = mobs["data"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == cid)
                .unwrap();
            assert_eq!(row["has_died"], died, "at {hp}");
        }
    }

    /// The entity lists: the NPC and the client of the fixture, a door, the opcode names; no zone, no answer.
    #[tokio::test]
    async fn entity_list_methods() {
        let (mut s, cid, nid) = zone_fixture();
        let mut conn = logged_in(&mut s).await;
        let npcs = call(&mut s, &mut conn, "get_npc_list_detail", json!([])).await;
        let n = &npcs["data"][0];
        assert_eq!((&n["id"], &n["npc_aggro"]), (&json!(nid), &json!(false)));
        assert_eq!(n["ammo_id_file"], 0);
        let mobs = call(&mut s, &mut conn, "get_mob_list_detail", json!([])).await;
        let ids: Vec<&Value> = mobs["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["id"])
            .collect();
        assert_eq!(ids, vec![&json!(cid.min(nid)), &json!(cid.max(nid))]);
        let mob = mobs["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == nid)
            .unwrap();
        assert_eq!(
            (&mob["hp"], &mob["max_hp"], &mob["level"]),
            (&json!(100), &json!(100), &json!(10))
        );
        assert_eq!(mob["try_death_save"], false);
        let clients = call(&mut s, &mut conn, "get_client_list_detail", json!([])).await;
        let c = &clients["data"][0];
        assert_eq!(
            (&c["id"], &c["connected"], &c["weight"]),
            (&json!(cid), &json!(true), &json!(0))
        );
        s.entity.clients.get_mut(&cid).unwrap().account_creation = 1000;
        let clients = call(&mut s, &mut conn, "get_client_list_detail", json!([])).await;
        let c = &clients["data"][0];
        assert_eq!(c["account_creation"], 1000);
        assert!(c["account_age"].as_i64().unwrap() > 1_000_000);
        // jsoncpp: a list nothing was appended to is null
        let corpses = call(&mut s, &mut conn, "get_corpse_list_detail", json!([])).await;
        assert!(corpses["data"].is_null() && corpses.get("error").is_none());
        let mut row = eq_db_repos::tables::doors::Doors {
            name: "DOOR1".into(),
            doorid: 3,
            ..Default::default()
        };
        row.pos_x = 5.0;
        s.entity.doors.insert(
            77,
            crate::doors::Door {
                entity_id: 77,
                ..crate::doors::Door::new(row)
            },
        );
        let doors = call(&mut s, &mut conn, "get_door_list_detail", json!([])).await;
        let d = &doors["data"][0];
        assert_eq!(
            (&d["door_name"], &d["door_id"], &d["entity_id"], &d["x"]),
            (&json!("DOOR1"), &json!(3), &json!(77), &json!(5.0))
        );
        let ops = call(&mut s, &mut conn, "get_opcode_list", json!([])).await;
        assert_eq!(
            ops["data"].as_array().unwrap().len(),
            eq_rof2::ops::MAX_EMU_OPCODE as usize
        );
        assert_eq!(ops["data"][0], "OP_Unknown");
        assert!(
            call(&mut s, &mut conn, "get_packet_statistics", json!([])).await["data"].is_null()
        );
        s.zone = None;
        let r = call(&mut s, &mut conn, "get_object_list_detail", json!([])).await;
        assert_eq!(r["error"], LOADED);
    }

    /// `ApiGetZoneAttributes`: one row of the loaded zone.
    #[tokio::test]
    async fn zone_attributes() {
        let (mut s, _, _) = zone_fixture();
        let mut conn = logged_in(&mut s).await;
        let r = call(&mut s, &mut conn, "get_zone_attributes", json!([])).await;
        let z = &r["data"][0];
        assert_eq!(
            (&z["zone_id"], &z["short_name"]),
            (&json!(2), &json!("qeynos2"))
        );
        assert_eq!(
            (&z["allow_mercs"], &z["save_zone_cfg"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(r["method"], "get_zone_attributes");
    }

    /// `ApiGetLogsysCategories` lists every category but None; `ApiSetLoggingLevel` sets the console level.
    #[tokio::test]
    async fn logsys_get_and_set() {
        let (mut s, _, _) = zone_fixture();
        let mut conn = logged_in(&mut s).await;
        let r = call(&mut s, &mut conn, "get_logsys_categories", json!([])).await;
        let rows = r["data"].as_array().unwrap();
        assert_eq!(rows.len(), eq_log::MAX_CATEGORY_ID - 1);
        assert_eq!(rows[0]["log_category_id"], 1);
        assert_eq!(
            rows[0]["log_category_description"],
            eq_log::CATEGORY_NAMES[1]
        );
        let c = eq_log::Category::Doors;
        let before = eq_log::instance().settings_of(c);
        let r = call(
            &mut s,
            &mut conn,
            "set_logging_level",
            json!([c as usize, 3]),
        )
        .await;
        assert_eq!(r["data"]["status"], "Category log level updated");
        let now = eq_log::instance().settings_of(c);
        assert_eq!((now.log_to_console, now.is_category_enabled), (3, 1));
        eq_log::instance().set_settings_of(c, before);
        let r = call(&mut s, &mut conn, "set_logging_level", json!([9999, 1])).await;
        assert_eq!(r["data"]["status"], "Category doesn't exist");
    }

    /// `Subscribe` / `Unsubscribe` keep the connection's events; a log line becomes an event frame.
    #[tokio::test]
    async fn subscribe_and_log_event() {
        let (mut s, _, _) = zone_fixture();
        let mut conn = logged_in(&mut s).await;
        let r = call(&mut s, &mut conn, "subscribe", json!([1])).await;
        assert_eq!(r["data"]["status"], "Ok");
        assert!(conn.subscriptions[SUBSCRIPTION_EVENT_LOG]);
        let r = call(&mut s, &mut conn, "subscribe", json!([2])).await;
        assert_eq!(r["error"], "Not a valid subscription");
        let r = call(&mut s, &mut conn, "unsubscribe", json!([1])).await;
        assert_eq!(r["data"]["status"], "Ok");
        assert!(!conn.subscriptions[SUBSCRIPTION_EVENT_LOG]);
        s.follow_log();
        let mut rx = s.api.events.subscribe();
        eq_log::instance().console_handler().unwrap()(eq_log::Category::Doors, "a line");
        let (evt, frame) = loop {
            let e = rx.try_recv().unwrap();
            if e.1.contains("a line") {
                break e;
            }
        };
        let v: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(evt, SUBSCRIPTION_EVENT_LOG);
        assert_eq!(
            v,
            json!({"type": "event", "event": 1, "data": {"log_category": eq_log::Category::Doors as u16, "msg": "a line"}})
        );
    }

    /// Two zones of one process (`rust-server`, a thread each): the subscribers of one get no line of the
    /// other.
    #[test]
    fn a_zones_subscribers_get_the_lines_of_its_thread_only() {
        let zone = |mine: &'static str, both: Arc<std::sync::Barrier>| {
            std::thread::spawn(move || {
                let (s, _rx) = crate::itest::server(0, crate::db::Db::none(), vec![]);
                s.follow_log();
                let mut rx = s.api.events.subscribe();
                both.wait();
                eq_log::instance().console_handler().unwrap()(eq_log::Category::Doors, mine);
                both.wait();
                std::iter::from_fn(move || rx.try_recv().ok())
                    .map(|(_, frame)| frame)
                    .filter(|f| f.contains("-zone line"))
                    .collect::<Vec<_>>()
            })
        };
        let both = Arc::new(std::sync::Barrier::new(2));
        let (a, b) = (zone("a-zone line", both.clone()), zone("b-zone line", both));
        let (a, b) = (a.join().unwrap(), b.join().unwrap());
        assert!(a.len() == 1 && a[0].contains("a-zone line"), "{a:?}");
        assert!(b.len() == 1 && b[0].contains("b-zone line"), "{b:?}");
    }

    /// A static zone boots before its websocket listens: the lines of that boot are the zone's already.
    #[tokio::test]
    async fn serve_follows_the_log_before_the_zone_boots() {
        let (s, rx) = crate::itest::server(0, crate::db::Db::none(), vec![]);
        let mut lines = s.api.events.subscribe();
        let zone = tokio::spawn(crate::serve(s, rx, "nozone".into(), 0));
        let heard = tokio::time::timeout(Duration::from_secs(5), async {
            while !lines.recv().await.unwrap().1.contains("Zone Bootup failed") {}
        })
        .await;
        zone.abort();
        assert!(heard.is_ok());
    }
}
