use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::gmail::service::AppState;
use crate::support::error::{AppError, AppResult};
use crate::today::auth;
use crate::today::client::Account;
use crate::today::session::StoredSession;

pub async fn serve(state: AppState) -> AppResult<()> {
    let host = state.cfg.server.host.clone();
    let port = state.cfg.server.port;
    if state.cfg.server.api_key.trim().is_empty() && !is_loopback_host(&host) {
        return Err(AppError::config(format!(
            "server.host is {} but server.api_key is empty in config.json; set an api_key before binding a non loopback host",
            host
        )));
    }
    let api = Router::new()
        .route("/api/session", get(session_status))
        .route("/api/login/otp", post(login_otp))
        .route("/api/login/verify", post(login_verify))
        .route("/api/logout", post(logout))
        .route("/api/accounts", get(list_accounts))
        .route("/api/accounts/refresh", post(refresh_account))
        .route("/api/accounts/remove", post(remove_account))
        .route("/api/backup", post(create_backup))
        .route("/api/restore", post(restore_backup))
        .route("/api/mail/list", post(mail_list))
        .route("/api/mail/direct/accounts", post(mail_direct_accounts))
        .route("/api/mail/direct/connect", post(mail_direct_connect))
        .route("/api/mail/direct/connect/status", post(mail_direct_connect_status))
        .route("/api/mail/direct/disconnect", post(mail_direct_disconnect))
        .route("/api/mail/inbox", post(mail_inbox))
        .route("/api/mail/get", post(mail_get))
        .route("/api/logs", get(list_logs).delete(clear_logs))
        .route("/api/audit", get(list_audit))
        .route("/api/settings", get(settings_view))
        .route("/api/models", get(list_models))
        .route("/api/model", post(set_model))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));
    let app = Router::new()
        .route("/", get(crate::web::index))
        .route("/assets/css/tokens.css", get(crate::web::tokens))
        .route("/assets/css/glass.css", get(crate::web::glass))
        .route("/assets/css/layout.css", get(crate::web::layout))
        .route("/assets/css/motion.css", get(crate::web::motion))
        .route("/assets/js/i18n.js", get(crate::web::js_i18n))
        .route("/assets/js/prefs.js", get(crate::web::js_prefs))
        .route("/assets/js/api.js", get(crate::web::js_api))
        .route("/assets/js/store.js", get(crate::web::js_store))
        .route("/assets/js/components.js", get(crate::web::js_components))
        .route("/assets/js/main.js", get(crate::web::js_main))
        .route("/healthz", get(healthz))
        .route("/openapi.yaml", get(crate::web::openapi_yaml))
        .route("/docs", get(crate::web::docs))
        .merge(api)
        .with_state(state.clone());
    let addr: SocketAddr = format!("{}:{}", host, port)
        .parse()
        .map_err(|err| AppError::config(format!("the listen address is not valid: {}", err)))?;
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|err| AppError::io(format!("the server could not bind {}: {}", addr, err)))?;
    crate::support::log::lg(&format!(
        "The Today Gmail panel is listening on {} port {}",
        host, port
    ));
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|err| AppError::io(format!("the server stopped with an error: {}", err)))
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .map(|addr| addr.is_loopback())
            .unwrap_or(false)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum KeyIdentity {
    Full,
    Readonly,
    Rejected,
}

impl KeyIdentity {
    fn label(&self) -> &'static str {
        match self {
            KeyIdentity::Full => "full",
            KeyIdentity::Readonly => "readonly",
            KeyIdentity::Rejected => "rejected",
        }
    }
}

/// Which key a request carries. With no api key configured the server is
/// loopback only and every caller is the operator, so identity is full
/// and a readonly key has no effect until an api key is also set.
fn classify_key(api_key: &str, readonly_api_key: &str, provided: &str) -> KeyIdentity {
    let expected = api_key.trim();
    if expected.is_empty() {
        return KeyIdentity::Full;
    }
    if constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
        return KeyIdentity::Full;
    }
    let readonly = readonly_api_key.trim();
    if !readonly.is_empty() && constant_time_eq(provided.as_bytes(), readonly.as_bytes()) {
        return KeyIdentity::Readonly;
    }
    KeyIdentity::Rejected
}

