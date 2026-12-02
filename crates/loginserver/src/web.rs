//! loginserver_webserver.cpp: the web API (only started when web_api.enabled).

use crate::auth::{self, Opts};
use crate::db::{ApiToken, Db};
use crate::proto::{Connection, Status};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

pub struct Api {
    pub db: Db,
    pub opts: Opts,
    pub tokens: HashMap<String, ApiToken>,
    pub sod_port: u16,
    /// where the login clients' sockets listen, as the health check reaches it: general.bind_address,
    /// or the loopback address when that is every interface
    pub probe_ip: std::net::IpAddr,
    pub server_list: mpsc::UnboundedSender<oneshot::Sender<Value>>,
}

type S = State<Arc<Api>>;

fn send(status: StatusCode, payload: Value) -> Response {
    let empty = match &payload {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    };
    let body = if empty {
        json!({"message": "There were no results found"})
    } else {
        payload
    };
    (
        status,
        [("content-type", "application/json")],
        serde_json::to_string_pretty(&body).unwrap_or_default(),
    )
        .into_response()
}

/// TokenManager::CheckApiAuthorizationHeaders + AuthCanRead/AuthCanWrite. Some(response) = denied.
fn deny(api: &Api, h: &HeaderMap, write: bool) -> Option<Response> {
    let token = h
        .get("Authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.replace("Bearer ", ""))
        .and_then(|k| api.tokens.get(&k));
    let ok = token.is_some_and(|t| if write { t.can_write } else { t.can_read });
    if ok {
        return None;
    }
    let ua = h
        .get("User-Agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let what = if write { "write" } else { "read" };
    log!(
        "[api] AuthCan{} access failure user_agent [{ua}]",
        if write { "Write" } else { "Read" }
    );
    Some(send(
        StatusCode::UNAUTHORIZED,
        json!({"message": format!("Authorization token is either invalid or cannot {what}!")}),
    ))
}

/// ParseRequestBody: (username, password, email, request json)
fn body(b: &str) -> (String, String, String, Value) {
    let v: Value = serde_json::from_str(b).unwrap_or_else(|_| json!({"error": "Payload invalid"}));
    let g = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    (g("username"), g("password"), g("email"), v)
}

fn unset(status: StatusCode) -> Response {
    send(status, json!({"error": "Username or password not set"}))
}

async fn servers_list(State(api): S, h: HeaderMap) -> Response {
    if let Some(r) = deny(&api, &h, false) {
        return r;
    }
    let (tx, rx) = oneshot::channel();
    let _ = api.server_list.send(tx);
    send(StatusCode::OK, rx.await.unwrap_or(Value::Null))
}

async fn create(api: &Api, b: &str, ls: &str) -> Response {
    let (user, pass, email, v) = body(b);
    if user.is_empty() || pass.is_empty() {
        return unset(StatusCode::BAD_REQUEST);
    }
    // jsoncpp asInt(); a non-number makes C++ throw, we read 0
    let id = v
        .get("login_account_id")
        .and_then(Value::as_i64)
        .unwrap_or(0) as u32;
    let id = if ls == "local" { 0 } else { id };
    match auth::create_login_server_account(&api.db, &user, &pass, &email, ls, id).await {
        n if n > 0 => send(
            StatusCode::OK,
            json!({"message": "Account created successfully!", "data": {"account_id": n}}),
        ),
        -1 => send(
            StatusCode::BAD_REQUEST,
            json!({"error": "Account already exists!"}),
        ),
        _ => send(
            StatusCode::BAD_REQUEST,
            json!({"error": "Account failed to create!"}),
        ),
    }
}

async fn account_create(State(api): S, h: HeaderMap, b: String) -> Response {
    if let Some(r) = deny(&api, &h, true) {
        return r;
    }
    create(&api, &b, "local").await
}

async fn account_create_external(State(api): S, h: HeaderMap, b: String) -> Response {
    if let Some(r) = deny(&api, &h, true) {
        return r;
    }
    create(&api, &b, "eqemu").await
}

async fn validate_local(State(api): S, h: HeaderMap, b: String) -> Response {
    if let Some(r) = deny(&api, &h, false) {
        return r;
    }
    let (user, pass, _, _) = body(&b);
    if user.is_empty() || pass.is_empty() {
        return unset(StatusCode::BAD_REQUEST);
    }
    match auth::check_credentials(&api.db, &api.opts, &user, &pass).await {
        0 => send(
            StatusCode::BAD_REQUEST,
            json!({"error": "Credentials invalid!"}),
        ),
        id => send(
            StatusCode::OK,
            json!({"message": "Credentials valid!", "data": {"account_id": id}}),
        ),
    }
}

async fn update(api: &Api, b: &str, ls: &str, bad: StatusCode) -> Response {
    let (user, pass, _, _) = body(b);
    if user.is_empty() || pass.is_empty() {
        return unset(bad);
    }
    let found = api
        .db
        .account_from_context(&user, ls, "", 0)
        .await
        .ok()
        .flatten();
    if found.is_none() {
        return send(
            bad,
            json!({"error": "Failed to find associated loginserver account!"}),
        );
    }
    if auth::update_credentials(&api.db, &user, &pass, ls).await {
        send(
            StatusCode::OK,
            json!({"message": "Loginserver account credentials updated!"}),
        )
    } else {
        send(
            bad,
            json!({"error": "Failed to update loginserver account credentials!"}),
        )
    }
}

async fn update_local(State(api): S, h: HeaderMap, b: String) -> Response {
    if let Some(r) = deny(&api, &h, true) {
        return r;
    }
    update(&api, &b, "local", StatusCode::BAD_REQUEST).await
}

async fn update_external(State(api): S, h: HeaderMap, b: String) -> Response {
    if let Some(r) = deny(&api, &h, true) {
        return r;
    }
    // the C++ external update route never sets an error status
    update(&api, &b, "eqemu", StatusCode::OK).await
}

async fn validate_external(State(api): S, h: HeaderMap, b: String) -> Response {
    if let Some(r) = deny(&api, &h, false) {
        return r;
    }
    let (user, pass, _, _) = body(&b);
    if user.is_empty() || pass.is_empty() {
        return unset(StatusCode::OK);
    }
    // CheckExternalLoginserverUserCredentials (LSPX, login.eqemulator.net) is not ported: always "invalid"
    send(
        StatusCode::BAD_REQUEST,
        json!({"error": "Credentials invalid!"}),
    )
}

async fn healthcheck(State(api): S) -> Response {
    let status = health_check_user_login(api.probe_ip, api.sod_port).await;
    let mut v = json!({"status": status});
    if status == 0 {
        v["message"] = json!("Process unresponsive, exiting...");
        log!("[api] probes healthcheck unresponsive, exiting...");
    }
    let r = send(StatusCode::OK, v);
    if status == 0 {
        // as C++: std::exit(0) right after answering
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            std::process::exit(0)
        });
    }
    r
}

