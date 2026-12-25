use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{json, Value};

use crate::accounts::{GmailConnection, Registry};
use crate::config::Config;
use crate::gmail::cache::Cache;
use crate::gmail::parse::{parse_get, parse_list, MailFull, MailMeta};
use crate::gmail::prompt::{
    get_prompt, inbox_prompt, repair_prompt, GetQuery, ListQuery,
};
use crate::support::error::{AppError, AppResult};
use crate::today::client::{stable_key, Account, Client};
use crate::today::session::StoredSession;

/// How many Today sessions stay loaded in memory. The rest sleep in
/// their encrypted files under database/sessions and load on demand,
/// so twenty accounts cost no more memory than three.
const ACTIVE_SESSIONS: usize = 3;

/// Pause between connector checks while hunting for a Gmail that is not
/// in the map yet. One account at a time, never a burst.
const DISCOVERY_PAUSE_SECONDS: u64 = 2;

/// Loaded Today sessions, most recently used last.
type SessionCache = Arc<Mutex<Vec<(String, Arc<Account>)>>>;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub client: Arc<Client>,
    /// The persistent Today to Gmail map. Panel and mail routing read
    /// this, never the connector api.
    pub registry: Arc<RwLock<Registry>>,
    /// Loaded sessions, most recently used last, capped small.
    pub sessions: SessionCache,
    /// One gate per Today account so parallel requests to the same
    /// account queue up instead of bursting, while different accounts
    /// still run side by side.
    pub gates: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    /// OAuth connect state to Today account id, so the status poll
    /// knows which account to refresh when the connect finishes.
    pub pending_connects: Arc<Mutex<HashMap<String, String>>>,
    pub cache: Arc<Mutex<Cache>>,
    pub index: Arc<Mutex<HashMap<String, GetQuery>>>,
    pub logs: Arc<Mutex<Vec<Value>>>,
    pub model: Arc<RwLock<String>>,
}

impl AppState {
    pub async fn direct_accounts(
        &self,
        account_id: Option<&str>,
        refresh: bool,
    ) -> AppResult<Value> {
        self.direct_accounts_json(account_id, refresh).await
    }

    pub fn build(cfg: Config, client: Client) -> AppState {
        let registry = crate::accounts::migrate_legacy_session(&cfg.server.api_key);
        let mut index = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(crate::support::consts::INDEX_FILE) {
            if let Ok(parsed) = serde_json::from_str::<HashMap<String, GetQuery>>(&text) {
                index = parsed;
            }
        }
        AppState {
            cfg: Arc::new(cfg),
            client: Arc::new(client),
            registry: Arc::new(RwLock::new(registry)),
            sessions: Arc::new(Mutex::new(Vec::new())),
            gates: Arc::new(Mutex::new(HashMap::new())),
            pending_connects: Arc::new(Mutex::new(HashMap::new())),
            cache: Arc::new(Mutex::new(Cache::new())),
            index: Arc::new(Mutex::new(index)),
            logs: Arc::new(Mutex::new(Vec::new())),
            model: Arc::new(RwLock::new(load_model())),
        }
    }

    pub fn current_model(&self) -> String {
        self.model.read().unwrap().clone()
    }

    /// Models the first Today account may use, empty when no account
    /// is connected or the catalog cannot be read. Shared by the
    /// models route and the cli model command.
    pub async fn list_models(&self) -> Vec<String> {
        if self.connected_email().is_none() {
            return Vec::new();
        }
        let account = match self.current() {
            Ok(found) => found,
            Err(_) => return Vec::new(),
        };
        match self.client.models(&account).await {
            Ok(found) => found,
            Err(err) => {
                if let Some(id) = self.first_account_id() {
                    self.note_session_failure(&id, &err);
                }
                Vec::new()
            }
        }
    }

