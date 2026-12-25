//! zone/sidecar_api/*.cpp and zone/cli/cli_sidecar_serve_http.cpp: `rust-zone sidecar:serve-http [--port N]
//! [--key K]` boots a quiet zone (qrg) and answers HTTP on localhost (port 9099 unless given): the test
//! controller and the loot simulator Spire calls. The zone loop does not run; each request is answered on
//! the zone's thread, one at a time.
//!
//! Not needed here: the shared memory bake of the C++ (`shared_memory -hotfix=zonesidecar_api_`; the port
//! reads loot and items from the database) and `SidecarApi::MapBestZController` (an empty handler upstream,
//! never routed).

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::IntoResponse;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::{Server, log};

const HTTP_RESPONSE_OK: u16 = 200;
const HTTP_RESPONSE_BAD_REQUEST: u16 = 400;
const HTTP_RESPONSE_UNAUTHORIZED: u16 = 401;
const HTTP_RESPONSE_NOT_FOUND: u16 = 404;

/// One request handed to the zone's thread: path, query, the Authorization header, and where the
/// (status, JSON body) goes.
type SidecarCall = (
    String,
    String,
    Option<String>,
    oneshot::Sender<(u16, String)>,
);

/// `ZoneCLI::SidecarServeHttp`'s arguments: `--port N` / `--port=N` and `--key K` / `--key=K`.
pub fn sidecar_args(args: &[String]) -> (u16, String) {
    let value = |name: &str| -> Option<String> {
        args.iter().enumerate().find_map(|(i, a)| {
            a.strip_prefix(&format!("{name}="))
                .map(str::to_string)
                .or_else(|| (a == name).then(|| args.get(i + 1).cloned()).flatten())
        })
    };
    let port = value("--port").map_or(0, |p| crate::strings::to_int(&p).max(0) as u16);
    (port, value("--key").unwrap_or_default())
}

/// A query parameter of `query` (`a=1&b=2`), as `httplib::Request::get_param_value`.
fn param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == name).then(|| v.to_string())
    })
}