/// The only routes a readonly key may use: reading session state, mail,
/// models and the redacted settings view. Login, logout, model changes,
/// log clearing and the audit trail stay with the full key.
fn readonly_allowed(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        ("GET", "/api/session")
            | ("GET", "/api/accounts")
            | ("POST", "/api/mail/list")
            | ("POST", "/api/mail/direct/accounts")
            | ("POST", "/api/mail/inbox")
            | ("POST", "/api/mail/get")
            | ("GET", "/api/models")
            | ("GET", "/api/settings")
    )
}

fn forbidden() -> Response {
    let body = json!({
        "ok": false,
        "error": "forbidden",
        "detail": "the readonly api key cannot use this endpoint"
    });
    (StatusCode::FORBIDDEN, Json(body)).into_response()
}

async fn require_api_key(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().to_string();
    let path = request.uri().path().to_string();
    let ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip().to_string())
        .unwrap_or_else(|| String::from("unknown"));
    let forwarded_for = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let provided = request
        .headers()
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let identity = classify_key(
        &state.cfg.server.api_key,
        &state.cfg.server.readonly_api_key,
        provided,
    );
    let mail_limited = path.starts_with("/api/mail/")
        && identity != KeyIdentity::Rejected
        && (identity == KeyIdentity::Full || readonly_allowed(&method, &path))
        && mail_rate_limited(
            identity.label(),
            state.cfg.server.mail_rate_limit_per_minute as usize,
        );
    let response = if mail_limited {
        mail_too_many_requests()
    } else {
        match identity {
            KeyIdentity::Full => next.run(request).await,
            KeyIdentity::Readonly if readonly_allowed(&method, &path) => {
                next.run(request).await
            }
            KeyIdentity::Readonly => forbidden(),
            KeyIdentity::Rejected => fail(AppError::auth(String::from(
                "a valid X-API-Key header is required",
            ))),
        }
    };
    crate::support::audit::record(
        &ip,
        forwarded_for.as_deref(),
        &method,
        &path,
        identity.label(),
        response.status().as_u16(),
    );
    response
}

/// Sliding window limit for the login routes, keyed by route and email so
/// one address cannot be flooded with codes or guesses. Runs after the api
/// key check, so unauthenticated traffic never reaches it.
fn login_rate_limited(route: &str, email: &str, max: usize) -> bool {
    static HITS: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    let hits = HITS.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let window = Duration::from_secs(60);
    let key = format!("{}:{}", route, email.to_lowercase());
    let mut map = match hits.lock() {
        Ok(map) => map,
        Err(poisoned) => poisoned.into_inner(),
    };
    let entry = map.entry(key).or_default();
    entry.retain(|at| now.duration_since(*at) < window);
    if entry.len() >= max {
        return true;
    }
    entry.push(now);
    false
}

/// Sliding window limit for the mail routes, counted per key identity so
/// a leaked key cannot spam Today prompts and burn the account quota.
/// Full and readonly keys have separate windows. A limit of zero in
/// config disables it. Runs after the api key check, so unauthenticated
/// traffic never reaches it.
fn mail_rate_limited(identity: &str, max: usize) -> bool {
    if max == 0 {
        return false;
    }
    static HITS: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    let hits = HITS.get_or_init(|| Mutex::new(HashMap::new()));
    let now = Instant::now();
    let window = Duration::from_secs(60);
    let mut map = match hits.lock() {
        Ok(map) => map,
        Err(poisoned) => poisoned.into_inner(),
    };
    let entry = map.entry(identity.to_string()).or_default();
    entry.retain(|at| now.duration_since(*at) < window);
    if entry.len() >= max {
        return true;
    }
    entry.push(now);
    false
}

fn mail_too_many_requests() -> Response {
    let body = json!({
        "ok": false,
        "error": "rate_limited",
        "detail": "too many mail requests for this key, wait a minute and try again"
    });
    (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response()
}

fn too_many_requests() -> Response {
    let body = json!({
        "ok": false,
        "error": "rate_limited",
        "detail": "too many login attempts for this email, wait a minute and try again"
    });
    (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response()
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    crate::support::log::farewell();
    std::process::exit(0);
}

fn fail(err: AppError) -> Response {
    let status = match &err {
        AppError::Auth(_) | AppError::SessionExpired(_) => StatusCode::UNAUTHORIZED,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        AppError::Config(_) | AppError::Json(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::BAD_GATEWAY,
    };
    let body = json!({ "ok": false, "error": err.label(), "detail": err.to_string() });
    (status, Json(body)).into_response()
}

async fn healthz(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "connected": state.connected_email().is_some(),
        "accounts": state.account_count(),
        "auth_required": !state.cfg.server.api_key.trim().is_empty(),
        "version": env!("CARGO_PKG_VERSION")
    }))
}

