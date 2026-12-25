use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_TYPE, COOKIE, ORIGIN,
    USER_AGENT,
};
use reqwest::{Client as Http, Method, StatusCode};
use serde_json::{json, Value};

use crate::config::Config;
use crate::support::error::{AppError, AppResult};

pub struct Account {
    pub cookie: String,
    pub device_id: String,
    pub uid: String,
    token: Mutex<Option<(String, Instant)>>,
}

impl Account {
    pub fn new(cookie: String, device_id: String, uid: String) -> Account {
        Account {
            cookie,
            device_id,
            uid,
            token: Mutex::new(None),
        }
    }

    pub fn from_session(stored: &crate::today::session::StoredSession) -> Account {
        Account::new(
            stored.cookie.clone(),
            stored.device_id.clone(),
            stored.uid.clone(),
        )
    }

    fn cached_token(&self) -> Option<String> {
        let guard = self.token.lock().unwrap();
        guard
            .as_ref()
            .filter(|(_, expires)| Instant::now() < *expires)
            .map(|(value, _)| value.clone())
    }

    fn store_token(&self, token: String, expires: Instant) {
        *self.token.lock().unwrap() = Some((token, expires));
    }

    fn clear_token(&self) {
        *self.token.lock().unwrap() = None;
    }
}

pub struct Client {
    pub cfg: Config,
    http: Http,
}

impl Client {
    pub fn new(cfg: Config) -> AppResult<Client> {
        let http = crate::net::proxy::http_client(Duration::from_secs(90))?;
        Ok(Client { cfg, http })
    }

    fn base_headers(&self, json_body: bool) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US"));
        if json_body {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        headers
    }

    fn app_headers(&self, account: &Account, headers: &mut HeaderMap) {
        if let Ok(value) = HeaderValue::from_str(&self.cfg.today.app_version) {
            headers.insert("X-App-Version", value);
        }
        headers.insert("X-Client-Platform", HeaderValue::from_static("android"));
        if let Ok(value) = HeaderValue::from_str(&account.device_id) {
            headers.insert("X-Device-Id", value);
        }
        headers.insert("X-Timezone", HeaderValue::from_static("Asia/Shanghai"));
        if let Ok(value) = HeaderValue::from_str(&self.cfg.user_agent()) {
            headers.insert(USER_AGENT, value);
        }
        if let Ok(value) = HeaderValue::from_str(&self.cfg.today.web_origin) {
            headers.insert(ORIGIN, value);
        }
    }