/// The address the health check logs in at: the one the client sockets are bound to
/// (general.bind_address), the loopback address when they listen on every interface. The check
/// went to 127.0.0.1 whatever the bind address: bound to one interface, nothing answered there and
/// the probe ended the process as unresponsive.
pub fn probe_ip(bind_address: &str) -> std::net::IpAddr {
    match bind_address.parse::<std::net::IpAddr>() {
        Ok(ip) if !ip.is_unspecified() => ip,
        Ok(ip) if ip.is_ipv6() => std::net::Ipv6Addr::LOCALHOST.into(),
        _ => std::net::Ipv4Addr::LOCALHOST.into(),
    }
}

/// AccountManagement::HealthCheckUserLogin: log in as "healthcheckuser" over UDP and return the error string id.
pub async fn health_check_user_login(ip: std::net::IpAddr, port: u16) -> u32 {
    let local: std::net::IpAddr = if ip.is_ipv6() {
        std::net::Ipv6Addr::UNSPECIFIED.into()
    } else {
        std::net::Ipv4Addr::UNSPECIFIED.into()
    };
    let Ok(sock) = tokio::net::UdpSocket::bind((local, 0)).await else {
        return 0;
    };
    if sock.connect((ip, port)).await.is_err() {
        return 0;
    }
    let start = Instant::now();
    let mut c = Connection::new_client(rand::random(), start);
    let mut sent_ready = false;
    let mut buf = [0u8; 2048];
    while start.elapsed() < Duration::from_millis(2000) {
        for d in c.outgoing.drain(..) {
            let _ = sock.send(&d).await;
        }
        if let Ok(Ok(n)) =
            tokio::time::timeout(Duration::from_millis(16), sock.recv(&mut buf)).await
        {
            c.process_packet(&buf[..n], Instant::now());
        }
        let now = Instant::now();
        if c.status == Status::Connected && !sent_ready {
            sent_ready = true;
            c.queue_packet(&[1, 0, 2, 0, 0, 0], now); // OP_SessionReady, sequence 2
        }
        while let Some(p) = c.incoming.pop_front() {
            match p.get(..2) {
                Some([0x17, 0]) => {
                    // OP_ChatMessage: send OP_Login
                    let plain = b"healthcheckuser\0healthcheckpassword\0";
                    let mut l = vec![2, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    l.extend(crate::crypto::des_encrypt(plain));
                    c.queue_packet(&l, now);
                }
                Some([0x18, 0]) if p.len() >= 12 => {
                    let enc = &p[12..12 + (p.len() - 12) / 8 * 8];
                    return crate::crypto::des_decrypt(enc)
                        .and_then(|d| d.get(1..3).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32))
                        .unwrap_or(0);
                }
                _ => {}
            }
        }
        c.tick(now);
    }
    0
}