async fn session_status(State(state): State<AppState>) -> Json<Value> {
    let email = state.connected_email();
    let tunnel = crate::net::cloudflared::status();
    Json(json!({
        "ok": true,
        "connected": email.is_some(),
        "email": email.unwrap_or_default(),
        "accounts": state.account_count(),
        "tunnel": tunnel
    }))
}

async fn login_otp(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let email = body
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if login_rate_limited("otp", &email, 5) {
        state.record("POST", "/api/login/otp", 429, 0, "login code rate limited");
        return too_many_requests();
    }
    let result = auth::send_otp(&state.cfg, &email).await;
    match result {
        Ok(()) => {
            state.record(
                "POST",
                "/api/login/otp",
                200,
                started.elapsed().as_millis(),
                "login code sent",
            );
            Json(json!({ "ok": true })).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/login/otp",
                400,
                started.elapsed().as_millis(),
                "login code failed",
            );
            fail(err)
        }
    }
}

async fn login_verify(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let email = body
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let code = body
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if login_rate_limited("verify", &email, 10) {
        state.record(
            "POST",
            "/api/login/verify",
            429,
            0,
            "session verify rate limited",
        );
        return too_many_requests();
    }
    let outcome = verify_and_store(&state, &email, &code).await;
    match outcome {
        Ok(session) => {
            // A session that cannot be stored is a failed login, never
            // a success with an empty account id.
            let id = match state.install_session(session.clone()) {
                Ok(id) => id,
                Err(err) => {
                    state.record(
                        "POST",
                        "/api/login/verify",
                        502,
                        started.elapsed().as_millis(),
                        "session verified but could not be saved",
                    );
                    return fail(err);
                }
            };
            // A new Today account is one of the few moments the
            // connector api is read, so its Gmail list and slots
            // land in the map right away. Best effort only.
            let _ = state.refresh_account(&id).await;
            state.record(
                "POST",
                "/api/login/verify",
                200,
                started.elapsed().as_millis(),
                "session verified",
            );
            Json(json!({
                "ok": true,
                "email": session.email,
                "account_id": id,
                "accounts": state.account_count()
            }))
            .into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/login/verify",
                400,
                started.elapsed().as_millis(),
                "session verify failed",
            );
            fail(err)
        }
    }
}

pub async fn verify_and_store(
    state: &AppState,
    email: &str,
    code: &str,
) -> AppResult<StoredSession> {
    let cookie = auth::verify_otp(&state.cfg, email, code).await?;
    let normal = auth::normalise_cookie(&cookie);
    let device = crate::today::client::device_id(&normal);
    let mut temp = Account::new(normal.clone(), device, String::new());
    let uid = state.client.resolve_uid(&temp).await?;
    temp.uid = uid.clone();
    Ok(auth::build_session(email, &normal, &uid))
}

async fn logout(State(state): State<AppState>) -> Response {
    state.logout();
    state.record("POST", "/api/logout", 200, 0, "session removed");
    Json(json!({ "ok": true })).into_response()
}

async fn mail_direct_accounts(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let started = Instant::now();
    let account_id = body.get("account_id").and_then(Value::as_str);
    // Answered from the map file. A refresh is only honoured for the
    // full key, the readonly key can never trigger a connector call.
    let provided = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let full = classify_key(
        &state.cfg.server.api_key,
        &state.cfg.server.readonly_api_key,
        provided,
    ) == KeyIdentity::Full;
    let refresh = full && body.get("refresh").and_then(Value::as_bool) == Some(true);
    match state.direct_accounts(account_id, refresh).await {
        Ok(out) => {
            let count = out
                .get("gmail_accounts")
                .and_then(Value::as_array)
                .map(|items| items.len())
                .unwrap_or(0);
            state.record(
                "POST",
                "/api/mail/direct/accounts",
                200,
                started.elapsed().as_millis(),
                &format!("the direct list returned {} gmail accounts", count),
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/mail/direct/accounts",
                502,
                started.elapsed().as_millis(),
                &format!("the direct list failed: {}", err),
            );
            fail(err)
        }
    }
}