    pub async fn token(&self, account: &Account) -> AppResult<String> {
        if let Some(token) = account.cached_token() {
            return Ok(token);
        }
        let body = json!({ "audience": self.cfg.today.token_audience, "expiresIn": 3600 });
        let mut last = String::from("the token endpoint was not reached");
        for endpoint in [
            format!("{}/api/token", self.cfg.today.web_origin),
            format!("{}/api/token", self.cfg.today.token_audience),
        ] {
            let mut headers = self.base_headers(true);
            self.app_headers(account, &mut headers);
            if let Ok(value) = HeaderValue::from_str(&account.cookie) {
                headers.insert(COOKIE, value);
            }
            let response = self
                .http
                .post(&endpoint)
                .headers(headers)
                .json(&body)
                .send()
                .await;
            let response = match response {
                Ok(found) => found,
                Err(err) => {
                    last = format!("the token endpoint refused the connection: {}", err);
                    continue;
                }
            };
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if status == StatusCode::NOT_FOUND {
                last = String::from("no token endpoint answered");
                continue;
            }
            if !status.is_success() {
                if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                    // The cookie itself was refused, not a network or
                    // rate limit problem. This is the passive signal
                    // that this account session has expired.
                    return Err(AppError::session_expired(format!(
                        "the token endpoint rejected the session cookie with status {}",
                        status.as_u16()
                    )));
                }
                last = format!("the token endpoint answered status {}", status.as_u16());
                continue;
            }
            let parsed: Value = serde_json::from_str(&text).map_err(|err| {
                AppError::json(format!("the token response was not valid json: {}", err))
            })?;
            let token = parsed
                .get("token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if token.is_empty() {
                last = String::from("the token response carried no token field");
                continue;
            }
            account.store_token(token.clone(), Instant::now() + Duration::from_secs(3000));
            return Ok(token);
        }
        Err(AppError::auth(last))
    }

    fn web_headers(&self, json_body: bool) -> HeaderMap {
        let mut headers = self.base_headers(json_body);
        headers.insert("X-App-Version", HeaderValue::from_static("2.0.0"));
        headers.insert("X-Client-Platform", HeaderValue::from_static("web"));
        let device = format!("web_{}", uuid::Uuid::new_v4());
        if let Ok(value) = HeaderValue::from_str(&device) {
            headers.insert("X-Device-Id", value);
        }
        headers.insert("X-Timezone", HeaderValue::from_static("Asia/Shanghai"));
        if let Ok(value) = HeaderValue::from_str(&self.cfg.user_agent()) {
            headers.insert(USER_AGENT, value);
        }
        if let Ok(value) = HeaderValue::from_str(&self.cfg.today.web_origin) {
            headers.insert(ORIGIN, value);
        }
        headers
    }

    async fn connector_api(
        &self,
        account: &Account,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> AppResult<(u16, Value)> {
        let token = self.token(account).await?;
        let url = format!("{}{}", self.cfg.today.api_origin, path);
        let mut headers = self.web_headers(body.is_some());
        if let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", token)) {
            headers.insert(AUTHORIZATION, value);
        }
        let mut request = self.http.request(method.clone(), &url).query(query).headers(headers);
        if let Some(payload) = &body {
            request = request.json(payload);
        }
        let response = request.send().await.map_err(|err| {
            AppError::http(format!("the api call to {} failed: {}", path, err))
        })?;
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        let mut value = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        if session_rejected(status, &value) {
            account.clear_token();
            return Err(AppError::session_expired(format!(
                "the Today connector api rejected the session with status {}",
                status
            )));
        }
        if status >= 400 && value.is_null() {
            value = json!({ "_raw": text });
        } else if status >= 400 {
            if let Some(obj) = value.as_object_mut() {
                obj.insert(String::from("_raw"), Value::String(text.clone()));
            }
        }
        Ok((status, value))
    }

    pub async fn connector_accounts(&self, account: &Account) -> AppResult<(u16, Value)> {
        self.connector_api(
            account,
            Method::GET,
            "/v1/connectors/gmail/accounts",
            &[],
            None,
        )
        .await
    }

    pub async fn oauth_start(&self, account: &Account) -> AppResult<(u16, Value)> {
        let body = json!({
            "callbackUrl": format!("{}/oauth/popup/callback", self.cfg.today.web_origin),
            "operation": "add_account",
            "selectedConnectorIds": ["gmail"],
        });
        self.connector_api(
            account,
            Method::POST,
            "/v1/connectors/google/oauth/start",
            &[],
            Some(body),
        )
        .await
    }

    pub async fn oauth_status(&self, account: &Account, state: &str) -> AppResult<(u16, Value)> {
        self.connector_api(
            account,
            Method::GET,
            "/v1/connectors/google/oauth/status",
            &[("state", state.to_string())],
            None,
        )
        .await
    }

    pub async fn gmail_disconnect(
        &self,
        account: &Account,
        connection_id: &str,
    ) -> AppResult<(u16, Value)> {
        self.connector_api(
            account,
            Method::DELETE,
            &format!("/v1/connectors/google/accounts/{}", connection_id),
            &[],
            None,
        )
        .await
    }

    pub async fn api(
        &self,
        account: &Account,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> AppResult<(u16, Value)> {
        let mut refreshed = false;
        loop {
            let token = self.token(account).await?;
            let mut url = format!("{}{}", self.cfg.today.api_origin, path);
            if !query.is_empty() {
                let pairs: Vec<String> = query
                    .iter()
                    .map(|(key, value)| {
                        format!(
                            "{}={}",
                            urlencoding::encode(key),
                            urlencoding::encode(value)
                        )
                    })
                    .collect();
                url = format!("{}?{}", url, pairs.join("&"));
            }
            let mut headers = self.base_headers(body.is_some());
            self.app_headers(account, &mut headers);
            if let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", token)) {
                headers.insert(AUTHORIZATION, value);
            }
            if !account.uid.is_empty() {
                if let Ok(value) = HeaderValue::from_str(&account.uid) {
                    headers.insert("X-User-Id", value);
                }
            }
            let mut request = self.http.request(method.clone(), &url).headers(headers);
            if let Some(payload) = &body {
                request = request.json(payload);
            }
            let response = request.send().await.map_err(|err| {
                AppError::http(format!("the api call to {} failed: {}", path, err))
            })?;
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            if status == 401 && !refreshed {
                // The cached bearer token may simply be stale. Drop it
                // and retry once with a fresh token before believing
                // the session itself is dead.
                refreshed = true;
                account.clear_token();
                continue;
            }
            let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if session_rejected(status, &value) {
                account.clear_token();
                return Err(AppError::session_expired(format!(
                    "the Today api rejected the session with status {}",
                    status
                )));
            }
            return Ok((status, value));
        }
    }

    pub async fn get(
        &self,
        account: &Account,
        path: &str,
        query: &[(&str, String)],
    ) -> AppResult<Value> {
        let (status, value) = self.api(account, Method::GET, path, query, None).await?;
        if status >= 400 {
            return Err(AppError::upstream(format!(
                "the Today api answered status {}",
                status
            )));
        }
        Ok(unwrap_data(&value))
    }

    pub async fn resolve_uid(&self, account: &Account) -> AppResult<String> {
        let data = self.get(account, "/v1/users/me", &[]).await?;
        let user = data.get("user").unwrap_or(&data);
        let uid = user
            .get("id")
            .or_else(|| user.get("userId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if uid.is_empty() {
            return Err(AppError::auth(String::from(
                "the profile answer carried no user id",
            )));
        }
        Ok(uid.to_string())
    }
}

