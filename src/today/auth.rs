use reqwest::Client as Http;
use serde_json::json;

use crate::config::Config;
use crate::support::error::{AppError, AppResult};
use crate::today::session::{save_pending_email, StoredSession};

fn http() -> AppResult<Http> {
    // Same builder as every other Today request, so proxy.txt covers
    // the login code send and verify calls too.
    crate::net::proxy::http_client(std::time::Duration::from_secs(45))
}

pub async fn send_otp(cfg: &Config, email: &str) -> AppResult<()> {
    let email = email.trim();
    if !email.contains('@') {
        return Err(AppError::config(String::from(
            "the email address is incomplete",
        )));
    }
    let url = format!(
        "{}/api/auth/email-otp/send-verification-otp",
        cfg.today.web_origin
    );
    let response = http()?
        .post(&url)
        .header("content-type", "application/json")
        .header("origin", &cfg.today.web_origin)
        .json(&json!({ "email": email, "type": "sign-in" }))
        .send()
        .await
        .map_err(|err| AppError::http(format!("the otp request failed: {}", err)))?;
    let status = response.status().as_u16();
    if status >= 400 {
        return Err(AppError::auth(format!(
            "the otp request was refused with status {}",
            status
        )));
    }
    save_pending_email(email)?;
    Ok(())
}

pub async fn verify_otp(cfg: &Config, email: &str, code: &str) -> AppResult<String> {
    let url = format!("{}/api/auth/sign-in/email-otp", cfg.today.web_origin);
    let response = http()?
        .post(&url)
        .header("content-type", "application/json")
        .header("origin", &cfg.today.web_origin)
        .json(&json!({ "email": email.trim(), "otp": code.trim() }))
        .send()
        .await
        .map_err(|err| AppError::http(format!("the otp verify request failed: {}", err)))?;
    let status = response.status().as_u16();
    let cookie = collect_cookie(&response);
    if status >= 400 {
        return Err(AppError::auth(format!(
            "the otp was refused with status {}",
            status
        )));
    }
    if cookie.is_empty() {
        return Err(AppError::auth(String::from(
            "the sign in answered without a session cookie",
        )));
    }
    Ok(cookie)
}

fn collect_cookie(response: &reqwest::Response) -> String {
    let mut pairs = Vec::new();
    for header in response.headers().get_all("set-cookie") {
        let Ok(raw) = header.to_str() else { continue };
        let head = raw.split(';').next().unwrap_or("").trim();
        if head.is_empty() {
            continue;
        }
        if let Some((name, _)) = head.split_once('=') {
            if name.trim().is_empty() {
                continue;
            }
        }
        pairs.push(head.to_string());
    }
    pairs.join("; ")
}

pub fn normalise_cookie(raw: &str) -> String {
    if raw.contains('=') {
        return raw.to_string();
    }
    format!("__Secure-better-auth.session_token={}", raw)
}

pub fn build_session(email: &str, cookie: &str, uid: &str) -> StoredSession {
    let normal = normalise_cookie(cookie);
    let device = crate::today::client::device_id(&normal);
    StoredSession {
        email: email.trim().to_string(),
        cookie: normal,
        device_id: device,
        uid: uid.to_string(),
    }
}