async fn mail_direct_connect(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    // Connect always targets one Today account card, never a general
    // automatic pick. Without account_id the first account is used for
    // older callers.
    let account_id = body.get("account_id").and_then(Value::as_str);
    match state.direct_connect_start(account_id).await {
        Ok(out) => {
            state.record(
                "POST",
                "/api/mail/direct/connect",
                200,
                started.elapsed().as_millis(),
                "the connector oauth link is ready",
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/mail/direct/connect",
                502,
                started.elapsed().as_millis(),
                &format!("the connector oauth start failed: {}", err),
            );
            fail(err)
        }
    }
}

async fn mail_direct_connect_status(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Response {
    let started = Instant::now();
    let state_value = body.get("state").and_then(Value::as_str).unwrap_or("");
    if state_value.trim().is_empty() {
        state.record(
            "POST",
            "/api/mail/direct/connect/status",
            400,
            started.elapsed().as_millis(),
            "the connect status request misses the state field",
        );
        return fail(AppError::json(String::from(
            "the connect status request needs a state field",
        )));
    }
    match state.direct_connect_status(state_value).await {
        Ok(out) => {
            let status = out.get("status").and_then(Value::as_str).unwrap_or("");
            state.record(
                "POST",
                "/api/mail/direct/connect/status",
                200,
                started.elapsed().as_millis(),
                &format!("the connector oauth status is {}", status),
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/mail/direct/connect/status",
                502,
                started.elapsed().as_millis(),
                &format!("the connector oauth status failed: {}", err),
            );
            fail(err)
        }
    }
}

async fn mail_direct_disconnect(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let connection_id = body
        .get("connectionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if connection_id.trim().is_empty() {
        state.record(
            "POST",
            "/api/mail/direct/disconnect",
            400,
            started.elapsed().as_millis(),
            "the disconnect request misses the connectionId field",
        );
        return fail(AppError::json(String::from(
            "the disconnect request needs a connectionId field",
        )));
    }
    match state
        .direct_disconnect(&connection_id, body.get("account_id").and_then(Value::as_str))
        .await
    {
        Ok(out) => {
            state.record(
                "POST",
                "/api/mail/direct/disconnect",
                200,
                started.elapsed().as_millis(),
                "the gmail connection was removed",
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/mail/direct/disconnect",
                502,
                started.elapsed().as_millis(),
                &format!("the gmail disconnect failed: {}", err),
            );
            fail(err)
        }
    }
}

async fn list_accounts(State(state): State<AppState>) -> Json<Value> {
    // From the map file, opening the panel never hits Today.
    Json(state.accounts_json())
}

async fn refresh_account(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let account_id = body
        .get("account_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if account_id.is_empty() {
        return fail(AppError::json(String::from(
            "the refresh request needs an account_id field",
        )));
    }
    match state.refresh_account(&account_id).await {
        Ok(entry) => {
            state.record(
                "POST",
                "/api/accounts/refresh",
                200,
                started.elapsed().as_millis(),
                "one Today account map entry refreshed",
            );
            Json(json!({ "ok": true, "account": entry })).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/accounts/refresh",
                502,
                started.elapsed().as_millis(),
                "the account refresh failed",
            );
            fail(err)
        }
    }
}

async fn remove_account(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let account_id = body
        .get("account_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if account_id.is_empty() {
        return fail(AppError::json(String::from(
            "the remove request needs an account_id field",
        )));
    }
    match state.remove_account(&account_id) {
        Ok(()) => {
            state.record("POST", "/api/accounts/remove", 200, 0, "one Today account removed");
            Json(json!({ "ok": true, "accounts": state.account_count() })).into_response()
        }
        Err(err) => fail(err),
    }
}

/// Full key only, like every write route. The password is used to seal
/// the backup and is never stored or logged.
async fn create_backup(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    match state.create_backup(password) {
        Ok(out) => {
            state.record(
                "POST",
                "/api/backup",
                200,
                started.elapsed().as_millis(),
                "an encrypted backup was created",
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/backup",
                400,
                started.elapsed().as_millis(),
                "the backup was not created",
            );
            fail(err)
        }
    }
}