pub fn unwrap_data(value: &Value) -> Value {
    value.get("data").cloned().unwrap_or_else(|| value.clone())
}

pub fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn device_id(cookie: &str) -> String {
    let digest = stable_hash(cookie.as_bytes());
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (digest >> 32) as u32,
        (digest >> 16) as u16,
        digest as u16,
        (digest >> 48) as u16,
        digest & 0xffff_ffff_ffff
    )
}

pub fn stable_key(parts: &[&str]) -> String {
    let joined = parts.join("|");
    format!("m_{:016x}", stable_hash(joined.as_bytes()))
}

/// Whether a Today answer proves the saved session is dead. A plain
/// 401 always counts. A 403 only counts when the body names an auth
/// problem, so a permission or plan refusal never marks an account
/// expired, and network failures and 429 rate limits never reach here.
fn session_rejected(status: u16, value: &Value) -> bool {
    if status == 401 {
        return true;
    }
    if status != 403 {
        return false;
    }
    let mut text = String::new();
    for pointer in ["/error/code", "/error/message", "/code", "/message", "/_raw"] {
        if let Some(found) = value.pointer(pointer).and_then(Value::as_str) {
            text.push_str(&found.to_lowercase());
            text.push(' ');
        }
    }
    [
        "unauthorized",
        "session_expired",
        "session expired",
        "invalid_session",
        "invalid session",
        "token_expired",
        "token expired",
        "not_authenticated",
        "authentication required",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_auth_answers_mark_a_session_rejected() {
        assert!(session_rejected(401, &Value::Null));
        assert!(session_rejected(
            403,
            &json!({ "error": { "code": "session_expired" } })
        ));
        // Plan or permission refusals, rate limits and server errors
        // must never mark an account expired.
        assert!(!session_rejected(
            403,
            &json!({ "error": { "code": "plan_required" } })
        ));
        assert!(!session_rejected(429, &json!({ "error": { "code": "rate_limited" } })));
        assert!(!session_rejected(500, &Value::Null));
        assert!(!session_rejected(200, &Value::Null));
    }
}
