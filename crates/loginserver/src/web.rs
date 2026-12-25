//! loginserver_webserver.cpp: the web API (only started when web_api.enabled).

use crate::auth::{self, Opts};
use crate::db::{ApiToken, Db};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub struct Api {
    pub db: Db,
    pub opts: Opts,
    pub tokens: HashMap<String, ApiToken>,
    pub sod_port: u16,
    pub server_list: mpsc::UnboundedSender<oneshot::Sender<Value>>,
    /// a thread of `rust-server`: the failed health check does not end the process (world and the
    /// zones run in it)
    pub hosted: bool,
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
    // LSPX: only with the environment variable set (`api.opts.lspx` is its address); else no account
    let id = match &api.opts.lspx {
        Some(addr) => crate::lspx::check_external(addr, &user, pass.as_bytes()).await,
        None => 0,
    };
    if id > 0 {
        return send(
            StatusCode::OK,
            json!({"message": "Credentials valid!", "data": {"account_id": id}}),
        );
    }
    send(
        StatusCode::BAD_REQUEST,
        json!({"error": "Credentials invalid!"}),
    )
}

async fn healthcheck(State(api): S) -> Response {
    let status = health_check_user_login(api.sod_port).await;
    let mut v = json!({"status": status});
    if status == 0 {
        if api.hosted {
            v["message"] = json!("Loginserver unresponsive");
            log!("[api] probes healthcheck unresponsive");
        } else {
            v["message"] = json!("Process unresponsive, exiting...");
            log!("[api] probes healthcheck unresponsive, exiting...");
        }
    }
    let r = send(StatusCode::OK, v);
    if status == 0 && !api.hosted {
        // as C++: std::exit(0) right after answering
        tokio::spawn(async {
            eq_clock::real::sleep(Duration::from_millis(100)).await;
            std::process::exit(0)
        });
    }
    r
}

/// AccountManagement::HealthCheckUserLogin: log in as "healthcheckuser" over UDP and return the error string id.
pub async fn health_check_user_login(port: u16) -> u32 {
    // one at a time: the probe's session takes one of the loopback places
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let target = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    crate::lspx::login_probe(
        target,
        "healthcheckuser",
        b"healthcheckpassword",
        Duration::from_millis(2000),
    )
    .await
    .and_then(|d| d.get(1..3).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32))
    .unwrap_or(0)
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
            lspx: None,
        };
        Arc::new(Api {
            db,
            opts,
            tokens,
            sod_port: 1,
            server_list: tx,
            hosted: false,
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

    /// The health probe runs one at a time: a second waits for the first to end, so the probes never take
    /// more than one of the places kept for loopback sessions.
    #[tokio::test]
    async fn health_probes_run_one_at_a_time() {
        // a server that hears the probes and answers none
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let probes = [(); 2].map(|_| tokio::spawn(health_check_user_login(port)));
        let mut from = std::collections::HashSet::new();
        let mut buf = [0u8; 2048];
        let second = eq_clock::real::now() + std::time::Duration::from_millis(1000);
        while let Ok(Ok((_, a))) =
            eq_clock::real::timeout_at(second, server.recv_from(&mut buf)).await
        {
            from.insert(a);
        }
        assert_eq!(from.len(), 1, "one probe while the first still waits");
        for p in probes {
            assert_eq!(p.await.unwrap(), 0);
        }
    }
}
