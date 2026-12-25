use std::path::Path;
use std::sync::Once;
use std::time::Duration;

use crate::support::error::{AppError, AppResult};

pub fn load() -> Option<String> {
    let text = std::fs::read_to_string(Path::new(crate::support::consts::PROXY_FILE)).ok()?;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.to_string())
}

/// The one HTTP client builder for every request to Today, login
/// included. The proxy in proxy.txt applies here, so the email code
/// send and verify requests follow the same route as chat and
/// connector calls instead of silently going direct.
pub fn http_client(timeout: Duration) -> AppResult<reqwest::Client> {
    let mut builder = reqwest::Client::builder().timeout(timeout);
    if let Some(proxy) = load() {
        let built = reqwest::Proxy::all(&proxy).map_err(|err| {
            AppError::config(format!("the proxy could not be built: {}", err))
        })?;
        builder = builder.proxy(built);
        static ANNOUNCED: Once = Once::new();
        ANNOUNCED.call_once(|| {
            crate::support::log::ly(&format!("Using proxy {}", masked(&proxy)));
        });
    }
    builder.build().map_err(|err| {
        AppError::http(format!("the http client could not be built: {}", err))
    })
}

pub fn masked(proxy: &str) -> String {
    let value = proxy.split("://").last().unwrap_or(proxy);
    let after = value.split('@').next_back().unwrap_or(value);
    let mut parts = after.split(':');
    let host = parts.next().unwrap_or("");
    let port = parts.next().unwrap_or("");
    let octets: Vec<&str> = host.split('.').collect();
    let masked_host = if octets.len() == 4 {
        format!("{}*****{}", octets[0], octets[3])
    } else if host.len() > 4 {
        format!("{}*****{}", &host[..2], &host[host.len() - 2..])
    } else {
        String::from("***")
    };
    if port.is_empty() {
        format!("http://user:pass@{}", masked_host)
    } else {
        format!("http://user:pass@{}:{}", masked_host, port)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ipv4_proxy_is_masked() {
        assert_eq!(
            masked("http://user:pass@203.0.113.7:1080"),
            "http://user:pass@203*****7:1080"
        );
    }
}