    pub async fn set_model(&self, model: &str) -> AppResult<String> {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return Err(AppError::config(String::from("the model name is empty")));
        }
        let account = self.current()?;
        let selected = match self.client.select_model(&account, trimmed).await {
            Ok(selected) => selected,
            Err(err) => {
                if let Some(id) = self.first_account_id() {
                    self.note_session_failure(&id, &err);
                }
                return Err(err);
            }
        };
        *self.model.write().unwrap() = selected.clone();
        save_model(&selected);
        Ok(selected)
    }

    pub fn account_count(&self) -> usize {
        self.registry.read().unwrap().accounts.len()
    }

    pub fn first_account_id(&self) -> Option<String> {
        self.registry
            .read()
            .unwrap()
            .first()
            .map(|item| item.id.clone())
    }

    /// Load one Today session, from the small in memory cache when it is
    /// already awake and from its encrypted file when it is not.
    pub fn account_for(&self, id: &str) -> AppResult<Arc<Account>> {
        {
            let mut guard = self.sessions.lock().unwrap();
            if let Some(position) = guard.iter().position(|(key, _)| key == id) {
                let entry = guard.remove(position);
                let account = entry.1.clone();
                guard.push(entry);
                return Ok(account);
            }
        }
        let stored = crate::accounts::load_account_session(id, &self.cfg.server.api_key)
            .ok_or_else(|| {
                AppError::auth(format!(
                    "the saved session for Today account {} could not be read, log in again",
                    id
                ))
            })?;
        let account = Arc::new(Account::from_session(&stored));
        let mut guard = self.sessions.lock().unwrap();
        guard.retain(|(key, _)| key != id);
        guard.push((id.to_string(), account.clone()));
        while guard.len() > ACTIVE_SESSIONS {
            guard.remove(0);
        }
        Ok(account)
    }

    /// The first Today account, for the places that predate multi
    /// account support such as model selection.
    pub fn current(&self) -> AppResult<Arc<Account>> {
        let id = self.first_account_id().ok_or_else(|| {
            AppError::auth(String::from("no Today account is connected"))
        })?;
        self.account_for(&id)
    }

    pub fn connected_email(&self) -> Option<String> {
        self.registry
            .read()
            .unwrap()
            .first()
            .map(|item| item.email.clone())
    }

    fn gate(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self.gates.lock().unwrap();
        guard
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// Passive dead session detection. When Today itself rejects one
    /// account session, mark that entry in the map so the panel can
    /// show it and mail requests answer clearly. Network failures and
    /// rate limits are different error kinds and never mark anything.
    pub fn note_session_failure(&self, id: &str, err: &AppError) {
        if !err.is_session_expired() {
            return;
        }
        let mut registry = self.registry.write().unwrap();
        if registry.mark_session_expired(id, chrono::Local::now().to_rfc3339()) {
            let _ = registry.save();
        }
    }

    /// Clear error for mail requests that would hit an account whose
    /// session Today already rejected, instead of a raw upstream error
    /// or another doomed call to Today.
    fn ensure_session_alive(&self, id: &str) -> AppResult<()> {
        let registry = self.registry.read().unwrap();
        if let Some(account) = registry.get(id) {
            if account.session_expired {
                return Err(AppError::session_expired(format!(
                    "the Today session for {} has expired, log in again from the panel",
                    account.email
                )));
            }
        }
        Ok(())
    }

    /// Save a freshly verified Today session as an account in the map.
    /// Logging in with an email that already exists refreshes that
    /// entry instead of adding a duplicate. Returns the account id.
    pub fn install_session(&self, stored: StoredSession) -> AppResult<String> {
        self.install_session_with(stored, |id, session| {
            crate::accounts::save_account_session(id, session, &self.cfg.server.api_key)
        })
    }

    /// Install with the session writer injected, so the failure path is
    /// testable. The session file is written before the map is saved,
    /// and any failure rolls the in memory map back, so a login can
    /// never report success, or leave a map entry, for a session that
    /// was not actually stored.
    fn install_session_with<F>(&self, stored: StoredSession, save: F) -> AppResult<String>
    where
        F: FnOnce(&str, &StoredSession) -> AppResult<()>,
    {
        if stored.email.trim().is_empty() {
            return Err(AppError::config(String::from(
                "the verified session carries no Today email, so it was not saved",
            )));
        }
        let (id, snapshot) = {
            let mut registry = self.registry.write().unwrap();
            let snapshot = registry.clone();
            let id = registry.upsert_today(&stored.email);
            // A fresh login is exactly how an expired session heals.
            registry.clear_session_expired(&id);
            (id, snapshot)
        };
        if id.trim().is_empty() {
            *self.registry.write().unwrap() = snapshot;
            return Err(AppError::config(String::from(
                "the account map produced an empty account id, so the session was not saved",
            )));
        }
        if let Err(err) = save(&id, &stored) {
            *self.registry.write().unwrap() = snapshot;
            return Err(err);
        }
        if let Err(err) = self.registry.read().unwrap().save() {
            *self.registry.write().unwrap() = snapshot;
            return Err(err);
        }
        let account = Arc::new(Account::from_session(&stored));
        let mut guard = self.sessions.lock().unwrap();
        guard.retain(|(key, _)| key != &id);
        guard.push((id.clone(), account));
        while guard.len() > ACTIVE_SESSIONS {
            guard.remove(0);
        }
        Ok(id)
    }

    /// Remove every Today account. Kept for the old logout route.
    pub fn logout(&self) {
        let ids: Vec<String> = {
            let mut registry = self.registry.write().unwrap();
            let ids = registry
                .accounts
                .iter()
                .map(|item| item.id.clone())
                .collect::<Vec<_>>();
            registry.accounts.clear();
            let _ = registry.save();
            ids
        };
        for id in &ids {
            crate::accounts::clear_account_session(id);
        }
        crate::today::session::clear_session();
        self.sessions.lock().unwrap().clear();
        self.cache.lock().unwrap().clear();
    }

    /// Remove one Today account and its saved session.
    pub fn remove_account(&self, id: &str) -> AppResult<()> {
        let removed = {
            let mut registry = self.registry.write().unwrap();
            let removed = registry.remove(id);
            if removed.is_some() {
                registry.save()?;
            }
            removed
        };
        if removed.is_none() {
            return Err(AppError::not_found(format!(
                "no Today account with id {}",
                id
            )));
        }
        crate::accounts::clear_account_session(id);
        self.sessions.lock().unwrap().retain(|(key, _)| key != id);
        self.cache.lock().unwrap().clear();
        Ok(())
    }

    pub fn accounts_json(&self) -> Value {
        self.registry.read().unwrap().to_json()
    }

    fn save_index(&self) {
        let mut guard = self.index.lock().unwrap();
        if guard.len() > 400 {
            let mut keys: Vec<String> = guard.keys().cloned().collect();
            keys.sort();
            let keep: std::collections::HashSet<String> = keys[keys.len() - 400..]
                .iter()
                .cloned()
                .collect();
            guard.retain(|key, _| keep.contains(key));
        }
        if let Ok(text) = serde_json::to_string_pretty(&*guard) {
            let path = std::path::Path::new(crate::support::consts::INDEX_FILE);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, text);
        }
    }

    fn connector_data(value: &Value) -> Value {
        value.get("data").cloned().unwrap_or(value.clone())
    }

    /// Resolve which Today account a direct call targets: the explicit
    /// account_id when given, otherwise the first account.
    fn target_account_id(&self, account_id: Option<&str>) -> AppResult<String> {
        match account_id.map(|item| item.trim()).filter(|item| !item.is_empty()) {
            Some(id) => {
                if self.registry.read().unwrap().get(id).is_some() {
                    Ok(id.to_string())
                } else {
                    Err(AppError::not_found(format!(
                        "no Today account with id {}",
                        id
                    )))
                }
            }
            None => self.first_account_id().ok_or_else(|| {
                AppError::auth(String::from("no Today account is connected"))
            }),
        }
    }

    /// The one place the connector accounts endpoint is called for an
    /// account: after login, after a panel connect finishes, on the
    /// manual refresh button, or while hunting an unknown Gmail. The
    /// answer lands in the map file and everything else reads the map.
    pub async fn refresh_account(&self, id: &str) -> AppResult<Value> {
        let account = self.account_for(id)?;
        let gate = self.gate(id);
        let _held = gate.lock().await;
        let (status, value) = match self.client.connector_accounts(&account).await {
            Ok(found) => found,
            Err(err) => {
                self.note_session_failure(id, &err);
                return Err(err);
            }
        };
        if status >= 400 {
            return Err(AppError::upstream(format!(
                "the Today connector api answered status {}",
                status
            )));
        }
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        let mut gmail: Vec<GmailConnection> = Vec::new();
        if let Some(items) = data.get("items").and_then(Value::as_array) {
            for item in items {
                let label = item
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if label.is_empty() {
                    continue;
                }
                gmail.push(GmailConnection {
                    email: label,
                    connection_id: item
                        .get("connectionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    provider: item
                        .get("provider")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    status: item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    connected_at: item
                        .get("connectedAt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
        let max = data.pointer("/limits/maxGoogleAccounts").and_then(Value::as_i64);
        let current = data
            .pointer("/limits/currentGoogleAccounts")
            .and_then(Value::as_i64);
        let checked_at = chrono::Local::now().to_rfc3339();
        let entry = {
            let mut registry = self.registry.write().unwrap();
            registry.apply_connector_answer(id, gmail, max, current, checked_at);
            registry.save()?;
            registry.get(id).map(|item| item.to_json())
        };
        entry.ok_or_else(|| AppError::not_found(format!("no Today account with id {}", id)))
    }

    pub async fn direct_connect_start(&self, account_id: Option<&str>) -> AppResult<Value> {
        let id = self.target_account_id(account_id)?;
        let account = self.account_for(&id)?;
        let (status, value) = match self.client.oauth_start(&account).await {
            Ok(found) => found,
            Err(err) => {
                self.note_session_failure(&id, &err);
                return Err(err);
            }
        };
        if status >= 400 {
            return Err(AppError::upstream(format!(
                "the Today connector oauth answered status {}",
                status
            )));
        }
        let data = Self::connector_data(&value);
        let state = data.get("state").and_then(Value::as_str).unwrap_or("");
        if !state.is_empty() {
            self.pending_connects
                .lock()
                .unwrap()
                .insert(state.to_string(), id.clone());
        }
        Ok(json!({
            "ok": true,
            "account_id": id,
            "authorization_url": data.get("authorizationUrl").and_then(Value::as_str).unwrap_or(""),
            "state": state,
            "expires_in_seconds": 1800,
        }))
    }

    pub async fn direct_connect_status(&self, state: &str) -> AppResult<Value> {
        let id = self
            .pending_connects
            .lock()
            .unwrap()
            .get(state)
            .cloned()
            .map(Ok)
            .unwrap_or_else(|| self.target_account_id(None))?;
        let account = self.account_for(&id)?;
        let (status, value) = match self.client.oauth_status(&account, state).await {
            Ok(found) => found,
            Err(err) => {
                self.note_session_failure(&id, &err);
                return Err(err);
            }
        };
        if status >= 400 {
            return Err(AppError::upstream(format!(
                "the Today connector oauth status answered {} with {}",
                status,
                value.get("_raw")
                    .and_then(Value::as_str)
                    .unwrap_or(&value.to_string())
            )));
        }
        let data = Self::connector_data(&value);
        let connection = data.get("connection").cloned().unwrap_or(Value::Null);
        let error = data.get("error").cloned().unwrap_or(Value::Null);
        let done = !matches!(
            data.get("status").and_then(Value::as_str).unwrap_or("pending"),
            "pending" | "processing" | "in_progress" | "waiting" | ""
        );
        if done {
            self.pending_connects.lock().unwrap().remove(state);
            if error.get("code").and_then(Value::as_str).unwrap_or("").is_empty() {
                // The connect changed this account, so refresh its map
                // entry once. Best effort: the connect itself succeeded
                // even if this read fails, the refresh button can retry.
                let _ = self.refresh_account(&id).await;
            }
        }
        Ok(json!({
            "ok": true,
            "account_id": id,
            "status": data.get("status").and_then(Value::as_str).unwrap_or("pending"),
            "done": done,
            "email": connection
                .get("providerAccountLabel")
                .and_then(Value::as_str)
                .unwrap_or(""),
            "error_code": error.get("code").and_then(Value::as_str).unwrap_or(""),
            "error_message": error.get("message").and_then(Value::as_str).unwrap_or(""),
        }))
    }

    pub async fn direct_disconnect(
        &self,
        connection_id: &str,
        account_id: Option<&str>,
    ) -> AppResult<Value> {
        // The map knows the owner, so the caller does not have to.
        let owner = self
            .registry
            .read()
            .unwrap()
            .owner_of_connection(connection_id);
        let id = match (owner, account_id) {
            (Some(found), _) => found,
            (None, given) => self.target_account_id(given)?,
        };
        let account = self.account_for(&id)?;
        let (status, value) = match self
            .client
            .gmail_disconnect(&account, connection_id)
            .await
        {
            Ok(found) => found,
            Err(err) => {
                self.note_session_failure(&id, &err);
                return Err(err);
            }
        };
        if status >= 400 {
            return Err(AppError::upstream(format!(
                "the Today connector disconnect answered status {}",
                status
            )));
        }
        let _ = value;
        // Update the map locally, no connector list call needed.
        {
            let mut registry = self.registry.write().unwrap();
            registry.remove_connection(connection_id);
            let _ = registry.save();
        }
        Ok(json!({ "ok": true, "account_id": id }))
    }

    /// Direct accounts answered from the map file. The connector api is
    /// only touched when refresh is explicit and the caller holds the
    /// full key, which the server layer decides.
    pub async fn direct_accounts_json(
        &self,
        account_id: Option<&str>,
        refresh: bool,
    ) -> AppResult<Value> {
        if self.account_count() == 0 {
            return Err(AppError::auth(String::from(
                "no Today account is connected",
            )));
        }
        if refresh {
            let id = self.target_account_id(account_id)?;
            self.refresh_account(&id).await?;
        }
        let registry = self.registry.read().unwrap();
        let selected: Vec<&crate::accounts::TodayAccount> = match account_id
            .map(|item| item.trim())
            .filter(|item| !item.is_empty())
        {
            Some(id) => registry.get(id).into_iter().collect(),
            None => registry.accounts.iter().collect(),
        };
        if selected.is_empty() {
            return Err(AppError::not_found(String::from(
                "no Today account matched the given account_id",
            )));
        }
        let mut emails: Vec<String> = Vec::new();
        let mut connections: Vec<Value> = Vec::new();
        let mut max_total: Option<i64> = None;
        let mut current_total: Option<i64> = None;
        for account in &selected {
            for item in &account.gmail {
                emails.push(item.email.clone());
                connections.push(json!({
                    "email": item.email,
                    "connectionId": item.connection_id,
                    "provider": item.provider,
                    "status": item.status,
                    "connectedAt": item.connected_at,
                    "today_account_id": account.id,
                    "today_email": account.email,
                }));
            }
            if let Some(max) = account.max_google_accounts {
                max_total = Some(max_total.unwrap_or(0) + max);
            }
            if let Some(current) = account.current_google_accounts {
                current_total = Some(current_total.unwrap_or(0) + current);
            }
        }
        Ok(json!({
            "ok": true,
            "gmail_accounts": emails,
            "limits": {
                "max_google_accounts": max_total,
                "current_google_accounts": current_total,
            },
            "connections": connections,
            "accounts": selected.iter().map(|item| item.to_json()).collect::<Vec<_>>(),
            "cached": !refresh,
        }))
    }

    /// Which Today account should read a recipient Gmail. The map
    /// answers instantly in the normal case. A Gmail missing from the
    /// map, connected outside the panel for example, triggers a slow
    /// one by one connector check that stops as soon as it is found
    /// and writes what it learned back into the map. A recipient that
    /// is still unknown after that check is rejected outright, even
    /// with a single Today account, never silently read through the
    /// closest or only account.
    async fn route_gmail(&self, gmail: Option<&str>) -> AppResult<String> {
        let count = self.account_count();
        if count == 0 {
            return Err(AppError::auth(String::from(
                "no Today account is connected",
            )));
        }
        let gmail = gmail.map(|item| item.trim()).filter(|item| !item.is_empty());
        if let Some(gmail) = gmail {
            if let Some(owner) = self.registry.read().unwrap().owner_of_gmail(gmail) {
                return Ok(owner);
            }
            let ids: Vec<String> = self
                .registry
                .read()
                .unwrap()
                .accounts
                .iter()
                .map(|item| item.id.clone())
                .collect();
            for (position, id) in ids.iter().enumerate() {
                if position > 0 {
                    tokio::time::sleep(std::time::Duration::from_secs(
                        DISCOVERY_PAUSE_SECONDS,
                    ))
                    .await;
                }
                if self.refresh_account(id).await.is_ok() {
                    if let Some(owner) =
                        self.registry.read().unwrap().owner_of_gmail(gmail)
                    {
                        return Ok(owner);
                    }
                }
            }
            return Err(AppError::not_found(format!(
                "the gmail {} is not connected to any Today account in the map",
                gmail
            )));
        }
        self.target_account_id(None)
    }

    pub async fn list_json(&self, body: Value) -> AppResult<Value> {
        let raw: ListQuery = serde_json::from_value(body)
            .map_err(|err| AppError::json(format!("the list request is not valid: {}", err)))?;
        let query = raw.normalized();
        if query.from.is_none() && query.to.is_none() {
            // Account list from the map file, no connector call.
            return self.direct_accounts_json(None, false).await;
        }
        let owner = self.route_gmail(query.to.as_deref()).await?;
        self.ensure_session_alive(&owner)?;
        let account = self.account_for(&owner)?;
        let key = format!("list:{}", query.cache_key());
        if query.fresh != Some(true) {
            if let Some(hit) = self.cache.lock().unwrap().get(&key) {
                return Ok(hit);
            }
        }
        let gate = self.gate(&owner);
        let _held = gate.lock().await;
        if let Err(err) = self
            .client
            .ensure_selected(&account, &self.current_model())
            .await
        {
            self.note_session_failure(&owner, &err);
            return Err(err);
        }
        let prompt = inbox_prompt(&query);
        let first = match self.client.ask(&account, &prompt).await {
            Ok(found) => found,
            Err(err) => {
                self.note_session_failure(&owner, &err);
                return Err(err);
            }
        };
        let parsed = parse_list(&first);
        let mut messages: Vec<MailMeta> = parsed?;
        for message in messages.iter_mut() {
            if message.id.trim().is_empty() {
                message.id = stable_key(&[
                    message.from.as_str(),
                    message.to.as_str(),
                    message.subject.as_str(),
                    message.date.as_str(),
                    message.snippet.as_str(),
                ]);
            }
            let entry = GetQuery {
                id: Some(message.id.clone()),
                from: Some(message.from.clone()).filter(|item| !item.is_empty()),
                to: Some(message.to.clone()).filter(|item| !item.is_empty()),
                subject: Some(message.subject.clone()).filter(|item| !item.is_empty()),
                date: Some(message.date.clone()).filter(|item| !item.is_empty()),
                account_id: Some(owner.clone()),
                fresh: None,
            };
            self.index.lock().unwrap().insert(message.id.clone(), entry);
        }
        self.save_index();
        let out = json!({ "ok": true, "messages": messages });
        self.cache
            .lock()
            .unwrap()
            .put(key, out.clone(), self.cfg.mail.list_cache_seconds);
        Ok(out)
    }

    pub async fn get_json(&self, body: Value) -> AppResult<Value> {
        let raw: GetQuery = serde_json::from_value(body)
            .map_err(|err| AppError::json(format!("the get request is not valid: {}", err)))?;
        if !raw.has_locator() {
            return Err(AppError::config(String::from(
                "the get request carries no email locator",
            )));
        }
        let resolved = match raw
            .id
            .as_ref()
            .and_then(|id| self.index.lock().unwrap().get(id).cloned())
        {
            Some(found) => found,
            None => raw.clone(),
        };
        if !resolved.has_locator() {
            return Err(AppError::not_found(String::from(
                "no indexed email matched the given id",
            )));
        }
        let key = format!("get:{}", resolved.cache_key());
        if raw.fresh != Some(true) {
            if let Some(hit) = self.cache.lock().unwrap().get(&key) {
                return Ok(hit);
            }
        }
        // The indexed entry remembers which Today account read the
        // list, so get goes back to the same account. Without an index
        // entry the recipient Gmail is routed through the map.
        let owner = match resolved.account_id.as_deref() {
            Some(id) if self.registry.read().unwrap().get(id).is_some() => id.to_string(),
            _ => self.route_gmail(resolved.to.as_deref()).await?,
        };
        self.ensure_session_alive(&owner)?;
        let account = self.account_for(&owner)?;
        let gate = self.gate(&owner);
        let _held = gate.lock().await;
        if let Err(err) = self
            .client
            .ensure_selected(&account, &self.current_model())
            .await
        {
            self.note_session_failure(&owner, &err);
            return Err(err);
        }
        let prompt = get_prompt(&resolved);
        let first = match self.client.ask(&account, &prompt).await {
            Ok(found) => found,
            Err(err) => {
                self.note_session_failure(&owner, &err);
                return Err(err);
            }
        };
        let mut parsed = parse_get(&first);
        if let Err(AppError::Json(_)) = parsed {
            let second = match self
                .client
                .ask(&account, &repair_prompt(&prompt, &first))
                .await
            {
                Ok(found) => found,
                Err(err) => {
                    self.note_session_failure(&owner, &err);
                    return Err(err);
                }
            };
            parsed = parse_get(&second);
        }
        let mut message: MailFull = parsed?;
        if message.id.trim().is_empty() {
            message.id = resolved.id.clone().unwrap_or_default();
        }
        let out = json!({ "ok": true, "message": message });
        self.cache
            .lock()
            .unwrap()
            .put(key, out.clone(), self.cfg.mail.detail_cache_seconds);
        Ok(out)
    }

    /// Seal the account map and every session into one backup file
    /// under a password chosen for the backup alone. Fails loudly when
    /// a session file cannot be read, so a backup is never silently
    /// incomplete. No api key or config secret goes inside.
    pub fn create_backup(&self, password: &str) -> AppResult<Value> {
        crate::backup::check_password(password)?;
        let registry = self.registry.read().unwrap().clone();
        if registry.is_empty() {
            return Err(AppError::config(String::from(
                "there is no Today account to back up yet",
            )));
        }
        let mut sessions = Vec::new();
        for account in &registry.accounts {
            let stored =
                crate::accounts::load_account_session(&account.id, &self.cfg.server.api_key)
                    .ok_or_else(|| {
                        AppError::auth(format!(
                            "the saved session for Today account {} could not be read, so the backup was not created",
                            account.email
                        ))
                    })?;
            sessions.push(crate::backup::BackupSession {
                account_id: account.id.clone(),
                session: stored,
            });
        }
        let created_at = chrono::Local::now().to_rfc3339();
        let payload = crate::backup::BackupPayload {
            v: crate::backup::BACKUP_VERSION,
            created_at: created_at.clone(),
            registry,
            sessions,
        };
        let envelope = crate::backup::create_backup(&payload, password)?;
        Ok(json!({
            "ok": true,
            "filename": "todayai-mail-backup.json",
            "created_at": created_at,
            "accounts": payload.registry.accounts.len(),
            "backup": envelope,
        }))
    }

    /// Replace the account map and sessions with a backup contents.
    /// The envelope is opened and validated first, so a wrong password
    /// or damaged file changes nothing. Sessions are written back
    /// encrypted under this machine api key.
    pub fn restore_backup(&self, envelope: &crate::backup::BackupEnvelope, password: &str) -> AppResult<Value> {
        let payload = crate::backup::open_backup(envelope, password)?;
        let old_ids: Vec<String> = self
            .registry
            .read()
            .unwrap()
            .accounts
            .iter()
            .map(|item| item.id.clone())
            .collect();
        for entry in &payload.sessions {
            crate::accounts::save_account_session(
                &entry.account_id,
                &entry.session,
                &self.cfg.server.api_key,
            )?;
        }
        {
            let mut registry = self.registry.write().unwrap();
            *registry = payload.registry.clone();
            registry.save()?;
        }
        for id in &old_ids {
            if payload.registry.get(id).is_none() {
                crate::accounts::clear_account_session(id);
            }
        }
        self.sessions.lock().unwrap().clear();
        self.pending_connects.lock().unwrap().clear();
        self.cache.lock().unwrap().clear();
        self.index.lock().unwrap().clear();
        self.save_index();
        Ok(json!({
            "ok": true,
            "accounts": payload.registry.accounts.len(),
            "gmail_accounts": payload.registry.all_gmail(),
        }))
    }

    pub fn record(&self, method: &str, path: &str, status: u16, ms: u128, note: &str) {
        let entry = json!({
            "time": chrono::Local::now().format("%d-%m-%Y %H:%M:%S").to_string(),
            "method": method,
            "path": path,
            "status": status,
            "ms": ms,
            "note": note
        });
        {
            let mut guard = self.logs.lock().unwrap();
            guard.push(entry.clone());
            if guard.len() > 500 {
                let drop_count = guard.len() - 500;
                guard.drain(0..drop_count);
            }
        }
        let color = if status < 400 {
            crate::support::log::G
        } else if status < 500 {
            crate::support::log::Y
        } else {
            crate::support::log::R
        };
        println!(
            "{}{} {} answered {} in {} ms{}",
            color, method, path, status, ms, crate::support::log::RESET
        );
        println!("{}{}{}", color, note, crate::support::log::RESET);
        let line = format!("{}\n", entry);
        let path = std::path::Path::new("database/requests.jsonl");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let _ = file.write_all(line.as_bytes());
        }
    }

    pub fn logs_json(&self, limit: usize) -> Vec<Value> {
        let guard = self.logs.lock().unwrap();
        let skip = guard.len().saturating_sub(limit.max(1));
        guard[skip..].iter().rev().cloned().collect()
    }

    pub fn clear_logs(&self) {
        self.logs.lock().unwrap().clear();
        let _ = std::fs::remove_file("database/requests.jsonl");
    }
}

fn load_model() -> String {
    std::fs::read_to_string("database/model.json")
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value
                .get("model")
                .and_then(Value::as_str)
                .map(|item| item.to_string())
        })
        .filter(|item| !item.trim().is_empty())
        .unwrap_or_default()
}

fn save_model(model: &str) {
    let path = std::path::Path::new("database/model.json");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, json!({ "model": model }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::TodayAccount;

    fn state_with_one_account() -> AppState {
        let cfg = Config::default();
        let client = Client::new(cfg.clone()).unwrap();
        let mut registry = Registry::default();
        let id = registry.upsert_today("owner@example.com");
        registry.apply_connector_answer(
            &id,
            vec![GmailConnection {
                email: String::from("known@gmail.com"),
                connection_id: String::from("conn-known"),
                provider: String::from("gmail"),
                status: String::from("active"),
                connected_at: String::new(),
            }],
            Some(5),
            Some(1),
            String::from("2026-12-25T10:00:00+08:00"),
        );
        AppState {
            cfg: Arc::new(cfg),
            client: Arc::new(client),
            registry: Arc::new(RwLock::new(registry)),
            sessions: Arc::new(Mutex::new(Vec::new())),
            gates: Arc::new(Mutex::new(HashMap::new())),
            pending_connects: Arc::new(Mutex::new(HashMap::new())),
            cache: Arc::new(Mutex::new(Cache::new())),
            index: Arc::new(Mutex::new(HashMap::new())),
            logs: Arc::new(Mutex::new(Vec::new())),
            model: Arc::new(RwLock::new(String::new())),
        }
    }

    #[tokio::test]
    async fn an_unknown_recipient_is_rejected_not_read_through_the_only_account() {
        let state = state_with_one_account();
        // The known recipient routes from the map with no connector call.
        assert_eq!(
            state.route_gmail(Some("known@gmail.com")).await.unwrap(),
            "today-1"
        );
        // A foreign recipient is not in the map and the discovery check
        // cannot prove it, so it is rejected instead of falling back to
        // the single connected account.
        let err = state
            .route_gmail(Some("foreign@gmail.com"))
            .await
            .unwrap_err();
        assert_eq!(err.label(), "not_found");
        assert!(err.to_string().contains("foreign@gmail.com"));
        assert!(err.to_string().contains("not connected"));
    }

    #[test]
    fn a_session_that_cannot_be_saved_fails_the_login_and_leaves_no_entry() {
        let state = state_with_one_account();
        let stored = StoredSession {
            email: String::from("new@example.com"),
            cookie: String::from("cookie=value"),
            device_id: String::from("device-1"),
            uid: String::from("uid-1"),
        };
        let err = state
            .install_session_with(stored, |_id, _session| {
                Err(AppError::io(String::from("the disk is full")))
            })
            .unwrap_err();
        assert!(err.to_string().contains("disk is full"));
        // No phantom account and no empty id success.
        assert_eq!(state.account_count(), 1);
        assert!(state
            .registry
            .read()
            .unwrap()
            .accounts
            .iter()
            .all(|item: &TodayAccount| item.email != "new@example.com"));
        // An empty email is refused before anything is stored.
        let blank = StoredSession {
            email: String::new(),
            cookie: String::from("cookie=value"),
            device_id: String::new(),
            uid: String::new(),
        };
        assert!(state.install_session_with(blank, |_id, _session| Ok(())).is_err());
        assert_eq!(state.account_count(), 1);
    }
}