/// Full key only. Accepts the backup envelope as an object or as the
/// raw file text. A wrong password changes nothing.
async fn restore_backup(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let envelope_value = match body.get("backup") {
        Some(Value::String(text)) => serde_json::from_str::<Value>(text).unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    };
    let envelope: crate::backup::BackupEnvelope = match serde_json::from_value(envelope_value) {
        Ok(found) => found,
        Err(_) => {
            state.record(
                "POST",
                "/api/restore",
                400,
                started.elapsed().as_millis(),
                "the restore file was not a backup",
            );
            return fail(AppError::config(String::from(
                "this file is not a supported TodayAI Mail backup",
            )));
        }
    };
    match state.restore_backup(&envelope, password) {
        Ok(out) => {
            state.record(
                "POST",
                "/api/restore",
                200,
                started.elapsed().as_millis(),
                "accounts were restored from an encrypted backup",
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/restore",
                400,
                started.elapsed().as_millis(),
                "the restore was refused",
            );
            fail(err)
        }
    }
}

async fn mail_list(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    match state.list_json(body).await {
        Ok(out) => {
            let count = out
                .get("gmail_accounts")
                .and_then(Value::as_array)
                .map(|items| items.len())
                .unwrap_or(0);
            state.record(
                "POST",
                "/api/mail/list",
                200,
                started.elapsed().as_millis(),
                &format!("the list returned {} gmail accounts", count),
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/mail/list",
                502,
                started.elapsed().as_millis(),
                "list request failed",
            );
            fail(err)
        }
    }
}

async fn mail_inbox(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let from = body
        .get("from")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let to = body
        .get("to")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if from.is_empty() || to.is_empty() {
        state.record(
            "POST",
            "/api/mail/inbox",
            400,
            started.elapsed().as_millis(),
            "inbox request needs from and to",
        );
        return fail(AppError::config(String::from(
            "the inbox request needs both a from sender and a to recipient",
        )));
    }
    match state.list_json(body).await {
        Ok(out) => {
            let count = out
                .get("messages")
                .and_then(Value::as_array)
                .map(|items| items.len())
                .unwrap_or(0);
            state.record(
                "POST",
                "/api/mail/inbox",
                200,
                started.elapsed().as_millis(),
                &format!("inbox returned {} messages", count),
            );
            Json(out).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/mail/inbox",
                502,
                started.elapsed().as_millis(),
                "inbox request failed",
            );
            fail(err)
        }
    }
}

async fn mail_get(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    match state.get_json(body).await {
        Ok(out) => {
            state.record(
                "POST",
                "/api/mail/get",
                200,
                started.elapsed().as_millis(),
                "one email returned",
            );
            Json(out).into_response()
        }
        Err(err) => {
            let status = if matches!(err, AppError::NotFound(_)) {
                404
            } else {
                502
            };
            state.record(
                "POST",
                "/api/mail/get",
                status,
                started.elapsed().as_millis(),
                "email fetch failed",
            );
            fail(err)
        }
    }
}

async fn list_logs(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let limit = params
        .get("limit")
        .and_then(|item| item.parse::<usize>().ok())
        .unwrap_or(200)
        .clamp(1, 500);
    Json(json!({ "ok": true, "logs": state.logs_json(limit) }))
}

async fn list_audit(
    Query(params): Query<HashMap<String, String>>,
) -> Json<Value> {
    let limit = params
        .get("limit")
        .and_then(|item| item.parse::<usize>().ok())
        .unwrap_or(200)
        .clamp(1, 500);
    Json(json!({ "ok": true, "audit": crate::support::audit::recent(limit) }))
}

async fn clear_logs(State(state): State<AppState>) -> Json<Value> {
    state.clear_logs();
    Json(json!({ "ok": true }))
}