impl Server {
    /// `ZoneCLI::SidecarServeHttp` / `SidecarApi::BootWebserver`: 0 when the server stops on a signal
    /// (`CatchSidecarSignal`), 1 when it cannot boot or bind.
    pub async fn sidecar_serve_http(&mut self, args: &[String]) -> i32 {
        let (port, key) = sidecar_args(args);
        log!(Info, "Booting zone sidecar API");
        if !key.is_empty() {
            log!(Info, "Booting with authorization key [{key}]");
        }
        let web_api_port = if port > 0 { port } else { 9099 };
        // bootup a fake zone (Zone::Bootup(ZoneID("qrg"))); no loop runs, so it never shuts down
        let zone_id = self.store.zone_id("qrg");
        if !self.zone_bootup(zone_id, 0, false).await {
            log!(Error, "[Sidecar] Unable to boot zone qrg");
            return 1;
        }
        // this is not supposed to bind to the outside world
        let listener = match tokio::net::TcpListener::bind(("127.0.0.1", web_api_port)).await {
            Ok(l) => l,
            Err(e) => {
                log!(
                    Error,
                    "[Sidecar] Unable to listen on port [{web_api_port}]: {e}"
                );
                return 1;
            }
        };
        let (tx, mut rx) = mpsc::unbounded_channel::<SidecarCall>();
        let app = axum::Router::new()
            .fallback(
                |ConnectInfo(addr): ConnectInfo<SocketAddr>,
                 State(tx): State<mpsc::UnboundedSender<SidecarCall>>,
                 uri: Uri,
                 headers: HeaderMap| async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let path = uri.path().to_string();
                    let query = uri.query().unwrap_or("").to_string();
                    let (otx, orx) = oneshot::channel();
                    let _ = tx.send((path.clone(), query.clone(), auth, otx));
                    let (status, body) = orx
                        .await
                        .unwrap_or((500, json!({"error": "zone gone"}).to_string()));
                    // SidecarApi::RequestLogHandler
                    log!(
                        Info,
                        "[API] Request [{status}] [{path}{}] via [{}:{}]",
                        if query.is_empty() {
                            String::new()
                        } else {
                            format!("?{query}")
                        },
                        addr.ip(),
                        addr.port()
                    );
                    (
                        StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
                        [(header::CONTENT_TYPE, "application/json")],
                        body,
                    )
                        .into_response()
                },
            )
            .with_state(tx);
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        log!(Info, "Webserver API now listening on port [{web_api_port}]");
        loop {
            tokio::select! {
                Some((path, query, auth, reply)) = rx.recv() => {
                    let out = self.sidecar_request(&path, &query, auth.as_deref(), &key).await;
                    let _ = reply.send(out);
                }
                _ = tokio::signal::ctrl_c() => {
                    // CatchSidecarSignal
                    log!(Info, "[SidecarAPI] Caught signal [SIGINT]");
                    log!(Info, "Forcefully exiting for now");
                    return 0;
                }
            }
        }
    }

    /// One request: the pre-routing authorization check, then the route. Fixed vs C++: its check lets a
    /// wrong key through and refuses the right one (the comparison is inverted); here the set key must
    /// match the `Authorization: Bearer <key>` header.
    pub(crate) async fn sidecar_request(
        &mut self,
        path: &str,
        query: &str,
        auth: Option<&str>,
        key: &str,
    ) -> (u16, String) {
        if !key.is_empty() {
            let given = auth.map(|a| a.replace("Bearer", "").trim().to_string());
            if given.as_deref() != Some(key) {
                return (
                    HTTP_RESPONSE_UNAUTHORIZED,
                    json!({"error": "Authorization key not valid!"}).to_string(),
                );
            }
        }
        match path {
            // SidecarApi::TestController
            "/api/v1/test-controller" => (
                HTTP_RESPONSE_OK,
                json!({"data": {"test": "test"}}).to_string(),
            ),
            "/api/v1/loot-simulate" => self.sidecar_loot_simulate(query).await,
            _ => (HTTP_RESPONSE_NOT_FOUND, String::new()),
        }
    }

    /// `SidecarApi::LootSimulatorController`: 100 rolls of a loot table (4027 unless `loottable_id`) on an
    /// NPC (32040, Lord Nagafen, unless `npc_id`) and its global loot tables, with each item's rolled count.
    async fn sidecar_loot_simulate(&mut self, query: &str) -> (u16, String) {
        let num = |name: &str, default: u32| {
            param(query, name).map_or(default, |v| crate::strings::to_int(&v) as u32)
        };
        let (table_id, npc_id) = (num("loottable_id", 4027), num("npc_id", 32040));
        const ITERATIONS: u32 = 100;
        let started = std::time::Instant::now();
        let Some((npc, globals, counts)) = self
            .loot_simulate(npc_id, table_id, ITERATIONS, [0.0; 4])
            .await
        else {
            return (
                HTTP_RESPONSE_BAD_REQUEST,
                json!({"error": format!("Failed to spawn NPC ID [{npc_id}]")}).to_string(),
            );
        };
        // depop the previous one
        let old: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.npc_type.npc_id == npc_id)
            .map(|(&id, _)| id)
            .collect();
        for id in old {
            log!(Info, "found npc id [{npc_id}]");
            self.npc_depop(id, false).await;
        }
        let name = eq_db_repos::latin1_decode(&crate::chat::clean_mob_name(&npc.name));
        let rolled: usize = counts.values().sum();
        self.add_npc(npc);
        let mut j = json!({"data": {
            "loottable_id": table_id,
            "npc_id": npc_id,
            "npc_name": name,
            "rolled_items_count": rolled,
            "iterations": ITERATIONS,
        }});
        let Some(z) = self.zone.as_ref() else {
            return (HTTP_RESPONSE_BAD_REQUEST, j.to_string());
        };
        if z.spawns
            .loot
            .table_passing(table_id, &self.content)
            .is_none()
        {
            j["error"] = json!(format!("Loot table not found [{table_id}]"));
            return (HTTP_RESPONSE_BAD_REQUEST, j.to_string());
        }
        let drops = |tid: u32| -> Vec<Value> {
            let cache = &z.spawns.loot;
            let mut out = vec![];
            for e in cache.table_entries(tid) {
                if cache.drop(e.lootdrop_id, &self.content).is_none() {
                    continue;
                }
                let items: Vec<Value> = cache
                    .drop_entries(e.lootdrop_id, &self.content)
                    .iter()
                    .enumerate()
                    .map(|(slot, f)| {
                        let rolled = counts.get(&(f.item_id as u32)).copied().unwrap_or(0);
                        let item = self.get_item(f.item_id as u32);
                        json!({
                            "slot": slot,
                            "item_id": f.item_id,
                            "item_name": item.map(|i| String::from_utf8_lossy(&crate::pod::cstr_u8(
                                &i.Name.map(|c| c as u8)
                            )).to_string()).unwrap_or_default(),
                            "chance": format!("{:.2}", f.chance),
                            "simulate_rolled_count": rolled,
                            "simulate_rolled_percentage":
                                format!("{:.2}", rolled as f32 / ITERATIONS as f32 * 100.0),
                        })
                    })
                    .collect();
                let mut jle = json!({
                    "lootdrop_id": e.lootdrop_id,
                    "droplimit": e.droplimit,
                    "mindrop": e.mindrop,
                    "multiplier": e.multiplier,
                    "probability": e.probability,
                });
                if !items.is_empty() {
                    jle["drops"] = Value::Array(items);
                }
                out.push(jle);
            }
            out
        };
        let main = drops(table_id);
        if !main.is_empty() {
            j["lootdrops"] = Value::Array(main);
        }
        let mut global = vec![];
        for g in &globals {
            if z.spawns.loot.table(*g).is_none() {
                log!(Info, "Global Loot table not found [{g}]");
                continue;
            }
            global.extend(drops(*g));
        }
        if !global.is_empty() {
            j["global"] = json!({"lootdrops": global});
        }
        j["data"]["time"] = json!(started.elapsed().as_secs_f64());
        (HTTP_RESPONSE_OK, j.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_and_key_arguments() {
        let a = |v: &[&str]| sidecar_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&[]), (0, String::new()));
        assert_eq!(a(&["--port", "8080", "--key", "abc"]), (8080, "abc".into()));
        assert_eq!(a(&["--port=81", "--key=k"]), (81, "k".into()));
        assert_eq!(
            param("npc_id=5&loottable_id=7", "loottable_id").as_deref(),
            Some("7")
        );
        assert_eq!(param("npc_id=5", "x"), None);
    }

    /// The key guards every route; the test controller answers its fixed JSON; an unknown NPC is a 400.
    #[tokio::test]
    async fn authorization_test_controller_and_an_unknown_npc() {
        let (mut s, _client, _npc) = crate::spell_effects::tests::zone_fixture();
        let test = "/api/v1/test-controller";
        let (st, body) = s.sidecar_request(test, "", None, "").await;
        assert_eq!((st, body.as_str()), (200, r#"{"data":{"test":"test"}}"#));
        let (st, body) = s
            .sidecar_request(test, "", Some("Bearer nope"), "secret")
            .await;
        assert_eq!(
            (st, body.as_str()),
            (401, r#"{"error":"Authorization key not valid!"}"#)
        );
        assert_eq!(s.sidecar_request(test, "", None, "secret").await.0, 401);
        assert_eq!(
            s.sidecar_request(test, "", Some("Bearer secret"), "secret")
                .await
                .0,
            200
        );
        assert_eq!(s.sidecar_request("/nothing", "", None, "").await.0, 404);
        let (st, body) = s
            .sidecar_request("/api/v1/loot-simulate", "npc_id=999999", None, "")
            .await;
        assert_eq!(st, 400);
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["error"],
            "Failed to spawn NPC ID [999999]"
        );
    }
}