pub fn router(api: Arc<Api>) -> Router {
    Router::new()
        .route("/v1/servers/list", get(servers_list))
        .route("/v1/account/create", post(account_create))
        .route("/v1/account/create/external", post(account_create_external))
        .route(
            "/v1/account/credentials/validate/local",
            post(validate_local),
        )
        .route("/v1/account/credentials/update/local", post(update_local))
        .route(
            "/v1/account/credentials/update/external",
            post(update_external),
        )
        .route(
            "/v1/account/credentials/validate/external",
            post(validate_external),
        )
        .route("/probes/healthcheck", get(healthcheck))
        .with_state(api)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    fn api(db: Db) -> Arc<Api> {
        let (tx, mut rx) = mpsc::unbounded_channel::<oneshot::Sender<Value>>();
        tokio::spawn(async move {
            while let Some(r) = rx.recv().await {
                let _ = r.send(json!([]));
            }
        });
        let mut tokens = HashMap::new();
        tokens.insert(
            "r".into(),
            ApiToken {
                token: "r".into(),
                can_read: true,
                can_write: false,
            },
        );
        tokens.insert(
            "w".into(),
            ApiToken {
                token: "w".into(),
                can_read: true,
                can_write: true,
            },
        );
        let opts = Opts {
            mode: 14,
            auto_create: true,
            unregistered_allowed: true,
            dev_test_bottom: false,
            special_bottom: false,
        };
        Arc::new(Api {
            db,
            opts,
            tokens,
            sod_port: 1,
            probe_ip: std::net::Ipv4Addr::LOCALHOST.into(),
            server_list: tx,
        })
    }

    async fn call(a: &Arc<Api>, method: &str, uri: &str, token: &str, body: &str) -> (u16, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("Authorization", format!("Bearer {token}"))
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = router(a.clone()).oneshot(req).await.unwrap();
        let st = res.status().as_u16();
        let b = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        (st, serde_json::from_slice(&b).unwrap())
    }

    #[tokio::test]
    async fn auth_and_routes_against_scratch_tables() {
        crate::db::scratch::with_scratch(|db| async move {
            let a = api(db);
            let (st, v) = call(&a, "GET", "/v1/servers/list", "nope", "").await;
            assert_eq!(
                (st, v["message"].as_str()),
                (
                    401,
                    Some("Authorization token is either invalid or cannot read!")
                )
            );
            let (st, v) = call(&a, "GET", "/v1/servers/list", "r", "").await;
            assert_eq!(
                (st, v["message"].as_str()),
                (200, Some("There were no results found"))
            );
            let (st, _) = call(&a, "POST", "/v1/account/create", "r", "{}").await;
            assert_eq!(st, 401);
            let (st, v) = call(&a, "POST", "/v1/account/create", "w", "not json").await;
            assert_eq!(
                (st, v["error"].as_str()),
                (400, Some("Username or password not set"))
            );
            let mk = r#"{"username":"apiuser","password":"pw"}"#;
            let (st, v) = call(&a, "POST", "/v1/account/create", "w", mk).await;
            assert_eq!((st, v["data"]["account_id"].as_i64()), (200, Some(1)));
            let (st, v) = call(&a, "POST", "/v1/account/create", "w", mk).await;
            assert_eq!(
                (st, v["error"].as_str()),
                (400, Some("Account already exists!"))
            );
            let (st, v) = call(
                &a,
                "POST",
                "/v1/account/credentials/validate/local",
                "r",
                mk,
            )
            .await;
            assert_eq!((st, v["data"]["account_id"].as_i64()), (200, Some(1)));
            let new = r#"{"username":"apiuser","password":"pw2"}"#;
            let (st, _) = call(&a, "POST", "/v1/account/credentials/update/local", "w", new).await;
            assert_eq!(st, 200);
            let (st, _) = call(
                &a,
                "POST",
                "/v1/account/credentials/validate/local",
                "r",
                mk,
            )
            .await;
            assert_eq!(st, 400);
            let ext = r#"{"username":"extuser","password":"pw","login_account_id":77}"#;
            let (_, v) = call(&a, "POST", "/v1/account/create/external", "w", ext).await;
            assert_eq!(v["data"]["account_id"].as_i64(), Some(77));
            let (st, v) = call(
                &a,
                "POST",
                "/v1/account/credentials/update/external",
                "w",
                r#"{"username":"x","password":"y"}"#,
            )
            .await;
            assert_eq!(
                (st, v["error"].as_str()),
                (200, Some("Failed to find associated loginserver account!"))
            );
        })
        .await;
    }
    #[test]
    fn the_health_check_goes_where_the_clients_are_served() {
        let ip = |s: &str| probe_ip(s).to_string();
        assert_eq!(ip("0.0.0.0"), "127.0.0.1");
        assert_eq!(ip("127.0.0.1"), "127.0.0.1");
        assert_eq!(ip("192.0.2.7"), "192.0.2.7");
        assert_eq!(ip("::"), "::1");
        assert_eq!(ip("not an address"), "127.0.0.1");
    }
}