async fn settings_view(State(state): State<AppState>) -> Json<Value> {
    let mut cfg = (*state.cfg).clone();
    let api_key_set = !cfg.server.api_key.trim().is_empty();
    let readonly_api_key_set = !cfg.server.readonly_api_key.trim().is_empty();
    cfg.server.api_key = String::new();
    cfg.server.readonly_api_key = String::new();
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "connected": state.connected_email().is_some(),
        "email": state.connected_email().unwrap_or_default(),
        "accounts": state.account_count(),
        "api_key_set": api_key_set,
        "readonly_api_key_set": readonly_api_key_set,
        "config": cfg,
        "tunnel": crate::net::cloudflared::status()
    }))
}

async fn list_models(State(state): State<AppState>) -> Json<Value> {
    let selected = state.current_model();
    let mut models: Vec<String> = Vec::new();
    if state.connected_email().is_some() {
        if let Ok(account) = state.current() {
            match state.client.models(&account).await {
                Ok(found) => models = found,
                Err(err) => {
                    if let Some(id) = state.first_account_id() {
                        state.note_session_failure(&id, &err);
                    }
                }
            }
        }
    }
    Json(json!({ "ok": true, "models": models, "selected": selected }))
}

async fn set_model(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let started = Instant::now();
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    match state.set_model(&model).await {
        Ok(selected) => {
            state.record(
                "POST",
                "/api/model",
                200,
                started.elapsed().as_millis(),
                "model selection saved",
            );
            Json(json!({ "ok": true, "selected": selected })).into_response()
        }
        Err(err) => {
            state.record(
                "POST",
                "/api/model",
                400,
                started.elapsed().as_millis(),
                "model selection failed",
            );
            fail(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_rate_limit_trips_after_max_hits() {
        let email = "ratelimit-test@example.com";
        for _ in 0..3 {
            assert!(!login_rate_limited("test-route", email, 3));
        }
        assert!(login_rate_limited("test-route", email, 3));
        // A different email has its own window.
        assert!(!login_rate_limited("test-route", "other@example.com", 3));
    }

    #[test]
    fn mail_rate_limit_trips_per_identity() {
        for _ in 0..3 {
            assert!(!mail_rate_limited("test-full", 3));
        }
        assert!(mail_rate_limited("test-full", 3));
        // The readonly identity has its own window.
        assert!(!mail_rate_limited("test-readonly", 3));
        // Zero disables the limit.
        assert!(!mail_rate_limited("test-full", 0));
    }

    #[test]
    fn keys_classify_into_full_readonly_and_rejected() {
        assert_eq!(classify_key("full-key", "read-key", "full-key"), KeyIdentity::Full);
        assert_eq!(
            classify_key("full-key", "read-key", "read-key"),
            KeyIdentity::Readonly
        );
        assert_eq!(classify_key("full-key", "read-key", "nope"), KeyIdentity::Rejected);
        assert_eq!(classify_key("full-key", "read-key", ""), KeyIdentity::Rejected);
        // No readonly key configured: only the full key works.
        assert_eq!(classify_key("full-key", "", "read-key"), KeyIdentity::Rejected);
        // No api key at all: loopback mode, caller is the operator.
        assert_eq!(classify_key("", "read-key", ""), KeyIdentity::Full);
    }

    #[test]
    fn readonly_key_only_reaches_read_routes() {
        for (method, path) in [
            ("GET", "/api/session"),
            ("POST", "/api/mail/list"),
            ("POST", "/api/mail/inbox"),
            ("POST", "/api/mail/get"),
            ("GET", "/api/models"),
            ("GET", "/api/settings"),
            ("GET", "/api/accounts"),
            ("POST", "/api/mail/direct/accounts"),
        ] {
            assert!(readonly_allowed(method, path), "{} {}", method, path);
        }
        for (method, path) in [
            ("POST", "/api/login/otp"),
            ("POST", "/api/login/verify"),
            ("POST", "/api/logout"),
            ("POST", "/api/model"),
            ("GET", "/api/logs"),
            ("DELETE", "/api/logs"),
            ("GET", "/api/audit"),
            ("POST", "/api/accounts/refresh"),
            ("POST", "/api/accounts/remove"),
            ("POST", "/api/backup"),
            ("POST", "/api/restore"),
            ("POST", "/api/mail/direct/connect"),
            ("POST", "/api/mail/direct/connect/status"),
            ("POST", "/api/mail/direct/disconnect"),
        ] {
            assert!(!readonly_allowed(method, path), "{} {}", method, path);
        }
    }
}
