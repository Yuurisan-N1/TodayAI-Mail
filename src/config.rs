use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::support::error::{AppError, AppResult};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Settings {
    pub sleep_seconds: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            sleep_seconds: 3600,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerCfg {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub readonly_api_key: String,
    /// Mail requests allowed per minute per key identity (full and
    /// readonly counted separately). Zero disables the limit.
    #[serde(default = "default_mail_rate_limit")]
    pub mail_rate_limit_per_minute: u64,
}

fn default_mail_rate_limit() -> u64 {
    60
}

impl Default for ServerCfg {
    fn default() -> Self {
        ServerCfg {
            host: String::from("127.0.0.1"),
            port: 8787,
            api_key: String::new(),
            readonly_api_key: String::new(),
            mail_rate_limit_per_minute: default_mail_rate_limit(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TodayCfg {
    pub web_origin: String,
    pub api_origin: String,
    pub token_audience: String,
    pub app_version: String,
    pub app_build: u64,
    pub poll_interval_ms: u64,
    pub poll_timeout_seconds: u64,
}

impl Default for TodayCfg {
    fn default() -> Self {
        TodayCfg {
            web_origin: String::from("https://today.ai"),
            api_origin: String::from("https://today.ai/api/cloud"),
            token_audience: String::from("https://api.today.ai"),
            app_version: String::from("1.29.1"),
            app_build: 3428,
            poll_interval_ms: 600,
            poll_timeout_seconds: 240,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MailCfg {
    pub list_cache_seconds: u64,
    pub detail_cache_seconds: u64,
}

impl Default for MailCfg {
    fn default() -> Self {
        MailCfg {
            list_cache_seconds: 30,
            detail_cache_seconds: 300,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub server: ServerCfg,
    #[serde(default)]
    pub today: TodayCfg,
    #[serde(default)]
    pub mail: MailCfg,
}

impl Config {
    pub fn load() -> AppResult<Config> {
        let mut cfg = Self::from_path(Path::new(crate::support::consts::CONFIG_FILE))?;
        cfg.apply_env_overrides(|name| std::env::var(name).ok());
        Ok(cfg)
    }

    /// Environment overrides for container deployment, where the bind
    /// host must differ from the mounted config file and the api key
    /// is better passed as a secret than written into that file. An
    /// empty value never clears a configured one, and the non loopback
    /// api key rule in the server still applies unchanged.
    fn apply_env_overrides<F>(&mut self, lookup: F)
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(host) = lookup("TODAYAI_HOST") {
            let host = host.trim();
            if !host.is_empty() {
                self.server.host = host.to_string();
            }
        }
        if let Some(port) = lookup("TODAYAI_PORT") {
            if let Ok(port) = port.trim().parse::<u16>() {
                if port != 0 {
                    self.server.port = port;
                }
            }
        }
        if let Some(key) = lookup("TODAYAI_API_KEY") {
            let key = key.trim();
            if !key.is_empty() {
                self.server.api_key = key.to_string();
            }
        }
    }

    pub fn from_path(path: &Path) -> AppResult<Config> {
        let text = std::fs::read_to_string(path).map_err(|err| {
            AppError::io(format!("{} could not be read: {}", path.display(), err))
        })?;
        serde_json::from_str(&text)
            .map_err(|err| AppError::json(format!("{} is not valid: {}", path.display(), err)))
    }

    pub fn user_agent(&self) -> String {
        format!(
            "Today/{} Version/{} Build/{} Device/(Linux; Android 15) NetType/WIFI",
            self.today.app_version, self.today.app_version, self.today.app_build
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_reported() {
        let out = Config::from_path(Path::new("/nonexistent/config.json"));
        assert!(out.is_err());
    }

    #[test]
    fn the_default_config_carries_the_rules_values() {
        let cfg = Config::default();
        assert_eq!(cfg.settings.sleep_seconds, 3600);
        assert_eq!(cfg.server.port, 8787);
    }

    #[test]
    fn environment_overrides_host_port_and_api_key() {
        let mut cfg = Config::default();
        cfg.apply_env_overrides(|name| match name {
            "TODAYAI_HOST" => Some(String::from("0.0.0.0")),
            "TODAYAI_PORT" => Some(String::from("9999")),
            "TODAYAI_API_KEY" => Some(String::from("the-secret")),
            _ => None,
        });
        assert_eq!(cfg.server.host, "0.0.0.0");
        assert_eq!(cfg.server.port, 9999);
        assert_eq!(cfg.server.api_key, "the-secret");
        // Empty values never clear what config.json already set.
        cfg.apply_env_overrides(|_| Some(String::new()));
        assert_eq!(cfg.server.host, "0.0.0.0");
        assert_eq!(cfg.server.api_key, "the-secret");
    }
}
